//! **The colony ledger** (colony P1 §2.2.7–8): every unit that crossed the colony's boundary,
//! by currency, so the staged audit can close the colony's own books and the three
//! cross-layer equalities.
//!
//! Organic matter, mineral and energy are the plants' and animals' currencies; cells are
//! counted by material; water in m³. No sum mixes units.
//!
//! - `granted_in`: dev grants (a god tool's stock, an explicit external source);
//! - `landed_in`: what a landing brought with it (LANDING-PROVISIONS: the party's meals), an
//!   import from off the world, kept apart from the dev grants;
//! - `from_flora`, `to_flora`: the plants' `colony_*_out` and `colony_*_in`;
//! - `from_fauna`: dead bodies butchered (REMAINS: the animals' `butchered_out`);
//! - `eaten_out`: what colonists ate from colony stock (the animals' `swallowed_colony`);
//! - `burned_out`: an explicit sink, for fuel (J-CRAFT);
//! - cells: granted, dug out of the world into stock, set from stock into the world, and built
//!   and unbuilt (a built cell's stock is its embodied stock, not cells), with what the world
//!   itself showed changing at each committed colony write (`world_delta`);
//! - water: granted, taken from the world, given back (and, a memo, what colonists drank).
//!
//! The colony holds ([`held`]) carries + loose items + stores + supplied + embodied + pending.

use serde::{Deserialize, Serialize};

pub use cubarium_voxel_flora::Taken;

/// Material slots in the per-material cell counts: one per `Material as u8` code, with room
/// for materials to come. DIRT-PILE: 16 (it was 8, every slot taken by WALL-MATERIALS; the
/// pile's cell is code 8). A save written with fewer slots reads the rest as zero
/// ([`slots`]).
pub const MATERIAL_SLOTS: usize = 16;

/// Per material, by `Material as u8`.
pub type PerMaterial<T> = [T; MATERIAL_SLOTS];

/// **A saved per-material row, tolerant of its length** (DIRT-PILE): written as the full row,
/// read from any row up to [`MATERIAL_SLOTS`] long (a save from before the slots grew), the
/// missing slots at zero; a longer row is refused.
pub mod slots {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use super::{PerMaterial, MATERIAL_SLOTS};

    pub fn serialize<T: Serialize, S: Serializer>(row: &PerMaterial<T>, s: S) -> Result<S::Ok, S::Error> {
        row.as_slice().serialize(s)
    }

    pub fn deserialize<'de, T: Deserialize<'de> + Default + Copy, D: Deserializer<'de>>(d: D) -> Result<PerMaterial<T>, D::Error> {
        let v: Vec<T> = Vec::deserialize(d)?;
        if v.len() > MATERIAL_SLOTS {
            return Err(serde::de::Error::custom(format!("a per-material row of {} slots is over {MATERIAL_SLOTS}", v.len())));
        }
        let mut row = [T::default(); MATERIAL_SLOTS];
        row[..v.len()].copy_from_slice(&v);
        Ok(row)
    }
}

fn add(a: &mut Taken, b: Taken) {
    a.organic += b.organic;
    a.mineral += b.mineral;
    a.energy += b.energy;
}

