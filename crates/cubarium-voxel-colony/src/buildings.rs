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
}

impl BuildingKind {
    pub fn name(self) -> &'static str {
        match self {
            BuildingKind::Store => "store",
            BuildingKind::Workbench => "workbench",
            BuildingKind::Shelter => "shelter",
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
}

impl SiteCell {
    /// Whether it holds what it needs (nothing needed, or a stock of the key at least the amount).
    pub fn supplied(&self) -> bool {
        match (self.need, &self.stock) {
            (None, _) => true,
            (Some((key, qty)), Some(h)) => h.stock.key() == key && h.stock.qty() >= qty,
            (Some(_), None) => false,
        }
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
}

impl Building {
    /// Cell `cell` of it.
    pub fn cell(&self, cell: Cell) -> Option<&SiteCell> {
        self.cells.binary_search_by_key(&cell, |c| c.cell).ok().map(|k| &self.cells[k])
    }

    pub fn cell_mut(&mut self, cell: Cell) -> Option<&mut SiteCell> {
        self.cells.binary_search_by_key(&cell, |c| c.cell).ok().map(move |k| &mut self.cells[k])
    }

    /// The origin's centre, metres.
    pub fn at(&self, voxel_m: f64) -> [f64; 3] {
        let c = self.origin;
        [(f64::from(c[0]) + 0.5) * voxel_m, (f64::from(c[1]) + 1.0) * voxel_m, (f64::from(c[2]) + 0.5) * voxel_m]
    }

    /// **Cancel settlement** (§2.6.4): every unbuilt cell's supplied stock taken out, with the
    /// cell's centre (metres) to set it down at. Built cells keep theirs.
    pub fn take_supplied(&mut self, voxel_m: f64) -> Vec<(Held, [f64; 3])> {
        let mut out = Vec::new();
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
/// cells, m³; [`crate::stock::Measure`]), room reserved for inbound hauls.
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
    /// Its capacity for water, m³.
    pub capacity_m3: f64,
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
            crate::stock::Measure::M3 => self.capacity_m3,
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
