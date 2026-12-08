//! **The marks DTO** (colony P1 §2.7.5; Astra 18): what the renderer draws of the colony, as one
//! immutable, versioned value the sim publishes after each Commit that changes it.
//!
//! The marks are designations, blueprint ghosts, pending cells, loose items, stores and
//! workbenches. They never touch the terrain contract (`(world_id, from-version, bricks)`): a
//! mark never dirties a brick. The live hook passes the newest [`ColonyMarks`] beside the three
//! views, and a skipped snapshot simply carries the newer version (MARKS). Godot's drag preview
//! is its own and never enters them. Their look is interim (MARKS', for Wrysk).
//!
//! **The version moves only on a committed change**: the Commit rebuilds the content and bumps
//! the version when it differs from the last published (a blueprint's ghost goes in the same
//! Commit as its cell).

use std::sync::Arc;

use bevy_ecs::prelude::Resource;
use bevy_ecs::world::World as EcsWorld;
use serde::{Deserialize, Serialize};

use crate::ColonyState;
use crate::buildings::BuildingKind;
use crate::designate::Status;
use crate::stock::{Cell, Item};

/// One designation's mark: its kind, status and cells (a stand's or a face's site as its cell).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DesignationMark {
    pub id: u64,
    pub kind: String,
    /// `open`, `claimed` or `done`.
    pub status: String,
    pub cells: Vec<Cell>,
    /// Its blocked reason, when it shows one.
    pub blocked: Option<String>,
    /// A colonist currently refuses this designation, independently of its claim or blocked reason.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub refused: bool,
}

/// A blueprint cell not yet built: its material's name and whether it is supplied.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GhostMark {
    pub building: u64,
    pub cell: Cell,
    pub material: String,
    pub supplied: bool,
}

/// A cell with a pending op on it (waiting to commit).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PendingMark {
    pub op: u64,
    pub cell: Cell,
    /// The op's request name.
    pub kind: String,
}

/// A loose item: where it lies (metres) and how many item units.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ItemMark {
    pub id: u64,
    pub item: Item,
    pub at: [f64; 3],
    pub items: f64,
}

/// A store or a workbench: its origin cell and, for a store, what it holds (item units).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BuildingMark {
    pub id: u64,
    pub kind: BuildingKind,
    pub origin: Cell,
    pub complete: bool,
    pub held_items: f64,
    pub capacity: f64,
}

/// What a [`StandingMark`] is: the subjects the renderer draws as models (MODELS-WORLD).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StandingKind {
    Store,
    Workbench,
    HuntersRack,
    Latrine,
    Beacon,
    Grill,
}

impl StandingKind {
    pub fn name(self) -> &'static str {
        match self {
            StandingKind::Store => "store",
            StandingKind::Workbench => "workbench",
            StandingKind::HuntersRack => "hunters_rack",
            StandingKind::Latrine => "latrine",
            StandingKind::Beacon => "beacon",
            StandingKind::Grill => "grill",
        }
    }
}

/// **A building or beacon that stands in the world** (MODELS-WORLD), for the renderer to draw
/// as a model: its id (the building's or the beacon's), what it is, its origin cell (a
/// building's floor face, `Building::origin`; a beacon's centre cell, `Beacon::at`) and whether
/// it is built (a building complete; a beacon whose drone arrived). The sim gives none of them
/// a facing: every model's front faces -z. `cells`: the world cells it built, which a drawn model
/// stands in for.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StandingMark {
    pub id: u64,
    pub kind: StandingKind,
    pub origin: Cell,
    pub built: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cells: Vec<Cell>,
}

/// **The colony's marks** (module note). `version` 0 is "no marks yet".
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ColonyMarks {
    pub version: u64,
    /// Latest publication that changed drawable cells. Zero for unversioned inputs.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub plan_version: u64,
    pub designations: Vec<DesignationMark>,
    pub ghosts: Vec<GhostMark>,
    pub pending: Vec<PendingMark>,
    /// Planned work blocked at this cell, including digs held out of the job queue.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocked_cells: Vec<Cell>,
    pub items: Vec<ItemMark>,
    pub stores: Vec<BuildingMark>,
    pub workbenches: Vec<BuildingMark>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub grills: Vec<BuildingMark>,
    /// MODELS-WORLD: every modeled building and beacon, by id.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub standing: Vec<StandingMark>,
}

