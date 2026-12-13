//! FINE-PLANTS-TESTS (independent pass): the fine pass's plant slots on the device. Requirement
//! (the FINE-PLANTS-3 brief, item 3; the owner plays on a 16 GB card): after a plant's models
//! are dropped, the device buffers shrink or are reused so they track the models held.
//!
//! GPU only; skips without an adapter as every test here does. No pictures: puts and the
//! pass's own byte counts.
#![forbid(unsafe_code)]

use super::*;
use crate::fine::{Colour, Fill, Grid, Model, ModelSpec};
use crate::wgpu_backend::render_core::FineScene;

/// What a plant slot holds when no stand draws it (the host's empty model).
fn empty(k: usize) -> Model {
    Model { name: format!("plant slot {k}"), finest: 1.0, rigged: false, levels: Default::default(), palette: Vec::new(), centre: [0.0; 3], radius: 0.0, top: 0.0 }
}

/// `m`^3 lone cubes two voxels apart (six faces each), one level, colour `c`.
fn lattice(m: i32, c: f32) -> Model {
    let cells = (0..m).flat_map(|x| (0..m).flat_map(move |y| (0..m).map(move |z| ([2 * x, 2 * y, 2 * z], 0u16, 0u8))));
    Model::build(
        &ModelSpec { name: format!("lattice {m}"), finest: 1.0, anchor: [0.0; 3], levels: 1, fill: Fill::Ball, rigged: false },
        Grid::from_cells(cells),
        vec![Colour { base: [c, 0.2, 0.4], emit: None }],
    )
    .unwrap()
}

/// **Plant slots give their room back.** Four plant slots, empty; large models put into
/// all of them (about 50 MB together, well past the free room an arena may keep), replaced in
/// turn by smaller ones, then every slot emptied as the host empties a slot no stand draws.
/// The arena held at least the large models at its peak; once every slot is empty it keeps at
/// most a third of that peak (it may keep some free room, never the bulk of what it held).
#[test]
fn fine_plants_indep_emptied_plant_slots_give_the_arena_back() {
    let Some(mut rig) = rig() else { return };
    rig.load(&Scene::empty());
    let mut core = rig.core();
    core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: (0..4).map(empty).collect(), ..Default::default() })).unwrap();
    let bytes = |core: &RenderCore| core.fine_stats().expect("a fine pass").arena_bytes;
    let start = bytes(&core);
    let big: Vec<Model> = (0..4).map(|k| lattice(64, 0.3 + 0.2 * k as f32)).collect();
    let held: u64 = big.iter().map(|m| m.bytes() as u64).sum();
    let mut peak = 0u64;
    for (k, m) in big.iter().enumerate() {
        assert!(core.put_fine_model(&rig.gpu, k, m.clone()).unwrap(), "large model {k} put");
        peak = peak.max(bytes(&core));
    }
    assert!(peak >= held, "fixture: the arena held the large models ({peak} of {held} bytes)");
    // Other, smaller models pass through the same slots.
    for round in 0..3 {
        for k in 0..4 {
            let m = lattice(20 + 6 * round + k as i32, 0.1 * k as f32);
            assert!(core.put_fine_model(&rig.gpu, k, m).unwrap(), "round {round}: model put in slot {k}");
            peak = peak.max(bytes(&core));
        }
    }
    for k in 0..4 {
        assert!(core.put_fine_model(&rig.gpu, k, empty(k)).unwrap(), "slot {k} emptied");
    }
    let end = bytes(&core);
    assert!(end <= start.max(peak / 3), "every slot empty: the arena is back to {end} bytes of a {peak}-byte peak (started at {start})");
    rig.no_errors();
}
