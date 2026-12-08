//! FINE-DIRS: the fine pass submits only the directions each entry's faces can show the
//! camera (and the sun map only those facing the sun), and draws the same picture as when it
//! submits every face.
//!
//! A child of `core_tests`, GPU only; skips without an adapter as every test here does.
#![forbid(unsafe_code)]

use super::*;
use crate::fine::{Colour, Fill, Grid, LodLook, Model, ModelSpec};
use crate::wgpu_backend::render_core::{FineInstance, FinePlace, FineScene, FineStats};

/// A stepped, holed shape of `n` columns at quarter-voxel fine voxels (faces of every
/// direction, some hidden behind others), two levels.
fn stairs(name: &str, n: i32, colour: [f32; 3]) -> Model {
    let cells = (0..4 * n).flat_map(move |x| {
        (0..4 * n).flat_map(move |z| (0..(x / 2 + z / 3 + 1)).filter(move |y| (x + y + z) % 7 != 3).map(move |y| ([x, y, z], ((x / 2) % 2) as u16, 0u8)))
    });
    Model::build(
        &ModelSpec { name: name.into(), finest: 0.25, anchor: [0.0; 3], levels: 2, fill: Fill::Ball, rigged: false },
        Grid::from_cells(cells),
        vec![Colour { base: colour, emit: None }, Colour { base: [colour[2], colour[0], colour[1]], emit: None }],
    )
    .unwrap()
}

fn models() -> Vec<Model> {
    vec![stairs("a", 2, [0.8, 0.5, 0.3]), stairs("b", 3, [0.3, 0.7, 0.4]), stairs("c", 1, [0.4, 0.4, 0.9])]
}

/// Cover bricks (layered and not), free models turned every which way about y, a building.
fn instances() -> Vec<FineInstance> {
    let mut out = Vec::new();
    for (i, x) in (2..W - 4).step_by(5).enumerate() {
        for (j, z) in (2..D - 4).step_by(6).enumerate() {
            let model = (i + j) % 3;
            let key = 1000 + (i * 10 + j) as u64;
            let pos = [x as f32, 2.0, z as f32];
            out.push(FineInstance { key, model, place: FinePlace::Meadow { pos, layered: (i + j) % 2 == 0, still: false } });
        }
    }
    for (k, heading) in [0.3f32, 2.0, 4.1, 5.5].into_iter().enumerate() {
        out.push(FineInstance { key: 10 + k as u64, model: k % 3, place: FinePlace::Free { pos: [8.0 + 7.0 * k as f32, 5.0, 12.0], heading } });
    }
    out.push(FineInstance { key: 20, model: 1, place: FinePlace::Building { pos: [20.0, 2.0, 18.0], heading: std::f32::consts::FRAC_PI_2 } });
    out
}

/// The game's camera at 45 and 30 degrees, a parallel one from above, and one close down
/// among the bricks (eyes inside their spans).
fn views() -> Vec<(&'static str, CoreView)> {
    let focus = [20.0, 3.0, 12.0];
    vec![
        ("orbit 45", CoreCamera::framing(focus, 45.0, 45.0, 35.0, 30.0, PIC).view(PIC)),
        ("orbit 30", CoreCamera::framing(focus, 200.0, 30.0, 35.0, 24.0, PIC).view(PIC)),
        ("parallel", CoreCamera::orthographic(focus, 30.0, PITCH_MAX, 30.0).view(PIC)),
        ("close", CoreCamera::framing([12.0, 3.0, 8.0], 120.0, 20.0, 50.0, 6.0, PIC).view(PIC)),
    ]
}

fn shots(rig: &Rig, cull: bool, look: CoreLook) -> Vec<(FineStats, Vec<u8>)> {
    let mut core = rig.core();
    core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: models(), ..Default::default() })).unwrap();
    core.fine.as_mut().unwrap().dirs_cull = cull;
    core.set_fine_instances(instances(), LodLook { fade_s: 0.0, ..LodLook::default() }, None);
    views()
        .iter()
        .map(|(_, v)| {
            let pic = rig.shot(&mut core, v, look).rgba;
            (core.fine.as_ref().unwrap().stats, pic)
        })
        .collect()
}

/// **The cull by direction draws the same picture with fewer faces**: from every view, at four
/// samples (the game's), the pictures with and without it are the same to the
/// byte (the camera's layers and the sun map's shadow both), and it submits fewer faces than
/// the entries' levels hold, and the sun map fewer than its casts'.
#[test]
fn the_cull_by_direction_draws_the_same_picture_with_fewer_faces() {
    let Some(mut rig) = rig() else { return };
    rig.load(&Scene::empty().floor());
    for (look_name, look) in [("four samples", CoreLook::four_samples())] {
        let on = shots(&rig, true, look);
        let off = shots(&rig, false, look);
        for (((name, _), (a, pa)), (b, pb)) in views().iter().zip(&on).zip(&off) {
            let what = format!("{look_name}, {name}");
            assert!(a.entries > 0 && a.casters > 0, "{what}: the fixture draws entries and casts: {a:?}");
            assert_eq!(a.faces_whole, b.faces, "{what}: off submits every face of the entries' levels");
            assert!(a.faces < a.faces_whole, "{what}: on submits fewer ({} of {})", a.faces, a.faces_whole);
            assert!(a.cast_faces < a.cast_faces_whole && b.cast_faces == a.cast_faces_whole, "{what}: the sun map submits fewer: {a:?}");
            let differ = pa.chunks(4).zip(pb.chunks(4)).filter(|(x, y)| x != y).count();
            assert_eq!(differ, 0, "{what}: {differ} pixels differ");
        }
    }
    rig.no_errors();
}
