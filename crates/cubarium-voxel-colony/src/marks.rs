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

/// **The colony's marks** (module note). `version` 0 is "no marks yet".
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ColonyMarks {
    pub version: u64,
    pub designations: Vec<DesignationMark>,
    pub ghosts: Vec<GhostMark>,
    pub pending: Vec<PendingMark>,
    /// Planned work blocked at this cell, including digs held out of the job queue.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocked_cells: Vec<Cell>,
    pub items: Vec<ItemMark>,
    pub stores: Vec<BuildingMark>,
    pub workbenches: Vec<BuildingMark>,
}

impl ColonyMarks {
    /// Whether there is nothing to draw.
    pub fn is_empty(&self) -> bool {
        self.blocked_cells.is_empty() && self.designations.is_empty() && self.ghosts.is_empty() && self.pending.is_empty() && self.items.is_empty() && self.stores.is_empty() && self.workbenches.is_empty()
    }

    /// Equal content, whatever the versions.
    pub fn same_content(&self, other: &ColonyMarks) -> bool {
        ColonyMarks { version: 0, ..self.clone() } == ColonyMarks { version: 0, ..other.clone() }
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
                K::Fell { site, .. } | K::Butcher { site } => vec![site_cell(site)],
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
    for b in &state.buildings.0 {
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
            // STATIONS-A: the rack's look is Wrysk's; its built block is its stand-in.
            // DIRT-PILE: a pile's cells are in the world (its cover is the renderer's material).
            // LATRINE: its look is Wrysk's too; its built screen is its stand-in.
            BuildingKind::Shelter | BuildingKind::HuntersRack | BuildingKind::Plan | BuildingKind::DirtPile | BuildingKind::Latrine => {}
        }
    }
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
    for piece in &state.plan.pieces {
        let orders: Vec<_> = state.designations.list.iter()
            .filter(|d| d.plan == Some(piece.id) && d.status != Status::Done).collect();
        for pc in &piece.cells {
            if crate::plan::state_with_orders(state, world, piece, pc, spoil, &blocked_job, orders.iter().copied()).0 == "blocked" {
                blocked_cells.push(pc.cell);
            }
        }
    }
    ColonyMarks { version: 0, designations, ghosts, pending, items, stores, workbenches, blocked_cells }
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
    ecs.insert_resource(PublishedMarks(Arc::new(ColonyMarks { version, ..fresh })));
}
