//! **Blueprints, buildings and stores** (colony P1 §2.6.3–5; Astra 9).
//!
//! A building is one record from blueprint to ruin: its cells, each with the material it is
//! built of and the stock it holds — **supplied** while the cell is unbuilt, **embodied** once
//! it is built. So a cancel or a demolition settles from the record, and nothing is lost:
//! - cancelling a blueprint sets every unbuilt cell's supplied stock down as loose items at the
//!   site (a built cell keeps its embodied stock: the building stays, part built);
//! - digging a built cell returns its embodied stock as a load (no loss in P1).
//!
//! What a cell costs in stock is the blueprint's (J-DIG-BUILD's templates, `blueprints.rs`):
//! a wall cell's stock is a knob Wrysk's §8 Q3 sets. Stores hold lots by [`LotKey`], with a
//! capacity in each stock's own unit (FOOD-STAPLE) and room reserved for inbound hauls. Their looks are interim.

use bevy_ecs::prelude::Resource;
use cubarium_voxel::Material;
use serde::{Deserialize, Serialize};

use crate::stock::{Cell, Held, LotKey};

/// What a building is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BuildingKind {
    Store,
    Workbench,
    Shelter,
    /// STATIONS-A: the hunter's rack, a station (`crate::stations`).
    HuntersRack,
    /// PLAN-LAYER: one plan piece's fills (`crate::plan`): free-form cells the AI's plan wants
    /// solid, built by the Build job like any blueprint's. Its cells come and go with the plan.
    Plan,
    /// DIRT-PILE: a covered dirt pile (`crate::pile`): its cells are the piled ones, each
    /// built with its spoil embodied. Never a blueprint: the colony places it.
    DirtPile,
    /// LATRINE: a latrine (`crate::jobs::relieve`): a colonist that needs to go stands on its
    /// origin face, and its waste goes into the soil at that face (its pit).
    Latrine,
    /// CISTERN: the water store (`crate::blueprints`). CISTERN-3: a lined pit in the ground under a
    /// stone kerb and a timber lid with one open draw hatch. CISTERN-2: it has no store; its water
    /// is the world's free water in its pit ([`crate::cisterns`]), at most its volume. Colonists
    /// fill it by fetching water ([`crate::jobs::fetch`]) and drink from it
    /// ([`crate::jobs::drink`]).
    Cistern,
    Grill,
}

impl BuildingKind {
    pub fn name(self) -> &'static str {
        match self {
            BuildingKind::Store => "store",
            BuildingKind::Grill => "grill",
            BuildingKind::Workbench => "workbench",
            BuildingKind::Shelter => "shelter",
            BuildingKind::HuntersRack => "hunters_rack",
            BuildingKind::Plan => "plan",
            BuildingKind::DirtPile => "dirt_pile",
            BuildingKind::Latrine => "latrine",
            BuildingKind::Cistern => "cistern",
        }
    }
}

/// **One cell of a building**: the material it is built of, what it needs to be built
/// (a lot key and an amount in the stock's own unit; none: it costs nothing), and the stock it
/// holds — supplied until `built`, embodied after.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SiteCell {
    pub cell: Cell,
    pub material: Material,
    pub need: Option<(LotKey, f64)>,
    pub stock: Option<Held>,
    pub built: bool,
    /// **Its wear** (WALL-MATERIALS, `crate::wear`): how much of a built wall cell's life water
    /// has used, `0..1`; at 1 it wears out and the cell is unbuilt again. 0 for a cell not built.
    #[serde(default)]
    pub wear: f64,
    /// **Worn out in place** (WALL-MATERIALS): a packed-earth cell water wore back to soil,
    /// which still fills the cell: its rebuild rams that soil again (the Build op expects soil
    /// there, and the cell's own soil counts as one cell of its cost).
    #[serde(default)]
    pub worn: bool,
}

impl SiteCell {
    /// An unbuilt cell of `material` needing `need`, never worn.
    pub fn new(cell: Cell, material: Material, need: Option<(LotKey, f64)>) -> SiteCell {
        SiteCell { cell, material, need, stock: None, built: false, wear: 0.0, worn: false }
    }

