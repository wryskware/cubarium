//! Checkpoint 3 terrain/life seam; hit detection is supplied by MAP-SCULPT.
use cubarium_voxel::{CellChange, World};
use cubarium_voxel_fauna::Fauna;
use cubarium_voxel_flora::{Flora, Site};

#[derive(Clone, Debug, PartialEq)]
pub enum RuntimeRef {
    Stand(u64),
    Animal(u64),
    Clutch(Site),
    Cover(Site),
    Den(u64),
}

pub fn life_on_cells(
    _world: &World,
    _flora: &Flora,
    _fauna: &Fauna,
    _changed: &[CellChange],
) -> Vec<RuntimeRef> {
    Vec::new()
}
