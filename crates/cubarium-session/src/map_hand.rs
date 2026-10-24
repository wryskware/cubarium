//! Checkpoint 3 hand seams; live editing is supplied by MAP-HAND.
#![allow(dead_code)] // These seams have no dispatcher or sculpt callers yet.
use super::{Editor, map_life::EditorLife};
use cubarium_voxel::sculpt::ColumnShift;
use cubarium_voxel_sim::{
    Sim,
    found::{
        intent::{Entry, Placed},
        terrain_life::RuntimeRef,
    },
};

pub(crate) enum Cause {
    Edit,
    Undo,
    Hand,
}
/// The carried reply's fields from contract §2.2.
pub(crate) struct Carried {
    pub id: u64,
    pub kind: &'static str,
    pub from: [u32; 3],
    pub to: [u32; 3],
}
pub(crate) fn remove_entries(
    _e: &mut Editor,
    _sim: &mut Sim,
    _ids: &[u64],
    _cause: Cause,
) -> Vec<Entry> {
    Vec::new()
}
pub(crate) fn restore_entries(_e: &mut Editor, _sim: &mut Sim, _entries: &[Entry]) -> Placed {
    Placed::default()
}
pub(crate) fn move_entry(
    _e: &mut Editor,
    _sim: &mut Sim,
    _before: &Entry,
    _after: &Entry,
) -> Result<(), String> {
    Err("not built".into())
}
pub(crate) fn carry_on_shift(
    _e: &mut Editor,
    _sim: &mut Sim,
    _shifts: &[ColumnShift],
    hits: &[RuntimeRef],
) -> (Vec<Carried>, Vec<RuntimeRef>) {
    (Vec::new(), hits.to_vec())
}
impl EditorLife {
    pub(crate) fn editor_id(&self, _r: &RuntimeRef) -> Option<u64> {
        None
    }
}