fn is_zero(version: &u64) -> bool { *version == 0 }

impl ColonyMarks {
    /// Drawable cells and their blocked flag. Multiple sources may cover the same cell.
    pub fn plan_cells(&self) -> impl Iterator<Item = (Cell, bool)> + '_ {
        let pending = self.ghosts.iter().map(|g| g.cell).chain(self.pending.iter().map(|p| p.cell))
            .map(|cell| (cell, false));
        let orders = self.designations.iter().filter(|m| m.status != "done").flat_map(|m| {
            let blocked = m.blocked.is_some() || m.refused;
            m.cells.iter().map(move |&cell| (cell, blocked))
        });
        pending.chain(orders).chain(self.blocked_cells.iter().map(|&cell| (cell, true)))
    }

    /// Whether there is nothing to draw.
    pub fn is_empty(&self) -> bool {
        self.blocked_cells.is_empty() && self.designations.is_empty() && self.ghosts.is_empty() && self.pending.is_empty() && self.items.is_empty() && self.stores.is_empty() && self.workbenches.is_empty() && self.grills.is_empty() && self.standing.is_empty()
    }

    /// Equal content, whatever the versions.
    pub fn same_content(&self, other: &ColonyMarks) -> bool {
        self.designations == other.designations && self.ghosts == other.ghosts
            && self.blocked_cells == other.blocked_cells && self.pending == other.pending
            && self.items == other.items && self.stores == other.stores && self.workbenches == other.workbenches && self.grills == other.grills
            && self.standing == other.standing
    }
}

/// The published marks (session state): the newest, shared.
#[derive(Resource, Clone, Debug, Default)]
pub struct PublishedMarks(pub Arc<ColonyMarks>);