    /// What it still needs supplied: its cost, less the one cell of soil a worn earth cell
    /// already holds in place (`in_place`: the world still shows that soil there).
    pub fn need_now(&self, in_place: bool) -> Option<(LotKey, f64)> {
        let (key, qty) = self.need?;
        let qty = if self.worn && in_place { qty - 1.0 } else { qty };
        (qty > 1e-12).then_some((key, qty))
    }

    /// Whether it holds what it needs (nothing needed, or a stock of the key at least the amount).
    pub fn supplied(&self) -> bool {
        match (self.need, &self.stock) {
            (None, _) => true,
            (Some((key, qty)), Some(h)) => h.stock.key() == key && h.stock.qty() >= qty,
            (Some(_), None) => false,
        }
    }
}

/// **CRAFT-SIM: one of a building's parts**: a count of a lot that is no cell of it (a cistern's
/// liner film, a grill's grate of scrap metal: the ship's goods), what it needs (a lot key and an
/// amount in the stock's own unit) and the stock supplied for it. Builders bring every part to
/// the site before they build any cell (`crate::jobs::build`), from the stores like stone; with
/// none stored the site waits (`MissingMaterials`). Once supplied it stays with the building
/// (embodied). A cancelled blueprint with no cell built sets it down loose at the site.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SitePart {
    pub need: (LotKey, f64),
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stock: Option<Held>,
}

impl SitePart {
    pub fn new(key: LotKey, qty: f64) -> SitePart {
        SitePart { need: (key, qty), stock: None }
    }

    /// What it still lacks, in its unit (none: supplied).
    pub fn short(&self) -> Option<(LotKey, f64)> {
        let (key, qty) = self.need;
        let have = self.stock.as_ref().filter(|h| h.stock.key() == key).map_or(0.0, |h| h.stock.qty());
        (have + 1e-12 < qty).then_some((key, qty - have))
    }
}

/// **A building**, from blueprint to built (module note).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Building {
    pub id: u64,
    pub colony: u64,
    pub kind: BuildingKind,
    /// Its origin cell.
    pub origin: Cell,
    /// Its cells, in cell order. A building with no cells (a dev-placed store) is complete.
    pub cells: Vec<SiteCell>,
    /// Every cell built (or none to build).
    pub complete: bool,
    /// Its store, for a store building.
    pub store: Option<u64>,
    #[serde(default, skip_serializing_if = "crate::jobs::craft::Order::empty")]
    pub craft: crate::jobs::craft::Order,
    /// CRAFT-SIM: its parts ([`SitePart`]), in key order; none for most buildings and for every
    /// building placed before parts were counted (an old save's blueprints stay free of them).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<SitePart>,
}

impl Building {
    /// **The wall material its walls are of** (WALL-MATERIALS): its first wall cell's, `None`
    /// for a building with no wall cell (a store, a workbench).
    pub fn wall(&self) -> Option<cubarium_voxel_fauna::settlement::WallMaterial> {
        self.cells.iter().find_map(|c| cubarium_voxel_fauna::settlement::WallMaterial::of(c.material))
    }

    /// Cell `cell` of it.
    pub fn cell(&self, cell: Cell) -> Option<&SiteCell> {
        self.cells.binary_search_by_key(&cell, |c| c.cell).ok().map(|k| &self.cells[k])
    }

    pub fn cell_mut(&mut self, cell: Cell) -> Option<&mut SiteCell> {
        self.cells.binary_search_by_key(&cell, |c| c.cell).ok().map(move |k| &mut self.cells[k])
    }

    /// CRAFT-SIM: the first of its parts still short, and what it lacks (none: all supplied).
    pub fn part_short(&self) -> Option<(LotKey, f64)> {
        self.parts.iter().find_map(SitePart::short)
    }

    /// The origin's centre, metres.
    pub fn at(&self, voxel_m: f64) -> [f64; 3] {
        let c = self.origin;
        [(f64::from(c[0]) + 0.5) * voxel_m, (f64::from(c[1]) + 1.0) * voxel_m, (f64::from(c[2]) + 0.5) * voxel_m]
    }

