//! **Identified scent marks** (BONDS stage 1, the bond plan of 2026-12-04 §2 "Marks" and
//! "Reading a mark"): who marked a patch of ground, and when. Unlike the scent field
//! ([`crate::scent`], diffusing levels that never name an individual) a mark names its marker,
//! never diffuses, and only fades, at read time.
//!
//! - **The field** ([`MarkField`]): a sparse map from a column cell (`social.mark_cell_m` on a
//!   side, x wrapping round the world, height ignored) to at most [`PER_CELL`] marks, each a
//!   marker id and the tick it was laid. Cells nobody marked hold nothing.
//! - **Laying** ([`MarkField::lay`]): in its cell a new mark replaces the same marker's, then
//!   takes an empty entry, then replaces the most faded (the oldest). It writes the shared
//!   field, so its caller lays **in a serial lane, in body order** (the sense pass's fold).
//! - **Reading** ([`MarkField::read`]): each mark with its fade, `0.5^(age / half_life)`; a
//!   mark counts while that is above `mark_fresh`.
//! - **Classing** ([`MarkField::classify`]): through the reader's own bond slots only — self;
//!   packmate (a tie, not a rival's, at `group_level` or above); known neighbour (a rival, or
//!   any other tie below `group_level`); stranger (no live slot). Two readers with different
//!   slots class one mark differently. Distance from home is never read.
//! - **Saved by name** as `(cell, marker, laid)` rows with the cell size; a changed cell knob
//!   drops the marks, as the scent field drops its levels.

use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};

use crate::DT;
use crate::bonds::{BondKind, Bonds, Rules};

/// The most marks one cell holds.
pub const PER_CELL: usize = 4;

/// **A cell's key**: its column `(x, z)` in cells, packed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MarkCell(pub u64);

impl MarkCell {
    /// The cell holding the point `(x_m, z_m)` (metres) in a world `width_m` wide (x wraps; 0
    /// or less: no wrap), at cells of `cell_m`.
    pub fn at(x_m: f64, z_m: f64, width_m: f64, cell_m: f64) -> MarkCell {
        let x = if width_m > 0.0 { x_m.rem_euclid(width_m) } else { x_m };
        let c = |v: f64| if cell_m > 0.0 && v.is_finite() { (v.max(0.0) / cell_m).floor() as u32 } else { 0 };
        MarkCell((u64::from(c(x)) << 32) | u64::from(c(z_m)))
    }
}

/// One mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mark {
    pub marker: u64,
    pub laid: u64,
}

/// **A mark's class** to one reader (module note).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkClass {
    Own,
    Packmate,
    Neighbour,
    Stranger,
}

/// **What a reader makes of a cell** ([`MarkField::classify`]): the freshest fade per class
/// among the cell's fresh marks (0: none of that class).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Ground {
    #[serde(default)]
    pub own: f64,
    #[serde(default)]
    pub packmate: f64,
    #[serde(default)]
    pub neighbour: f64,
    #[serde(default)]
    pub stranger: f64,
}

impl Ground {
    /// Its own ground: a fresh mark of its own or a packmate's.
    pub fn is_own(&self) -> bool {
        self.own > 0.0 || self.packmate > 0.0
    }

    /// Foreign ground: fresh neighbours' or strangers' marks, and no own mark.
    pub fn is_foreign(&self) -> bool {
        !self.is_own() && (self.neighbour > 0.0 || self.stranger > 0.0)
    }
}

/// **The mark field** (module note), on the layer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MarkField {
    /// The cell side the marks were laid at, metres (0 before the first).
    cell_m: f64,
    cells: FxHashMap<MarkCell, [Option<Mark>; PER_CELL]>,
}

impl MarkField {
    /// Whether no cell holds a mark.
    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    /// The cells marked.
    pub fn len(&self) -> usize {
        self.cells.len()
    }

    /// The cell side its marks were laid at, metres.
    pub fn cell_m(&self) -> f64 {
        self.cell_m
    }

    /// Whether the field was laid at `r`'s cell size (else it reads as empty).
    fn current(&self, r: &Rules) -> bool {
        self.cell_m == r.social.mark_cell_m
    }