/// Current marks before assigning their publication version.
pub fn of(ecs: &EcsWorld, world: &cubarium_voxel::VoxelView<'_>) -> ColonyMarks {
    let state = ecs.resource::<ColonyState>();
    let units = &ecs.resource::<cubarium_voxel_fauna::FaunaCore>().config().settlement.units;
    let site_cell = |s: &cubarium_voxel_flora::Site| [s.x, s.y, s.z];
    let mut designations: Vec<DesignationMark> = state
        .designations
        .list
        .iter()
        .map(|d| {
            use crate::designate::DesignationKind as K;
            let cells = match &d.kind {
                K::Fell { site, .. } | K::Butcher { site, .. } => vec![site_cell(site)],
                K::Gather { sites } => sites.iter().map(site_cell).collect(),
                K::Dig { cells } | K::Dump { cells } => cells.clone(),
                K::Build { blueprint } => state.buildings.get(*blueprint).map(|b| b.cells.iter().filter(|c| !c.built).map(|c| c.cell).collect()).unwrap_or_default(),
                K::Hunt { .. } | K::Haul { .. } => Vec::new(),
            };
            let status = match d.status {
                Status::Open => "open",
                Status::Claimed(_) => "claimed",
                Status::Done => "done",
            };
            DesignationMark {
                id: d.id, kind: d.kind.name().into(), status: status.into(), cells,
                blocked: d.blocked.map(|b| b.name().into()),
                refused: d.status != Status::Done && !d.refusals.is_empty(),
            }
        })
        .collect();
    designations.extend(state.haul_blocked.iter().map(|(&id, why)| DesignationMark {
        id,
        kind: "haul".into(),
        status: "open".into(),
        cells: Vec::new(),
        blocked: Some(why.name().into()),
        refused: false,
    }));
    designations.sort_by_key(|d| d.id);
    let mut ghosts = Vec::new();
    let mut stores = Vec::new();
    let mut workbenches = Vec::new();
    let mut grills = Vec::new();
    let mut standing = Vec::new();
    for b in &state.buildings.0 {
        let kind = match b.kind {
            BuildingKind::Store => Some(StandingKind::Store),
            BuildingKind::Workbench => Some(StandingKind::Workbench),
            BuildingKind::HuntersRack => Some(StandingKind::HuntersRack),
            BuildingKind::Latrine => Some(StandingKind::Latrine),
            BuildingKind::Grill => Some(StandingKind::Grill),
            // CISTERN: no model yet; its built stone walls stand in the world as cells.
            BuildingKind::Shelter | BuildingKind::Plan | BuildingKind::DirtPile | BuildingKind::Cistern => None,
        };
        if let Some(kind) = kind {
            let cells = b.cells.iter().filter(|c| c.built).map(|c| c.cell).collect();
            standing.push(StandingMark { id: b.id, kind, origin: b.origin, built: b.complete, cells });
        }
        for c in b.cells.iter().filter(|c| !c.built) {
            ghosts.push(GhostMark { building: b.id, cell: c.cell, material: c.material.name().into(), supplied: c.supplied() });
        }
        let store = b.store.and_then(|s| state.stores.get(s));
        let mark = BuildingMark {
            id: b.id,
            kind: b.kind,
            origin: b.origin,
            complete: b.complete,
            held_items: store.map_or(0.0, |s| s.held_items(units)),
            capacity: store.map_or(0.0, |s| s.capacity),
        };
        match b.kind {
            BuildingKind::Store => stores.push(mark),
            BuildingKind::Workbench => workbenches.push(mark),
            BuildingKind::Grill => grills.push(mark),
            // STATIONS-A: the rack's look is Wrysk's; its built block is its stand-in.
            // DIRT-PILE: a pile's cells are in the world (its cover is the renderer's material).
            // LATRINE: its look is Wrysk's too; its built screen is its stand-in.
            BuildingKind::Shelter | BuildingKind::HuntersRack | BuildingKind::Plan | BuildingKind::DirtPile | BuildingKind::Latrine | BuildingKind::Cistern => {}
        }
    }
    standing.extend(state.beacons.0.iter().map(|b| StandingMark {
        id: b.id, kind: StandingKind::Beacon, origin: b.at, built: b.arrived.is_some(), cells: Vec::new(),
    }));
    standing.sort_by_key(|m| m.id);
    let pending = state
        .pending
        .queue
        .iter()
        .filter_map(|id| state.ops.0.get(id))
        .filter_map(|op| op.request.cell().map(|cell| PendingMark { op: op.id, cell, kind: op.request.name().into() }))
        .collect();
    let items = state
        .items
        .0
        .iter()
        .map(|i| ItemMark { id: i.stock.id, item: i.stock.stock.item(), at: i.at, items: i.stock.stock.items(units) })
        .collect();
    let spoil = crate::plan::spoil_coming(state, world);
    let blocked_job = |id| {
        let entity = ecs.resource::<cubarium_voxel_fauna::ecs::IdIndex>().get(id)?;
        ecs.get::<crate::Job>(entity)?.blocked
    };
    let mut blocked_cells = Vec::new();
    let orders = crate::plan::PlanOrders::of(state);
    for piece in &state.plan.pieces {
        for pc in &piece.cells {
            if crate::plan::cell_state(state, world, &orders, piece, pc, spoil, &blocked_job).0 == "blocked" {
                blocked_cells.push(pc.cell);
            }
        }
    }
    ColonyMarks { version: 0, plan_version: 0, designations, ghosts, pending, items, stores, workbenches, grills, blocked_cells, standing }
}