    /// **Cancel settlement** (§2.6.4): every unbuilt cell's supplied stock taken out, with the
    /// cell's centre (metres) to set it down at. Built cells keep theirs.
    pub fn take_supplied(&mut self, voxel_m: f64) -> Vec<(Held, [f64; 3])> {
        let at = self.at(voxel_m);
        let mut out: Vec<_> = std::mem::take(&mut self.craft).inputs.into_iter().map(|h| (h, at)).collect();
        // CRAFT-SIM: parts go back only while no cell is built (they are embodied after).
        if self.cells.iter().all(|c| !c.built) {
            for p in self.parts.iter_mut() {
                if let Some(h) = p.stock.take() {
                    out.push((h, at));
                }
            }
        }
        for c in self.cells.iter_mut().filter(|c| !c.built) {
            if let Some(h) = c.stock.take() {
                let [x, y, z] = c.cell;
                out.push((h, [(f64::from(x) + 0.5) * voxel_m, f64::from(y) * voxel_m, (f64::from(z) + 0.5) * voxel_m]));
            }
        }
        out
    }
}

/// The buildings, sorted by id (resource; saved).
#[derive(Resource, Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Buildings(pub Vec<Building>);

impl Buildings {
    pub fn get(&self, id: u64) -> Option<&Building> {
        self.0.binary_search_by_key(&id, |b| b.id).ok().map(|k| &self.0[k])
    }

    pub fn get_mut(&mut self, id: u64) -> Option<&mut Building> {
        self.0.binary_search_by_key(&id, |b| b.id).ok().map(move |k| &mut self.0[k])
    }
}

/// **A store**: lots by key, a capacity in each stock's own unit (FOOD-STAPLE: organic units,
/// cells; [`crate::stock::Measure`]), room reserved for inbound hauls. CISTERN-2 (Wrysk,
/// 2026-12-07: "store is its own thing. a big cistern"): a store holds no water (its m³ room is
/// gone; water goes into a cistern, which is world water in a stone tank). A save's old
/// `capacity_m3` is ignored.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Store {
    pub id: u64,
    pub colony: u64,
    /// The building it is in ([`Buildings`]).
    pub building: u64,
    /// Where it is taken from and put into, metres (its building's origin).
    pub at: [f64; 3],
    /// Its capacity for organic stock (bio, meals), organic units.
    pub capacity: f64,
    /// Its capacity for stone and spoil, cells.
    pub capacity_cells: f64,
    /// Its lots, one per key, in key order.
    pub lots: Vec<Held>,
}

impl Store {
    /// Its lot of `key`.
    pub fn lot(&self, key: LotKey) -> Option<&Held> {
        self.lots.binary_search_by_key(&key, |h| h.stock.key()).ok().map(|k| &self.lots[k])
    }

    /// Item units held ([`crate::stock::Stock::items`]): the UI's count only.
    pub fn held_items(&self, units: &cubarium_voxel_fauna::ItemUnits) -> f64 {
        self.lots.iter().map(|h| h.stock.items(units)).sum()
    }

    /// Its capacity in `m`.
    pub fn capacity_of(&self, m: crate::stock::Measure) -> f64 {
        match m {
            crate::stock::Measure::Organic => self.capacity,
            crate::stock::Measure::Cells => self.capacity_cells,
            // CISTERN-2: no store takes water.
            crate::stock::Measure::M3 => 0.0,
        }
    }

    /// What it holds in `m` ([`crate::stock::Stock::qty`] of its lots counted in it).
    pub fn held(&self, m: crate::stock::Measure) -> f64 {
        self.lots.iter().filter(|h| h.stock.measure() == m).map(|h| h.stock.qty()).sum()
    }
}

/// The stores, sorted by id (resource; saved).
#[derive(Resource, Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Stores(pub Vec<Store>);

impl Stores {
    pub fn get(&self, id: u64) -> Option<&Store> {
        self.0.binary_search_by_key(&id, |s| s.id).ok().map(|k| &self.0[k])
    }

    pub fn get_mut(&mut self, id: u64) -> Option<&mut Store> {
        self.0.binary_search_by_key(&id, |s| s.id).ok().map(move |k| &mut self.0[k])
    }
}
