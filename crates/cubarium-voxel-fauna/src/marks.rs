//! **Pack scent marks** (BONDS stage 1, the bond plan of 2026-12-04 §2 "Marks"; BONDS-ODOUR,
//! Wrysk 2026-12-06: a scent mark carries the pack's odour): which pack marked a patch of
//! ground, and when. Unlike the scent field ([`crate::scent`], diffusing levels that name no
//! pack) a mark carries its marker's whole pack odour ([`crate::odour::Odour`], every key and
//! weight), never diffuses, and only fades, at read time.
//!
//! - **The field** ([`MarkField`]): a sparse map from a column cell (`social.mark_cell_m` on a
//!   side, x wrapping round the world, height ignored) to at most [`PER_CELL`] marks, each an
//!   odour and the tick it was laid. Cells nobody marked hold nothing.
//! - **Laying** ([`MarkField::lay`]): in its cell a new mark replaces its own pack's (the mark
//!   whose odour matches the marker's by the overlap rule, the closest match: any packmate
//!   refreshes its pack's mark, and the refreshed mark carries the refresher's odour), then
//!   takes an empty entry, then replaces the most faded (the oldest). It writes the shared
//!   field, so its caller lays **in a serial lane, in body order** (the sense pass's fold).
//! - **Reading** ([`MarkField::read`]): each mark with its fade, `0.5^(age / half_life)`; a
//!   mark counts while that is above `mark_fresh`.
//! - **Classing** ([`MarkField::classify`]): by the same overlap rule and knob that class a
//!   hound ([`crate::odour::same_pack`], `social.odour_match`): its pack's ground when the
//!   mark's odour matches the reader's, foreign when it does not. A mark outlives its marker:
//!   it is its pack's, not the body's. Distance from home is never read.
//! - **Saved by name** as `(cell, laid, [(key, weight)])` rows (only the keys a mark carries)
//!   with the cell size; a changed cell knob drops the marks, as the scent field drops its
//!   levels.

use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};

use crate::DT;
use crate::bonds::Rules;
use crate::odour::Odour;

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
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mark {
    /// Its marker's pack odour, whole.
    pub odour: Odour,
    pub laid: u64,
}

/// **What a reader makes of a cell** ([`MarkField::classify`]): the freshest fade among the
/// cell's fresh marks of its own pack's odour, and among those of other odours (0: none).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Ground {
    #[serde(default)]
    pub own: f64,
    #[serde(default)]
    pub foreign: f64,
}

impl Ground {
    /// Its own ground: a fresh mark of its pack's odour.
    pub fn is_own(&self) -> bool {
        self.own > 0.0
    }

