//! **Map editor checkpoint 3: undo transactions** (`design/handoffs/map-editor-3-contract-2026-10-24.md`
//! §3). The history of the editor's edits as transactions: a brush stroke's cells (first `was`,
//! last `now`), the life an op removed, added or moved, a hose stroke's pours, a water input's
//! before and after. MAP-SCULPT owns the engine (this file and the replay in
//! [`super::map_sculpt`]); MAP-HAND records its one-shot ops with [`UndoStack::record`].
//!
//! - **Grouping**: a stroke's steps extend one open transaction ([`UndoStack::open_or_extend`]);
//!   it closes on `stroke_end`, a step of another stroke, any recorded op, undo or redo, or
//!   `stroke_idle_ms` without a step.
//! - **Closing** ([`UndoStack::close`]) drops cells that net to no change and a transaction
//!   that nets to nothing, then evicts the oldest while the history is over its budget and
//!   more than one is kept (a transaction larger than the budget alone is kept alone).
//! - **Snapshots**: an open transaction past `undo_snapshot_cells` holds the whole grid,
//!   compressed, instead of its cells ([`Txn::to_snapshot`]).
//! - History is never saved; Blank, Generate, Load and a Populate commit clear it.
use cubarium_voxel::sculpt::{SculptConfig, pack_material};
use cubarium_voxel::{CellChange, Material};
use cubarium_voxel_sim::found::intent::{Entry, Mode};
use rustc_hash::FxHashMap;
use serde_json::{Value, json};
use std::{collections::VecDeque, sync::Arc};

pub(crate) struct Txn {
    /// Session-monotonic; replies name it as `txn`.
    pub id: u64,
    /// "raise", "paint rock", "place frondgrazer", "hose", …
    pub label: String,
    pub stroke: Option<i64>,
    pub terrain: Option<TerrainChange>,
    pub life: Option<LifeChange>,
    pub water: Option<WaterChange>,
    /// Informational: a fade is not undone.
    pub faded_m3: f64,
    /// Its share of the budget, set when it closes ([`Txn::measure`]).
    pub bytes: usize,
}

pub(crate) enum TerrainChange {
    /// Cell → (first was, last now).
    Cells(FxHashMap<u32, (Material, Material)>),
    /// The whole material grid before and after, zstd ([`pack_material`]). `after` is taken
    /// again when it is undone, so a redo lands on exactly what the undo started from.
    Snapshot {
        before: Arc<[u8]>,
        after: Arc<[u8]>,
        cells: usize,
    },
}

/// MAP-HAND's entries (contract §4.1).
pub(crate) struct LifeChange {
    pub removed: Vec<Entry>,
    pub added: Vec<Entry>,
    /// (before, after).
    pub moved: Vec<(Entry, Entry)>,
    /// Set when the op changed the mode. An undo or a redo swaps it with the mode then.
    pub mode_before: Option<Mode>,
}

impl LifeChange {
    pub(crate) fn empty() -> Self {
        Self { removed: Vec::new(), added: Vec::new(), moved: Vec::new(), mode_before: None }
    }

    fn is_empty(&self) -> bool {
        self.removed.is_empty() && self.added.is_empty() && self.moved.is_empty() && self.mode_before.is_none()
    }
}

pub(crate) enum WaterChange {
    /// A hose or drain stroke: the net m³ each cell took, signed (a drain negative).
    Pours(Vec<([u32; 3], f64)>),
    /// A water input (spring, outlet, water_table, lake_level, raised_lake): the `map_edit`
    /// spec that puts it back (`before`) and the one that made it (`after`).
    Input { op: String, before: Value, after: Value },
}

/// An entry's share of the budget: its JSON length.
fn entry_bytes(e: &Entry) -> usize {
    let v = match e {
        Entry::Plant(p) => serde_json::to_string(p),
        Entry::Animal(a) => serde_json::to_string(a),
        Entry::Den(d) => serde_json::to_string(d),
        Entry::Cover(c) => serde_json::to_string(c),
        Entry::Extra(x) => serde_json::to_string(x),
    };
    v.map_or(0, |s| s.len())
}

impl Txn {
    pub(crate) fn new(label: &str, stroke: Option<i64>) -> Self {
        Self { id: 0, label: label.into(), stroke, terrain: None, life: None, water: None, faded_m3: 0.0, bytes: 0 }
    }