    /// **A mark laid** by `marker` in `cell` at tick `now` (module note). The shared field: its
    /// caller lays in a serial lane, in body order. A field laid at another cell size is
    /// cleared first.
    pub fn lay(&mut self, r: &Rules, cell: MarkCell, marker: u64, now: u64) {
        if !self.current(r) {
            self.cells.clear();
            self.cell_m = r.social.mark_cell_m;
        }
        let entries = self.cells.entry(cell).or_insert([None; PER_CELL]);
        let i = entries
            .iter()
            .position(|m| m.is_some_and(|m| m.marker == marker))
            .or_else(|| entries.iter().position(Option::is_none))
            .unwrap_or_else(|| (0..PER_CELL).min_by_key(|&i| (entries[i].map_or(0, |m| m.laid), i)).unwrap_or(0));
        entries[i] = Some(Mark { marker, laid: now });
    }

    /// The tick `marker` last marked `cell` (for its refresh), if its mark is still there.
    pub fn laid_by(&self, r: &Rules, cell: MarkCell, marker: u64) -> Option<u64> {
        if !self.current(r) {
            return None;
        }
        self.cells.get(&cell)?.iter().flatten().find(|m| m.marker == marker).map(|m| m.laid)
    }

    /// **The marks of `cell` at tick `now`**, each with its fade `0.5^(age / half_life)`, in
    /// the cell's order.
    pub fn read(&self, r: &Rules, cell: MarkCell, now: u64) -> impl Iterator<Item = (Mark, f64)> + '_ {
        let half = r.social.mark_half_life_days * r.day_s;
        let entries = if self.current(r) { self.cells.get(&cell) } else { None };
        entries.into_iter().flatten().flatten().map(move |&m| {
            let age = now.saturating_sub(m.laid) as f64 * DT;
            let fade = if half > 0.0 { 0.5f64.powf(age / half) } else if age > 0.0 { 0.0 } else { 1.0 };
            (m, fade)
        })
    }

    /// **`cell` as `reader` reads it** at tick `now`, through its own bond table `bonds`
    /// (module note): the freshest fade per class among the fresh marks.
    pub fn classify(&self, r: &Rules, cell: MarkCell, now: u64, reader: u64, bonds: Option<&Bonds>) -> Ground {
        let mut g = Ground::default();
        for (m, fade) in self.read(r, cell, now).filter(|&(_, f)| f > r.social.mark_fresh) {
            let slot = match class_of(r, now, reader, bonds, m.marker) {
                MarkClass::Own => &mut g.own,
                MarkClass::Packmate => &mut g.packmate,
                MarkClass::Neighbour => &mut g.neighbour,
                MarkClass::Stranger => &mut g.stranger,
            };
            *slot = slot.max(fade);
        }
        g
    }

    /// Every mark as saved: `(cell, marker, laid)` in cell order, each cell's in its order.
    fn rows(&self) -> Vec<(u64, u64, u64)> {
        let mut cells: Vec<_> = self.cells.iter().collect();
        cells.sort_unstable_by_key(|(c, _)| **c);
        cells.into_iter().flat_map(|(c, e)| e.iter().flatten().map(move |m| (c.0, m.marker, m.laid))).collect()
    }
}

/// **`marker`'s class to `reader`** at tick `now`, through the reader's own slots (module note).
pub fn class_of(r: &Rules, now: u64, reader: u64, bonds: Option<&Bonds>, marker: u64) -> MarkClass {
    if marker == reader {
        return MarkClass::Own;
    }
    match bonds.and_then(|t| t.get(marker, now, r)) {
        None => MarkClass::Stranger,
        Some(b) if matches!(b.kind, BondKind::Rival { .. }) => MarkClass::Neighbour,
        Some(b) if b.read(now, r) >= r.social.group_level => MarkClass::Packmate,
        Some(_) => MarkClass::Neighbour,
    }
}

/// The field in a save (module note).
#[derive(Serialize, Deserialize)]
struct SavedMarks {
    #[serde(default)]
    cell_m: f64,
    #[serde(default)]
    marks: Vec<(u64, u64, u64)>,
}

impl Serialize for MarkField {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        SavedMarks { cell_m: self.cell_m, marks: self.rows() }.serialize(s)
    }
}

impl<'de> Deserialize<'de> for MarkField {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let saved = SavedMarks::deserialize(d)?;
        let mut f = MarkField { cell_m: saved.cell_m, cells: FxHashMap::default() };
        for (c, marker, laid) in saved.marks {
            let e = f.cells.entry(MarkCell(c)).or_insert([None; PER_CELL]);
            if let Some(slot) = e.iter_mut().find(|m| m.is_none()) {
                *slot = Some(Mark { marker, laid });
            }
        }
        Ok(f)
    }
}