/// **Publish** after a Commit: the state's marks, a new version only when they changed.
pub fn publish(ecs: &mut EcsWorld, world: &cubarium_voxel::VoxelView<'_>) {
    if !ecs.contains_resource::<ColonyState>() { return; }
    let fresh = of(ecs, world);
    let last = ecs.get_resource::<PublishedMarks>().map(|m| m.0.clone()).unwrap_or_default();
    if fresh.same_content(&last) && (last.version > 0 || fresh.is_empty()) {
        return;
    }
    let version = last.version + 1;
    let plan_version = if last.plan_version != 0 && fresh.plan_cells().eq(last.plan_cells()) {
        last.plan_version
    } else { version };
    ecs.insert_resource(PublishedMarks(Arc::new(ColonyMarks { version, plan_version, ..fresh })));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Delivery, Designation, DesignationKind, Geometry, SiteCell};
    use cubarium_voxel::{Config, Material, World};
    use cubarium_voxel_fauna::Fauna;

    #[test]
    fn stock_publishes_without_revising_the_blocked_build_footprint() {
        let world = World::empty(Config { width: 16, height: 8, depth: 16, ..Default::default() });
        let mut fauna = Fauna::new(Default::default());
        crate::install(&mut fauna).unwrap();
        fauna.ecs_mut().insert_resource(Geometry::new(world.config()));
        let footprint = [[2, 2, 3], [3, 2, 3]];
        let mut sites: Vec<_> = footprint.iter().map(|&c| SiteCell::new(c, Material::Soil, None)).collect();
        sites.push(SiteCell { built: true, ..SiteCell::new([4, 2, 3], Material::Soil, None) });
        let id = crate::place_building(&mut fauna, BuildingKind::Shelter, [2, 1, 3], sites, 0.).unwrap();
        {
            let mut state = fauna.ecs_mut().resource_mut::<ColonyState>();
            let mut order = Designation::new(state.ids.take(), DesignationKind::Build { blueprint: id }, 0, 1, Delivery::Instant);
            order.blocked = Some(crate::Blocked::Unreachable);
            state.designations.push(order);
        }
        let store = crate::place_store(&mut fauna, [0.; 3], world.config().voxel_m, 10.).unwrap();
        publish(fauna.ecs_mut(), &world.view());
        let before = crate::marks(&fauna);
        let blocked: Vec<_> = before.plan_cells().filter(|(_, blocked)| *blocked).map(|(cell, _)| cell).collect();
        assert_eq!(blocked, footprint);

        {
            let mut state = fauna.ecs_mut().resource_mut::<ColonyState>();
            let lot = crate::Held { id: state.ids.take(), stock: crate::Stock::cells(Material::Rock, 1) };
            state.stores.get_mut(store).unwrap().lots.push(lot);
        }
        publish(fauna.ecs_mut(), &world.view());
        let after = crate::marks(&fauna);
        assert!(after.version > before.version);
        assert_ne!(before.plan_version, 0);
        assert_eq!(after.plan_version, before.plan_version);
    }

    #[test]
    fn a_grill_mark_tracks_completion_and_only_its_built_cells() {
        let world = World::empty(Config { width: 16, height: 8, depth: 16, ..Default::default() });
        let mut fauna = Fauna::new(Default::default());
        crate::install(&mut fauna).unwrap();
        fauna.ecs_mut().insert_resource(Geometry::new(world.config()));
        let origin = [3, 0, 4];
        let sites = [[3, 1, 4], [4, 1, 4]];
        let cells = sites.map(|c| SiteCell::new(c, Material::StoneWall, None));
        let id = crate::place_building(&mut fauna, BuildingKind::Grill, origin, cells.to_vec(), 0.0).unwrap();
        publish(fauna.ecs_mut(), &world.view());
        let before = crate::marks(&fauna);
        assert_eq!(before.standing, [StandingMark { id, kind: StandingKind::Grill, origin, built: false, cells: vec![] }]);
        assert_eq!(before.grills[0].id, id);

        {
            let mut state = fauna.ecs_mut().resource_mut::<ColonyState>();
            let b = state.buildings.get_mut(id).unwrap();
            for c in &mut b.cells {
                c.built = true;
            }
            b.complete = true;
        }
        publish(fauna.ecs_mut(), &world.view());
        let after = crate::marks(&fauna);
        assert!(after.version > before.version);
        assert_eq!(after.standing, [StandingMark { id, kind: StandingKind::Grill, origin, built: true, cells: sites.to_vec() }]);
    }

    /// MODELS-WORLD-TESTS (independent): what the renderer is told stands. A store, a
    /// workbench, a hunter's rack, a latrine and a beacon are drawn as models; a shelter is
    /// not. A building is built when complete and a beacon when its delivery arrived; a
    /// building's `cells` are only the cells it has built (the ones a model stands in for).
    /// Completing a building or a beacon arriving publishes new marks even when nothing else
    /// changed.
    #[test]
    fn standing_marks_say_what_stands_and_follow_it_being_built() {
        let world = World::empty(Config { width: 16, height: 8, depth: 16, ..Default::default() });
        let mut fauna = Fauna::new(Default::default());
        crate::install(&mut fauna).unwrap();
        fauna.ecs_mut().insert_resource(Geometry::new(world.config()));
        let timber = |cell, built| SiteCell { built, ..SiteCell::new(cell, Material::TimberWall, None) };
        let rack = crate::place_building(&mut fauna, BuildingKind::HuntersRack, [5, 0, 5], vec![timber([5, 1, 5], true), timber([5, 2, 5], false)], 0.).unwrap();
        let shelter = crate::place_building(&mut fauna, BuildingKind::Shelter, [9, 0, 9], vec![timber([9, 1, 9], true)], 0.).unwrap();
        crate::place_store(&mut fauna, [1.5 * world.config().voxel_m, world.config().voxel_m, 2.5 * world.config().voxel_m], world.config().voxel_m, 10.).unwrap();
        let terms = crate::beacons::Terms { kind: crate::query::BrushKind::Gather, at: [12, 0, 3], radius: 2.0, crew: None, until: None, dots: None };
        let beacon = crate::beacons::place(&mut fauna, terms, true).unwrap();
        publish(fauna.ecs_mut(), &world.view());
        let first = crate::marks(&fauna);
        let of = |m: &ColonyMarks, id: u64| m.standing.iter().find(|s| s.id == id).cloned();
        assert!(of(&first, shelter).is_none(), "a shelter is not drawn as a model");
        let r = of(&first, rack).expect("the rack stands");
        assert_eq!((r.kind, r.origin, r.built), (StandingKind::HuntersRack, [5, 0, 5], false), "{r:?}");
        assert_eq!(r.cells, vec![[5, 1, 5]], "only the rack's built cells are the model's to stand in for");
        let store = first.standing.iter().find(|s| s.kind == StandingKind::Store).expect("the store stands");
        assert_eq!((store.origin, store.built), ([1, 1, 2], true), "a dev-placed store has nothing to build");
        let b = of(&first, beacon).expect("the beacon stands");
        assert_eq!((b.kind, b.origin, b.built), (StandingKind::Beacon, [12, 0, 3], false), "not arrived yet: {b:?}");
        let ids: Vec<u64> = first.standing.iter().map(|s| s.id).collect();
        assert_eq!(ids.iter().collect::<std::collections::HashSet<_>>().len(), ids.len(), "one standing mark per id: {ids:?}");

        {
            let mut state = fauna.ecs_mut().resource_mut::<ColonyState>();
            let b = state.buildings.get_mut(rack).unwrap();
            b.cell_mut([5, 2, 5]).unwrap().built = true;
            b.complete = true;
        }
        publish(fauna.ecs_mut(), &world.view());
        let built = crate::marks(&fauna);
        assert!(built.version > first.version, "the rack completing published nothing new");
        let r = of(&built, rack).unwrap();
        assert!(r.built, "a complete rack is built");
        assert_eq!(r.cells, vec![[5, 1, 5], [5, 2, 5]]);

        {
            let mut state = fauna.ecs_mut().resource_mut::<ColonyState>();
            state.beacons.0.iter_mut().find(|b| b.id == beacon).unwrap().arrived = Some(1);
        }
        publish(fauna.ecs_mut(), &world.view());
        let arrived = crate::marks(&fauna);
        assert!(arrived.version > built.version, "the beacon arriving published nothing new");
        assert!(of(&arrived, beacon).unwrap().built, "an arrived beacon is built");
    }
}