    /// Cells at 8 bytes, snapshots at their compressed size, entries at their JSON length,
    /// pours at 20 bytes (contract §3.2).
    pub(crate) fn measure(&self) -> usize {
        let terrain = match &self.terrain {
            None => 0,
            Some(TerrainChange::Cells(m)) => m.len() * 8,
            Some(TerrainChange::Snapshot { before, after, .. }) => before.len() + after.len(),
        };
        let life = self.life.as_ref().map_or(0, |l| {
            l.removed.iter().chain(&l.added).map(entry_bytes).sum::<usize>()
                + l.moved.iter().map(|(a, b)| entry_bytes(a) + entry_bytes(b)).sum::<usize>()
        });
        let water = match &self.water {
            None => 0,
            Some(WaterChange::Pours(p)) => p.len() * 20,
            Some(WaterChange::Input { op, before, after }) => op.len() + before.to_string().len() + after.to_string().len(),
        };
        terrain + life + water
    }

    /// The cells it changed (a snapshot's count).
    #[cfg(test)]
    pub(crate) fn cells(&self) -> usize {
        match &self.terrain {
            None => 0,
            Some(TerrainChange::Cells(m)) => m.len(),
            Some(TerrainChange::Snapshot { cells, .. }) => *cells,
        }
    }

    /// Fold a step's committed cells in: each cell keeps its first `was` and takes the last
    /// `now`. A snapshot transaction needs nothing (its `before` is the grid it started from).
    pub(crate) fn add_cells(&mut self, changes: &[CellChange]) {
        if changes.is_empty() {
            return;
        }
        match self.terrain.get_or_insert_with(|| TerrainChange::Cells(FxHashMap::default())) {
            TerrainChange::Cells(m) => {
                for c in changes {
                    m.entry(c.cell).or_insert((c.was, c.now)).1 = c.now;
                }
            }
            TerrainChange::Snapshot { cells, .. } => *cells += changes.len(),
        }
    }

    /// Turn its cell map into a snapshot of the grid (contract §3.2): `before` is `now` with
    /// every `was` laid back on a copy, `after` is `now`.
    pub(crate) fn to_snapshot(&mut self, now: &[Material]) {
        let Some(TerrainChange::Cells(m)) = &self.terrain else { return };
        let mut before = now.to_vec();
        for (&cell, &(was, _)) in m {
            before[cell as usize] = was;
        }
        let cells = m.len();
        self.terrain = Some(TerrainChange::Snapshot {
            before: pack_material(&before).into(),
            after: pack_material(now).into(),
            cells,
        });
    }

    /// The life part, made on first use.
    pub(crate) fn life_mut(&mut self) -> &mut LifeChange {
        self.life.get_or_insert_with(LifeChange::empty)
    }

    /// Add a hose or drain send's pours, signed.
    pub(crate) fn add_pours(&mut self, cells: &[([u32; 3], f64)], sign: f64) {
        if let WaterChange::Pours(p) = self.water.get_or_insert_with(|| WaterChange::Pours(Vec::new())) {
            p.extend(cells.iter().map(|&(c, m)| (c, sign * m)));
        }
    }

    /// Prune what nets to nothing; `true` when nothing is left to undo.
    fn settle(&mut self) -> bool {
        if let Some(TerrainChange::Cells(m)) = &mut self.terrain {
            m.retain(|_, (was, now)| was != now);
            if m.is_empty() {
                self.terrain = None;
            }
        }
        if self.life.as_ref().is_some_and(LifeChange::is_empty) {
            self.life = None;
        }
        if let Some(WaterChange::Pours(p)) = &mut self.water {
            // One net per cell.
            let mut by: FxHashMap<[u32; 3], f64> = FxHashMap::default();
            for &(c, m) in p.iter() {
                *by.entry(c).or_insert(0.0) += m;
            }
            let mut net: Vec<([u32; 3], f64)> = by.into_iter().filter(|(_, m)| *m != 0.0).collect();
            net.sort_by_key(|(c, _)| (c[1], c[2], c[0]));
            *p = net;
            if p.is_empty() {
                self.water = None;
            }
        }
        self.bytes = self.measure();
        self.terrain.is_none() && self.life.is_none() && self.water.is_none() && self.faded_m3 == 0.0
    }
}

/// **The undo and redo stacks** (`Editor.undo`).
pub(crate) struct UndoStack {
    undo: VecDeque<Txn>,
    redo: Vec<Txn>,
    open: Option<Txn>,
    bytes: usize,
    trimmed: usize,
    next_id: u64,
    /// The budget the last close was given, for a close that has no config to hand.
    budget_bytes: usize,
    /// Evicted since the last [`UndoStack::take_trimmed`], for the `map_undo` notice.
    newly_trimmed: usize,
    /// Why the history was last cleared, while it is still empty.
    cleared: Option<&'static str>,
}