impl cubarium_voxel::memory::HeapBytes for MarkField {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, p: &str) {
        crate::memory::map(r, &cubarium_voxel::memory::child(p, "cells"), &self.cells);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Social;

    fn rules() -> Rules {
        Rules { social: Social::VEILHOUND, day_s: 720.0 }
    }

    #[test]
    fn a_cell_holds_four_and_refreshes_the_same_marker_in_place() {
        let r = rules();
        let mut f = MarkField::default();
        let c = MarkCell::at(1.0, 1.0, 100.0, r.social.mark_cell_m);
        for (i, m) in [10, 11, 12, 13].into_iter().enumerate() {
            f.lay(&r, c, m, i as u64);
        }
        f.lay(&r, c, 11, 50);
        let marks: Vec<Mark> = f.read(&r, c, 50).map(|(m, _)| m).collect();
        assert_eq!(marks.len(), 4);
        assert_eq!(marks[1], Mark { marker: 11, laid: 50 }, "refreshed in place");
        // A fifth marker replaces the most faded (10, laid at 0).
        f.lay(&r, c, 14, 60);
        let markers: Vec<u64> = f.read(&r, c, 60).map(|(m, _)| m.marker).collect();
        assert_eq!(markers, vec![14, 11, 12, 13]);
    }

    #[test]
    fn x_wraps_and_height_is_ignored() {
        let cell = 2.0;
        assert_eq!(MarkCell::at(0.5, 3.0, 80.0, cell), MarkCell::at(80.5, 3.0, 80.0, cell));
        assert_ne!(MarkCell::at(0.5, 3.0, 80.0, cell), MarkCell::at(2.5, 3.0, 80.0, cell));
    }

    #[test]
    fn a_mark_fades_at_read_time_by_its_half_life() {
        let r = rules();
        let mut f = MarkField::default();
        let c = MarkCell(0);
        f.lay(&r, c, 1, 0);
        let half = ((r.social.mark_half_life_days * r.day_s) / DT).round() as u64;
        let (_, fade) = f.read(&r, c, half).next().unwrap();
        assert!((fade - 0.5).abs() < 1e-9);
    }

    #[test]
    fn one_mark_is_classed_differently_by_two_readers() {
        let r = rules();
        let mut f = MarkField::default();
        let c = MarkCell(5);
        f.lay(&r, c, 1, 0);
        // Reader 2 is 1's packmate; reader 3 knows 1 a little; reader 4 never met it.
        let mut b2 = Bonds::default();
        b2.note(1, BondKind::Companion, 0.9, 0, &r, 0);
        let mut b3 = Bonds::default();
        b3.note(1, BondKind::Companion, 0.3, 0, &r, 0);
        let g1 = f.classify(&r, c, 1, 1, None);
        let g2 = f.classify(&r, c, 1, 2, Some(&b2));
        let g3 = f.classify(&r, c, 1, 3, Some(&b3));
        let g4 = f.classify(&r, c, 1, 4, None);
        assert!(g1.own > 0.0 && g1.is_own());
        assert!(g2.packmate > 0.0 && g2.is_own());
        assert!(g3.neighbour > 0.0 && g3.is_foreign());
        assert!(g4.stranger > 0.0 && g4.is_foreign());
        // A mark past freshness counts for no one.
        let stale = ((r.social.mark_half_life_days * r.day_s * 3.0) / DT) as u64;
        assert_eq!(f.classify(&r, c, stale, 4, None), Ground::default());
    }

    #[test]
    fn the_field_round_trips_by_name_and_a_changed_cell_size_drops_it() {
        let r = rules();
        let mut f = MarkField::default();
        f.lay(&r, MarkCell(3), 1, 5);
        f.lay(&r, MarkCell(3), 2, 6);
        f.lay(&r, MarkCell(9), 1, 7);
        let bytes = cubarium_voxel::statecodec::encode(&f);
        let back: MarkField = cubarium_voxel::statecodec::decode(&bytes).unwrap();
        assert_eq!(back, f);
        let mut other = r;
        other.social.mark_cell_m = 4.0;
        assert_eq!(back.read(&other, MarkCell(3), 8).count(), 0);
    }
}
