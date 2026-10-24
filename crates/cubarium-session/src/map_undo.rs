//! Checkpoint 3 transaction seams. Budgeting and replay belong to MAP-SCULPT.
#![allow(dead_code)] // The transaction engine is not wired into the dispatcher yet.
use cubarium_voxel::{Material, sculpt::SculptConfig};
use cubarium_voxel_sim::found::intent::{Entry, Mode};
use rustc_hash::FxHashMap;
use serde_json::Value;
use std::{collections::VecDeque, sync::Arc};

pub(crate) struct Txn {
    pub id: u64,
    pub label: String,
    pub stroke: Option<i64>,
    pub terrain: Option<TerrainChange>,
    pub life: Option<LifeChange>,
    pub water: Option<WaterChange>,
    pub faded_m3: f64,
    pub bytes: usize,
}
pub(crate) enum TerrainChange {
    Cells(FxHashMap<u32, (Material, Material)>),
    Snapshot {
        before: Arc<[u8]>,
        after: Arc<[u8]>,
        cells: usize,
    },
}
pub(crate) struct LifeChange {
    pub removed: Vec<Entry>,
    pub added: Vec<Entry>,
    pub moved: Vec<(Entry, Entry)>,
    pub mode_before: Option<Mode>,
}
pub(crate) enum WaterChange {
    Pours(Vec<([u32; 3], f64)>),
    Input {
        op: String,
        before: Value,
        after: Value,
    },
}
#[derive(Default)]
pub(crate) struct UndoStack {
    undo: VecDeque<Txn>,
    redo: Vec<Txn>,
    open: Option<Txn>,
    bytes: usize,
    trimmed: usize,
    next_id: u64,
}
impl UndoStack {
    fn issue(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }
    pub(crate) fn open_or_extend(&mut self, stroke: Option<i64>, label: &str) -> &mut Txn {
        if self.open.as_ref().is_some_and(|t| t.stroke != stroke) {
            self.keep_open();
        }
        if self.open.is_none() {
            let id = self.issue();
            self.open = Some(Txn {
                id,
                label: label.into(),
                stroke,
                terrain: None,
                life: None,
                water: None,
                faded_m3: 0.0,
                bytes: 0,
            });
        }
        self.open.as_mut().expect("transaction opened")
    }
    pub(crate) fn record(&mut self, mut txn: Txn) -> u64 {
        self.keep_open();
        txn.id = self.issue();
        let id = txn.id;
        self.bytes += txn.bytes;
        self.undo.push_back(txn);
        self.redo.clear();
        id
    }
    fn keep_open(&mut self) -> Option<u64> {
        let txn = self.open.take()?;
        let id = txn.id;
        self.bytes += txn.bytes;
        self.undo.push_back(txn);
        self.redo.clear();
        Some(id)
    }
    /// Seam only: net-zero pruning and budget enforcement are not built yet.
    pub(crate) fn close(&mut self, _budget: &SculptConfig) -> Option<u64> {
        self.keep_open()
    }
    pub(crate) fn clear(&mut self, _why: &'static str) {
        self.undo.clear();
        self.redo.clear();
        self.open = None;
        self.bytes = 0;
        self.trimmed = 0;
    }
}