impl Default for UndoStack {
    fn default() -> Self {
        Self {
            undo: VecDeque::new(),
            redo: Vec::new(),
            open: None,
            bytes: 0,
            trimmed: 0,
            next_id: 0,
            budget_bytes: SculptConfig::default().undo_budget_mb << 20,
            newly_trimmed: 0,
            cleared: None,
        }
    }
}

impl UndoStack {
    fn issue(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    /// The open transaction for `stroke`, opened (with `label`) when none is open; one open
    /// for another stroke is closed first.
    pub(crate) fn open_or_extend(&mut self, stroke: Option<i64>, label: &str) -> &mut Txn {
        if self.open.as_ref().is_some_and(|t| t.stroke != stroke) {
            self.close_with(self.budget_bytes);
        }
        if self.open.is_none() {
            let id = self.issue();
            let mut txn = Txn::new(label, stroke);
            txn.id = id;
            self.open = Some(txn);
        }
        self.open.as_mut().expect("transaction opened")
    }

    /// The open transaction, if any.
    pub(crate) fn open(&self) -> Option<&Txn> {
        self.open.as_ref()
    }

    /// **A one-shot op's transaction** (MAP-HAND's place, remove, move, den; a water input):
    /// the open one closes first. Its id.
    pub(crate) fn record(&mut self, mut txn: Txn) -> u64 {
        self.close_with(self.budget_bytes);
        txn.id = self.issue();
        let id = txn.id;
        self.push(txn);
        id
    }

    /// **Close the open transaction** (contract §3.2): pruned, dropped when it nets to
    /// nothing, else kept with the oldest evicted past the budget. Its id when kept.
    pub(crate) fn close(&mut self, budget: &SculptConfig) -> Option<u64> {
        self.budget_bytes = budget.undo_budget_mb.saturating_mul(1 << 20);
        self.close_with(self.budget_bytes)
    }

    fn close_with(&mut self, budget_bytes: usize) -> Option<u64> {
        self.budget_bytes = budget_bytes;
        let mut txn = self.open.take()?;
        if txn.settle() {
            return None;
        }
        let id = txn.id;
        self.push(txn);
        Some(id)
    }

    /// A new transaction on top: the redo stack goes, then the budget is enforced.
    fn push(&mut self, mut txn: Txn) {
        txn.bytes = txn.measure();
        self.undo.push_back(txn);
        self.redo.clear();
        self.cleared = None;
        self.recount();
        self.evict();
    }

    fn recount(&mut self) {
        self.bytes = self.undo.iter().chain(&self.redo).map(|t| t.bytes).sum();
    }

    fn evict(&mut self) {
        while self.bytes > self.budget_bytes && self.undo.len() > 1 {
            if let Some(t) = self.undo.pop_front() {
                self.bytes -= t.bytes;
                self.trimmed += 1;
                self.newly_trimmed += 1;
            }
        }
    }

    pub(crate) fn clear(&mut self, why: &'static str) {
        self.undo.clear();
        self.redo.clear();
        self.open = None;
        self.bytes = 0;
        self.trimmed = 0;
        self.newly_trimmed = 0;
        self.cleared = Some(why);
    }

    /// Evictions since the last call (the `map_undo` notice).
    pub(crate) fn take_trimmed(&mut self) -> usize {
        std::mem::take(&mut self.newly_trimmed)
    }

    /// The next transaction to undo, off its stack.
    pub(crate) fn pop_undo(&mut self) -> Option<Txn> {
        let t = self.undo.pop_back()?;
        self.bytes -= t.bytes;
        Some(t)
    }

    pub(crate) fn pop_redo(&mut self) -> Option<Txn> {
        let t = self.redo.pop()?;
        self.bytes -= t.bytes;
        Some(t)
    }

    /// An undone transaction, onto the redo stack.
    pub(crate) fn push_redo(&mut self, mut t: Txn) {
        t.bytes = t.measure();
        self.bytes += t.bytes;
        self.redo.push(t);
    }

    /// A redone transaction, back onto the undo stack; the redo stack stays.
    pub(crate) fn push_undone_back(&mut self, mut t: Txn) {
        t.bytes = t.measure();
        self.bytes += t.bytes;
        self.undo.push_back(t);
    }

    #[cfg(test)]
    pub(crate) fn depth(&self) -> usize {
        self.undo.len()
    }

    #[cfg(test)]
    pub(crate) fn redo_depth(&self) -> usize {
        self.redo.len()
    }

    /// `map_state().undo` (contract §2.2), `working` from the chunked undo in flight.
    pub(crate) fn value(&self, working: bool) -> Value {
        // The open transaction is what an undo would take first.
        let top = self.open.as_ref().or(self.undo.back());
        let undo_label = match (top, self.cleared) {
            (Some(t), _) => Value::from(t.label.clone()),
            (None, Some(why)) if self.redo.is_empty() => Value::from(why),
            (None, _) if self.trimmed > 0 => Value::from(format!("{} oldest edits dropped to stay under the undo budget", self.trimmed)),
            _ => Value::Null,
        };
        json!({
            "can_undo": top.is_some() && !working,
            "can_redo": !self.redo.is_empty() && !working,
            "undo_label": undo_label,
            "redo_label": self.redo.last().map(|t| t.label.clone()),
            "depth": self.undo.len() + usize::from(self.open.is_some()),
            "redo_depth": self.redo.len(),
            "bytes": self.bytes + self.open.as_ref().map_or(0, Txn::measure),
            "budget_bytes": self.budget_bytes,
            "trimmed": self.trimmed,
            "working": working,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cells(n: u32, at: u32) -> Vec<CellChange> {
        (0..n).map(|k| CellChange { cell: at + k, was: Material::Air, now: Material::Soil }).collect()
    }

    fn one(stack: &mut UndoStack, stroke: i64, n: u32, cfg: &SculptConfig) -> Option<u64> {
        stack.open_or_extend(Some(stroke), "raise").add_cells(&cells(n, stroke as u32 * 1000));
        stack.close(cfg)
    }

    #[test]
    fn steps_of_one_stroke_make_one_transaction_and_another_stroke_closes_it() {
        let mut s = UndoStack::default();
        let a = s.open_or_extend(Some(1), "raise").id;
        s.open_or_extend(Some(1), "raise").add_cells(&cells(3, 0));
        assert_eq!(s.open_or_extend(Some(1), "raise").id, a, "the same stroke extends");
        s.open_or_extend(Some(1), "raise").add_cells(&cells(2, 10));
        assert_eq!(s.depth(), 0, "still open");
        let b = s.open_or_extend(Some(2), "lower").id;
        assert_ne!(a, b);
        assert_eq!(s.depth(), 1, "a different stroke closed the first");
        let t = s.pop_undo().unwrap();
        assert_eq!((t.id, t.cells()), (a, 5));
    }

    #[test]
    fn a_stroke_that_nets_to_nothing_is_dropped() {
        let mut s = UndoStack::default();
        let cfg = SculptConfig::default();
        let t = s.open_or_extend(Some(1), "raise");
        t.add_cells(&[CellChange { cell: 4, was: Material::Air, now: Material::Soil }]);
        t.add_cells(&[CellChange { cell: 4, was: Material::Soil, now: Material::Air }]);
        assert_eq!(s.close(&cfg), None);
        assert_eq!(s.depth(), 0);
    }

    #[test]
    fn past_the_budget_the_oldest_go_and_undo_stops_at_the_oldest_kept() {
        let mut s = UndoStack::default();
        // 1 MB budget; each stroke 40 000 cells × 8 bytes = 320 000 bytes: three fit, a fourth does not.
        let cfg = SculptConfig { undo_budget_mb: 1, ..SculptConfig::default() };
        let ids: Vec<u64> = (1..=5).map(|k| one(&mut s, k, 40_000, &cfg).unwrap()).collect();
        assert_eq!(s.depth(), 3);
        assert_eq!(s.value(false)["trimmed"], 2);
        assert_eq!(s.take_trimmed(), 2);
        let undone: Vec<u64> = std::iter::from_fn(|| s.pop_undo().map(|t| t.id)).collect();
        assert_eq!(undone, vec![ids[4], ids[3], ids[2]]);
        // Larger than the budget alone: kept, as the only one.
        let mut s = UndoStack::default();
        one(&mut s, 1, 10, &cfg).unwrap();
        one(&mut s, 2, 200_000, &cfg).unwrap();
        assert_eq!(s.depth(), 1);
        assert_eq!(s.pop_undo().unwrap().cells(), 200_000);
    }

    #[test]
    fn a_new_edit_clears_redo_and_clear_says_why() {
        let mut s = UndoStack::default();
        let cfg = SculptConfig::default();
        one(&mut s, 1, 3, &cfg);
        let t = s.pop_undo().unwrap();
        s.push_redo(t);
        assert_eq!(s.redo_depth(), 1);
        one(&mut s, 2, 3, &cfg);
        assert_eq!(s.redo_depth(), 0);
        s.clear("history cleared by Populate");
        let v = s.value(false);
        assert_eq!(v["undo_label"], "history cleared by Populate");
        assert_eq!((v["can_undo"].as_bool(), v["can_redo"].as_bool()), (Some(false), Some(false)));
    }
}