    /// Foreign ground: fresh marks of other odours, and none of its pack's.
    pub fn is_foreign(&self) -> bool {
        !self.is_own() && self.foreign > 0.0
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

    /// The entry of `cell` holding `odour`'s pack's mark: the mark whose odour matches it at
    /// `odour_match` ([`crate::odour::same_pack`]), the closest (the earlier entry on a tie).
    fn own_entry(&self, r: &Rules, cell: MarkCell, odour: &Odour) -> Option<usize> {
        let entries = self.cells.get(&cell)?;
        let mut best: Option<(usize, f64)> = None;
        for (i, m) in entries.iter().enumerate() {
            let Some(m) = m else { continue };
            if !crate::odour::same_pack(r, Some(&m.odour), Some(odour)) {
                continue;
            }
            let o = m.odour.overlap(odour);
            if best.is_none_or(|(_, b)| o > b) {
                best = Some((i, o));
            }
        }
        best.map(|b| b.0)
    }

    /// **A mark of pack odour `odour` laid** in `cell` at tick `now` (module note). The shared
    /// field: its caller lays in a serial lane, in body order. A field laid at another cell size
    /// is cleared first.
    pub fn lay(&mut self, r: &Rules, cell: MarkCell, odour: &Odour, now: u64) {
        if !self.current(r) {
            self.cells.clear();
            self.cell_m = r.social.mark_cell_m;
        }
        let own = self.own_entry(r, cell, odour);
        let entries = self.cells.entry(cell).or_insert([None; PER_CELL]);
        let i = own
            .or_else(|| entries.iter().position(Option::is_none))
            .unwrap_or_else(|| (0..PER_CELL).min_by_key(|&i| (entries[i].map_or(0, |m| m.laid), i)).unwrap_or(0));
        entries[i] = Some(Mark { odour: *odour, laid: now });
    }

    /// The tick `odour`'s pack last marked `cell` (for its refresh), if its mark is still
    /// there (the mark [`MarkField::lay`] would refresh).
    pub fn laid_by(&self, r: &Rules, cell: MarkCell, odour: &Odour) -> Option<u64> {
        if !self.current(r) {
            return None;
        }
        let i = self.own_entry(r, cell, odour)?;
        self.cells.get(&cell)?[i].map(|m| m.laid)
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

    /// **`cell` as a reader of pack odour `odour` reads it** at tick `now` (module note): the
    /// freshest fade of the fresh marks its odour matches and of those it does not. A reader
    /// with no odour (`None`) has no ground of its own.
    pub fn classify(&self, r: &Rules, cell: MarkCell, now: u64, odour: Option<&Odour>) -> Ground {
        let mut g = Ground::default();
        for (m, fade) in self.read(r, cell, now).filter(|&(_, f)| f > r.social.mark_fresh) {
            let slot = if crate::odour::same_pack(r, Some(&m.odour), odour) { &mut g.own } else { &mut g.foreign };
            *slot = slot.max(fade);
        }
        g
    }

    /// Every mark as saved: `(cell, laid, [(key, weight)])` in cell order, each cell's in its
    /// order, only the keys it carries.
    fn rows(&self) -> Vec<SavedMark> {
        let mut cells: Vec<_> = self.cells.iter().collect();
        cells.sort_unstable_by_key(|(c, _)| **c);
        cells
            .into_iter()
            .flat_map(|(c, e)| e.iter().flatten().map(move |m| (c.0, m.laid, m.odour.saved())))
            .collect()
    }
}

/// One mark in a save: its cell, the tick it was laid, its odour's keys and weights.
type SavedMark = (u64, u64, Vec<(u64, f32)>);

/// The field in a save (module note).
#[derive(Serialize, Deserialize)]
struct SavedMarks {
    #[serde(default)]
    cell_m: f64,
    #[serde(default)]
    marks: Vec<SavedMark>,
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
        for (c, laid, keys) in saved.marks {
            let odour = Odour::of_entries(&keys);
            let e = f.cells.entry(MarkCell(c)).or_insert([None; PER_CELL]);
            if let Some(slot) = e.iter_mut().find(|m| m.is_none()) {
                *slot = Some(Mark { odour, laid });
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

    /// The one-key odour of `k`.
    fn o(k: u64) -> Odour {
        Odour::of_key(k)
    }

    fn keys_of(f: &MarkField, r: &Rules, c: MarkCell, now: u64) -> Vec<u64> {
        f.read(r, c, now).filter_map(|(m, _)| m.odour.key()).collect()
    }

    #[test]
    fn a_cell_holds_four_and_refreshes_the_same_key_in_place() {
        let r = rules();
        let mut f = MarkField::default();
        let c = MarkCell::at(1.0, 1.0, 100.0, r.social.mark_cell_m);
        for (i, m) in [10, 11, 12, 13].into_iter().enumerate() {
            f.lay(&r, c, &o(m), i as u64);
        }
        f.lay(&r, c, &o(11), 50);
        let marks: Vec<Mark> = f.read(&r, c, 50).map(|(m, _)| m).collect();
        assert_eq!(marks.len(), 4);
        assert_eq!(marks[1], Mark { odour: o(11), laid: 50 }, "refreshed in place");
        // A fifth pack replaces the most faded (10, laid at 0).
        f.lay(&r, c, &o(14), 60);
        assert_eq!(keys_of(&f, &r, c, 60), vec![14, 11, 12, 13]);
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
        f.lay(&r, c, &o(1), 0);
        let half = ((r.social.mark_half_life_days * r.day_s) / DT).round() as u64;
        let (_, fade) = f.read(&r, c, half).next().unwrap();
        assert!((fade - 0.5).abs() < 1e-9);
    }

    #[test]
    fn a_mark_is_its_packs_ground_and_foreign_to_any_other_odour() {
        let r = rules();
        let mut f = MarkField::default();
        let c = MarkCell(5);
        // Pack 1 marks; a reader of odour 1 (any packmate, the marker or not) reads its own
        // ground; a reader of odour 2 reads foreign ground; one with no odour has no own ground.
        f.lay(&r, c, &o(1), 0);
        let mine = f.classify(&r, c, 1, Some(&o(1)));
        let theirs = f.classify(&r, c, 1, Some(&o(2)));
        let none = f.classify(&r, c, 1, None);
        assert!(mine.is_own() && !mine.is_foreign());
        assert!(theirs.is_foreign() && !theirs.is_own());
        assert!(none.is_foreign());
        // A packmate's mark over a foreign one makes the cell its own again.
        f.lay(&r, c, &o(2), 1);
        assert!(f.classify(&r, c, 1, Some(&o(1))).is_own());
        // A mark past freshness counts for no one.
        let stale = ((r.social.mark_half_life_days * r.day_s * 3.0) / DT) as u64;
        assert_eq!(f.classify(&r, c, stale, Some(&o(2))), Ground::default());
    }

    #[test]
    fn a_mark_is_classed_by_the_overlap_rule_not_by_its_heaviest_key() {
        // BONDS-ODOUR2 follow-up 1. The knob at 0.6: a blended marker (A 0.55, B 0.45) and a
        // reader (B 0.55, A 0.45) share 0.9 though their heaviest keys differ: own ground. A
        // reader of B alone shares 0.45: foreign. A reader of A alone shares 0.55: foreign.
        let r = rules();
        assert!((r.social.odour_match - 0.6).abs() < 1e-9, "fixture: worked at odour_match 0.6");
        let (a, b) = (1, 2);
        let marker = Odour::from_weights([(a, 0.55), (b, 0.45)]);
        let reader = Odour::from_weights([(b, 0.55), (a, 0.45)]);
        assert_ne!(marker.key(), reader.key(), "fixture: heaviest keys differ");
        let mut f = MarkField::default();
        let c = MarkCell(9);
        f.lay(&r, c, &marker, 0);
        assert!(f.classify(&r, c, 1, Some(&reader)).is_own(), "overlap 0.9: own");
        assert!(f.classify(&r, c, 1, Some(&o(b))).is_foreign(), "overlap 0.45: foreign");
        assert!(f.classify(&r, c, 1, Some(&o(a))).is_foreign(), "overlap 0.55: foreign");
        // The reader refreshes that mark in place (its pack's), carrying its own odour now.
        assert_eq!(f.laid_by(&r, c, &reader), Some(0));
        f.lay(&r, c, &reader, 7);
        let marks: Vec<Mark> = f.read(&r, c, 7).map(|(m, _)| m).collect();
        assert_eq!(marks, vec![Mark { odour: reader, laid: 7 }], "one mark, refreshed");
        // Another pack's mark goes beside it, not over it.
        f.lay(&r, c, &o(3), 8);
        assert_eq!(f.read(&r, c, 8).count(), 2);
        assert_eq!(f.laid_by(&r, c, &o(b)), None, "B alone has no mark of its pack here");
    }

    #[test]
    fn the_field_round_trips_by_name_and_a_changed_cell_size_drops_it() {
        let r = rules();
        let mut f = MarkField::default();
        f.lay(&r, MarkCell(3), &o(1), 5);
        f.lay(&r, MarkCell(3), &o(2), 6);
        f.lay(&r, MarkCell(9), &Odour::from_weights([(1, 0.7), (4, 0.2), (5, 0.1)]), 7);
        let bytes = cubarium_voxel::statecodec::encode(&f);
        let back: MarkField = cubarium_voxel::statecodec::decode(&bytes).unwrap();
        assert_eq!(back, f);
        let mut other = r;
        other.social.mark_cell_m = 4.0;
        assert_eq!(back.read(&other, MarkCell(3), 8).count(), 0);
    }
}