/// **The colony's books** (module note). Saved; a fresh colony's are zero.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ColonyLedger {
    pub granted_in: Taken,
    /// LANDING-PROVISIONS: a landing's provisions (module note). A save from before it reads 0.
    #[serde(default)]
    pub landed_in: Taken,
    pub from_flora: Taken,
    /// REMAINS: meat cut off dead bodies, the animals' `butchered_out`. A save from before it
    /// reads 0.
    #[serde(default)]
    pub from_fauna: Taken,
    pub to_flora: Taken,
    pub eaten_out: Taken,
    pub burned_out: Taken,
    /// Cells a dev grant made.
    #[serde(with = "slots")]
    pub cells_granted_in: PerMaterial<u64>,
    /// Cells dug out of the world into colony stock.
    #[serde(with = "slots")]
    pub cells_from_world: PerMaterial<u64>,
    /// Cells set from colony stock into the world (a fill, a dump).
    #[serde(with = "slots")]
    pub cells_to_world: PerMaterial<u64>,
    /// Cells built into the world from other stock (a wall of timber: its stock is embodied;
    /// DIRT-PILE: a pile cell, its spoil parcel embodied).
    #[serde(with = "slots")]
    pub cells_built: PerMaterial<u64>,
    /// Built cells taken back out (their embodied stock returned; a pile cell taken).
    #[serde(with = "slots")]
    pub cells_unbuilt: PerMaterial<u64>,
    /// **What the world showed** at the colony's committed writes: each written cell's material
    /// before, `-1`, and after, `+1`, read off the world around the batch. The cross-check of
    /// the four flows above (an out-of-range cell the batch skipped, a material that was not
    /// the expected one). Also includes a plan fill's observed external removal when its
    /// embodied stock is recovered as dismantled (`plan::sync`).
    #[serde(with = "slots")]
    pub world_delta: PerMaterial<i64>,
    pub water_granted_in_m3: f64,
    pub water_from_world_m3: f64,
    pub water_to_world_m3: f64,
    /// **CISTERN-2: water colonists drank**, m³: a memo, not a colony flow. A drink takes the
    /// world's water straight into a body (never colony stock) and the body passes it on to the
    /// air (the world's `user_in` falls, its atmosphere's `user_atmosphere_in` rises under the
    /// closed budget; under the open one it leaves the world as evaporation does). A save from
    /// before it reads 0.
    #[serde(default)]
    pub water_drunk_m3: f64,
    #[serde(default)]
    pub water_cooked_m3: f64,
}

impl ColonyLedger {
    pub fn grant(&mut self, t: Taken) {
        add(&mut self.granted_in, t);
    }

    pub fn landed(&mut self, t: Taken) {
        add(&mut self.landed_in, t);
    }

    pub fn from_flora(&mut self, t: Taken) {
        add(&mut self.from_flora, t);
    }

    pub fn from_fauna(&mut self, t: Taken) {
        add(&mut self.from_fauna, t);
    }

    pub fn to_flora(&mut self, t: Taken) {
        add(&mut self.to_flora, t);
    }

    pub fn eaten(&mut self, t: Taken) {
        add(&mut self.eaten_out, t);
    }

    pub fn burned(&mut self, t: Taken) {
        add(&mut self.burned_out, t);
    }

    /// What the colony should hold, organic, mineral and energy: in less out.
    pub fn expected(&self) -> Taken {
        let (g, f, t, e, b, l) = (self.granted_in, self.from_flora, self.to_flora, self.eaten_out, self.burned_out, self.landed_in);
        let a = self.from_fauna;
        Taken {
            organic: g.organic + l.organic + f.organic + a.organic - t.organic - e.organic - b.organic,
            mineral: g.mineral + l.mineral + f.mineral + a.mineral - t.mineral - e.mineral - b.mineral,
            energy: g.energy + l.energy + f.energy + a.energy - t.energy - e.energy - b.energy,
        }
    }

    /// The cells of material slot `m` the colony should hold as cells stock.
    pub fn expected_cells(&self, m: usize) -> i64 {
        self.cells_granted_in[m] as i64 + self.cells_from_world[m] as i64 - self.cells_to_world[m] as i64
    }

    /// The change in the world's cells of material slot `m` the colony's flows say it made.
    pub fn flows_world_delta(&self, m: usize) -> i64 {
        self.cells_to_world[m] as i64 + self.cells_built[m] as i64 - self.cells_from_world[m] as i64 - self.cells_unbuilt[m] as i64
    }

    /// The water the colony should hold, m³.
    pub fn expected_m3(&self) -> f64 {
        self.water_granted_in_m3 + self.water_from_world_m3 - self.water_to_world_m3 - self.water_cooked_m3
    }
}

/// **What the colony holds**, every owner summed ([`crate::ColonyState::held`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Holdings {
    pub taken: Taken,
    /// Cells stock per material slot (embodied stock is counted in `taken`, not here).
    pub cells: PerMaterial<i64>,
    pub m3: f64,
}

/// [`Holdings`] of everything the colony holds: see [`crate::ColonyState::held`].
pub fn held<'a>(stocks: impl IntoIterator<Item = &'a crate::stock::Stock>, flora: &crate::stock::FloraConfig) -> Holdings {
    let mut h = Holdings::default();
    for s in stocks {
        add(&mut h.taken, s.taken(flora));
        if let Some((m, n)) = s.cell_count() {
            h.cells[m as usize] += i64::from(n);
        }
        h.m3 += s.m3();
    }
    h
}
