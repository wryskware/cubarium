//! DIRS-TESTS (independent pass over FINE-DIRS): **a swaying grown plant in the plant layer
//! draws the same with the cull by direction.** The grown plants go into the plant pass's
//! sample layer (`FinePass::draw_plants`), where each sample names its entry and its face; the
//! plant's crown is carried along the world's x by its tip, which only the device knows.
//!
//! Oracle: the same frame with the cull off (`dirs_cull`): the picture, the surface and the
//! plant layer's samples (entry and face of each) the same to the byte. The eye is put where
//! the sway decides the crown's side (the worked numbers are in `fine::dirs_indep`'s plant
//! test, which places the same plant): past the unswayed box's side, short of the swayed
//! crown's.
//!
//! A child of `plant_visibility` (its audit fixture), GPU only; skips without an adapter.
#![forbid(unsafe_code)]

use super::*;
use crate::fine::{Colour, Fill, Grid, Model, ModelSpec};
use crate::wgpu_backend::render_core::fine::PlantMorph;
use crate::wgpu_backend::render_core::{FineInstance, FinePlace, FineScene};

/// A tree at quarter voxels, centred on its root's middle: a trunk 0.5 x 2 x 0.5 world voxels
/// and over it a crown 1.5 x 1 x 1.5 (its box from -0.75 to 0.75 along x and z), so a quarter
/// turn leaves its box where it was.
fn tree() -> Model {
    let mut cells = Vec::new();
    for y in 0..8 {
        for x in 2..4 {
            for z in 2..4 {
                cells.push(([x, y, z], 0u16, 0u8));
            }
        }
    }
    for y in 8..12 {
        for x in 0..6 {
            for z in 0..6 {
                cells.push(([x, y, z], 1u16, 0u8));
            }
        }
    }
    let mut m = Model::build(
        &ModelSpec { name: "dirs-indep tree".into(), finest: 0.25, anchor: [-0.75, 0.0, -0.75], levels: 1, fill: Fill::Ball, rigged: false },
        Grid::from_cells(cells),
        vec![Colour { base: [0.45, 0.3, 0.15], emit: None }, Colour { base: [0.2, 0.75, 0.3], emit: None }],
    )
    .unwrap();
    // A grown plant's face word carries the states its voxel stands in (bits 28-31): every
    // voxel stands in state 0, the one `PlantMorph::standing` shows (a face in none is not drawn).
    for l in &mut m.levels {
        for f in &mut l.faces {
            f[1] |= 1 << 28;
        }
    }
    m
}

fn grown(slot: u32, root: [f32; 3], quarter: u8) -> FineInstance {
    FineInstance {
        key: 0xD150 + u64::from(slot),
        model: 0,
        place: FinePlace::Grown { root, quarter, plant: Some(slot), exponent: 1.0, top: 3.0, morph: PlantMorph { handover: 1.0, ..PlantMorph::standing(0, [0; 4]) } },
    }
}

/// **A swaying grown plant in the plant layer draws the same with the cull, at every quarter
/// turn.** Plant 0 sways 3 voxels toward +x, plant 1 3 voxels toward -x; each stands one voxel
/// to the side of the eye's line, the eye level with its crown and 4 voxels off, so the crown's
/// side toward the eye is the one its sway turns to it (the unswayed box's side faces away).
/// Each plant alone, at each of the four quarter turns, drawn fine into the plant layer (it
/// picks its slot there): the picture, the surface and the plant layer's samples are the same
/// with the cull on and off.
/// Rejects a cull that frees only the model's own x axis for a sway (the plants turned a
/// quarter lose the crown's side), one that ignores the sway, and plant draws cut from
/// another draw's entries.
#[test]
fn dirs_indep_a_swaying_grown_plant_in_the_plant_layer_draws_the_same_with_the_cull() {
    let Some(mut audit) = Audit::new() else { return };
    // Root cells: plant 0 one voxel to the eye's -x, plant 1 one to its +x.
    let roots = [[19.0f32, 4.0, 10.0], [21.0, 4.0, 10.0]];
    audit.publish(&[stand(wood([19, 4, 10]), 3.0), stand(wood([21, 4, 10]), -3.0)]);
    let view = perspective([20.5, 6.5, 10.5], 0.0, 0.0, 4.5);
    assert!((view.eye[0] - 20.5).abs() < 1e-3 && (view.eye[1] - 6.5).abs() < 1e-3 && view.eye[2] < 9.0, "fixture: the eye at x 20.5, crown height, before the plants ({:?})", view.eye);
    let mut faces = (0u64, 0u64);
    for (slot, root) in roots.into_iter().enumerate() {
        for quarter in 0..4u8 {
            let what = format!("plant {slot}, quarter {quarter}");
            let mut shots = Vec::new();
            for cull in [true, false] {
                audit
                    .core
                    .set_fine(&audit.rig.gpu, &audit.rig.r, Some(FineScene { models: vec![tree()], instances: vec![grown(slot as u32, root, quarter)], level: Some(0), ..Default::default() }))
                    .unwrap();
                audit.core.fine.as_mut().unwrap().dirs_cull = cull;
                let f = audit.frame(&view);
                let st = audit.core.fine_stats().expect("a fine pass");
                assert_eq!(st.plants_drawn, 1, "{what}: the fixture's plant is drawn fine ({st:?})");
                assert!(st.plant_faces > 0, "{what}: drawn into the plant layer ({st:?})");
                if cull {
                    faces = (faces.0 + st.faces, faces.1 + st.faces_whole);
                }
                shots.push(f);
            }
            let (a, b) = (&shots[0], &shots[1]);
            assert!(b.picked(slot as u32), "{what}: the fixture's fine plant shows in the plant layer (it picks its slot)");
            let px =a.image.rgba.chunks_exact(4).zip(b.image.rgba.chunks_exact(4)).filter(|(p, q)| p != q).count();
            assert_eq!(px, 0, "{what}: {px} pixels differ with the cull on");
            let surface = a.image.surface.iter().zip(&b.image.surface).filter(|(p, q)| p != q).count();
            assert_eq!(surface, 0, "{what}: {surface} surface texels differ with the cull on");
            let samples = a.samples.chunks_exact(8).zip(b.samples.chunks_exact(8)).filter(|(p, q)| p != q).count();
            assert_eq!(samples, 0, "{what}: {samples} plant layer samples differ with the cull on");
        }
    }
    assert!(faces.0 < faces.1, "the cull is at work on the plants ({} of {} faces)", faces.0, faces.1);
    audit.finish();
}

/// The eye is 1.875 voxels left of the trunk. Even a full dry gust cannot
/// bring the crown's left edge to it (0.75 + 0.5). In a downpour the tip
/// moves three voxels left, taking even the right edge past the eye.
#[test]
fn sway_bound_a_downpour_restores_the_hidden_side_on_a_still_camera() {
    let Some(mut audit) = Audit::new() else { return };
    let (mut feed, initial) = super::super::life_feed::rf_life_test_draw(&audit.rig, (22, 4, 10), 0);
    let mut stand = feed.record(0);
    stand.wind = [22.5, -0.5, 0.0];
    feed.upsert(&[stand]);
    let mut publish = |audit: &mut Audit, rain, tip| {
        let gpu = &audit.rig.gpu;
        let wind = LifeWind {
            breeze: Breeze {
                period_s: 8., rise_s: 1., hold_s: 4., sweeps: 0, flutter_s: 0., peak_s: 0.,
                storm_gain: 5., ..Default::default()
            },
            seconds: 2., rain: [0., 0., rain],
        };
        let mut enc = gpu.encoder("wind on a standing tree");
        feed.record_expand(gpu, &mut enc, None).unwrap();
        let draw = feed.record_draw(gpu, &mut enc, CLOCK, &wind, &[1.; 20]).unwrap();
        gpu.queue.submit([enc.finish()]);
        assert_eq!(draw.slots, initial.slots, "the same tip plane must be in use");
        assert_eq!(f32::from_bits(read_words(gpu, &draw.slots, 4).unwrap()[0]), tip);
        audit.core.set_life_draw(Some(draw));
    };
    let view = perspective([20.625, 6.5, 10.5], 0., 0., 4.5);
    let scene = FineScene {
        models: vec![tree()], instances: vec![grown(0, [22., 4., 10.], 1)],
        level: Some(0), ..Default::default()
    };
    audit.core.set_fine(&audit.rig.gpu, &audit.rig.r, Some(scene)).unwrap();
    let shot = |audit: &mut Audit, cull| {
        audit.core.fine.as_mut().unwrap().dirs_cull = cull;
        let f = audit.frame(&view);
        let stats = audit.core.fine_stats().unwrap();
        assert_eq!(stats.plants_drawn, 1);
        assert!(f.picked(0));
        let picks: Vec<_> = f.image.surface.into_iter().map(plant_pick_slot).collect();
        (stats.plant_faces, picks)
    };
    publish(&mut audit, 0., -0.5);
    let (whole, reference) = shot(&mut audit, false);
    let (dry, picks) = shot(&mut audit, true);
    assert!(picks == reference, "dry picks differ from the full draw");
    shot(&mut audit, true);
    assert!(audit.core.fine_cpu().unwrap().reused, "fixture must reach the cached draw");

    publish(&mut audit, 1., -3.);
    let (wet, storm) = shot(&mut audit, true);
    let (_, reference) = shot(&mut audit, false);
    assert!(storm == reference, "storm picks differ from the full draw");
    assert!(storm != picks, "the crown must move");
    assert!(0 < dry && dry < wet && wet < whole, "dry {dry}, storm {wet}, full {whole}");
    audit.finish();
}

/// Look straight along +z at one row above the coarse root. A leaf in layer 4
/// sits behind the third cell, so its inner face must show through the gap.
#[test]
fn settled_plant_thinning_keeps_the_same_leaves_after_growth() {
    use crate::fine::{pack_voxel, word_voxel};

    let Some(mut audit) = Audit::new() else { return };
    audit.publish(&[stand(wood([20, 4, 10]), 0.0)]);
    let view = parallel([20.0, 6.5, 10.5], false, 0.25);
    let row = (0..20).map(|x| ([x, 0, 0], 0, 0));
    let mut model = Model::build(
        &ModelSpec { name: "thin crown".into(), finest: 1.0, anchor: [-10.5, 2.0, -0.5], levels: 1, fill: Fill::Ball, rigged: false },
        Grid::from_cells(row.chain([([2, 0, 1], 0, 0)])),
        vec![Colour { base: [0.2, 0.7, 0.3], emit: None }; 2],
    )
    .unwrap();
    let level = &mut model.levels[0];
    for f in &mut level.faces {
        let [x, _, z] = word_voxel(f[0]);
        let (mask, layer): (u32, u32) = match (x, z) {
            (0, _) => (3, 0), // wood
            (1, _) => (1, 4), // old state only
            (2, 1) | (3, _) => (3, 4),
            (2, 0) => (3, 1),
            _ => (2, 1), // new state only
        };
        f[1] |= (mask << 28) | (layer << 12);
    }
    // Restore the rear leaf's -z face, naming its neighbour in layer 1.
    level.faces.push([pack_voxel([2, 0, 1], 4), (3 << 28) | (1 << 26) | (1 << 15) | (4 << 12)]);
    level.sort_by_direction();
    let scene = FineScene { models: vec![model], level: Some(0), ..Default::default() };
    audit.core.set_fine(&audit.rig.gpu, &audit.rig.r, Some(scene)).unwrap();
    let mut picks = |first, fourth, chain| -> [bool; 20] {
        let mut plant = grown(0, [20.0, 4.0, 10.0], 0);
        let FinePlace::Grown { morph, .. } = &mut plant.place else { unreachable!() };
        *morph = PlantMorph { stride: 2, thins: true, id: 0xCAFE_0000_0001, ..PlantMorph::standing(0, [first, 0, 0, fourth]) };
        morph.states[0].model_state = 1;
        if chain {
            // A completed change to the very same state, still carrying its history.
            morph.count = 2;
            morph.states[1] = morph.states[0];
            morph.states[0] = Default::default();
        }
        audit.core.set_fine_instances(vec![plant], Default::default(), Some(0));
        let frame = audit.frame(&view);
        std::array::from_fn(|x| {
            let [u, v, _] = view.project([10.5 + x as f32, 6.5, 10.5], PIC).unwrap();
            frame.pick_at(u as u32, v as u32) == Some(0)
        })
    };
    const FULL: u32 = 1 << 24;
    let rear = picks(0, FULL, false);
    assert_eq!(&rear[..4], &[true, false, true, true]);
    assert!(rear[4..].iter().all(|&p| !p));
    let completed = picks(FULL / 2, 0, true);
    let front = picks(FULL, 0, false);
    assert_eq!(&front[..4], &[true, false, true, false]);
    assert!(front[4..].iter().all(|&p| p));
    let half = picks(FULL / 2, 0, false);
    assert!(half[4..].contains(&true) && half[4..].contains(&false));
    assert_eq!(half, completed, "settling moved the gaps");
    audit.finish();
}

/// The frame lists red then blue. The visible fine models list both trees first,
/// then blue and red. Only the fine trees reach this row, and both coarse animals
/// are green, so a fallback can't supply the expected picture.
#[test]
fn animal_keeps_its_frame_pick_after_grown_trees() {
    use crate::figures::{CLASS_NONE, FigureFrame, FigureInstance, FigureTile, FigureVoxel, PaletteEntry};

    let Some(mut audit) = Audit::new() else { return };
    audit.publish(&[stand(wood([17, 4, 10]), 0.0), stand(wood([23, 4, 10]), 0.0)]);
    let rig = &mut audit.rig;
    assert!(rig.r.put_figure_models(0, &[FigureVoxel::new([0; 3], 0, CLASS_NONE, false, 63, 0)]));
    let body = |id, x| FigureInstance {
        id, b: None, weight_b: 0.0, alpha: 1.0, highlight: 0.0,
        a: FigureTile {
            first: 0, count: 1, pos: [x, 6.0, 10.0],
            axes: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
            centre: [0., 0.5, 0.], radius: 1., pose: [0.; 4], palette: 0, bones: None,
        },
    };
    rig.r.set_figures(FigureFrame {
        figures: vec![body(37, 19.0), body(91, 21.0)],
        palette: vec![PaletteEntry { base: [0.0, 1.0, 0.0], emit: None }],
        ..Default::default()
    });
    let cube = super::super::cover_put_indep::block(&[[1., 0., 0.], [0., 0., 1.]], 1);
    let animal = |id, tint| FineInstance { key: id, model: 1, place: FinePlace::Figure { id, pose: None, tint } };
    let scene = FineScene {
        models: vec![tree(), cube],
        instances: vec![
            grown(0, [17., 4., 10.], 0), grown(1, [23., 4., 10.], 0),
            animal(91, 1), animal(37, 0),
        ],
        level: Some(0),
        ..Default::default()
    };
    let core = &mut audit.core;
    core.set_fine(&rig.gpu, &rig.r, Some(scene)).unwrap();

    // Eight pixels per voxel, looking along +z at the crowns and unit cube centres.
    let view = parallel([20.5, 6.5, 10.5], false, 0.125);
    let look = CoreLook { life: true, water: false, haze: false, ..plain() };
    let shot = rig.shot(core, &view, look);
    let (cx, y) = (PIC.0 / 2, PIC.1 / 2);
    let pixel = |x| (y * PIC.0 + x) as usize;
    for (x, slot) in [(cx - 24, 0), (cx + 24, 1)] {
        assert_eq!(plant_pick_slot(shot.surface[pixel(x)]), Some(slot), "fine crown at {x}");
    }
    for (x, index, channel) in [(cx - 8, 0, 0usize), (cx + 8, 1, 2)] {
        let hit = core.read_pick_at(&rig.gpu, &rig.r, x, y).unwrap().unwrap();
        assert_eq!((kind(hit), hit[0]), (3, index), "animal at {x}");
        let p = 4 * pixel(x);
        let rgb = &shot.rgba[p..p + 3];
        assert!(rgb[channel] > rgb[1] && rgb[channel] > rgb[2 - channel], "animal {index} at {x}: {rgb:?}");
    }
    audit.finish();
}

/// Draw order, plant-feed slots and fine instance keys can all change independently.
/// Only the fine trees reach crown height. Check the picks there directly, then compare
/// the whole handover with a new pass, which has never seen the old owners or palette.
#[test]
fn grown_plants_keep_the_right_picks_when_three_draws_change_owners() {
    let Some(mut audit) = Audit::new() else { return };
    let publish = |audit: &mut Audit, xs: [u32; 3]| {
        audit.publish(&xs.map(|x| stand(wood([x, 4, 10]), 0.0)));
    };
    let view = |yaw| perspective([20.5, 6.5, 10.5], yaw, 10.0, 9.0);
    let frame = |audit: &mut Audit, view: &CoreView| {
        let f = audit.frame(view);
        let st = audit.core.fine_stats().unwrap();
        assert_eq!((st.plants_drawn, st.plant_entries), (3, 3));
        f
    };
    let crowns = |f: &Frame, view: &CoreView, xs: [u32; 3]| {
        for (slot, x) in xs.into_iter().enumerate() {
            let [u, v, _] = view.project([x as f32 + 0.5, 6.5, 10.5], PIC).unwrap();
            assert_eq!(f.pick_at(u as u32, v as u32), Some(slot as u32), "crown at x={x}");
        }
    };
    let outer = |key, slot, x| FineInstance { key, model: 1, ..grown(slot, [x, 4.0, 10.0], 0) };
    let mut scene = FineScene {
        models: vec![tree(), tree()],
        instances: vec![outer(101, 0, 17.0), grown(1, [20.0, 4.0, 10.0], 0), outer(102, 2, 23.0)],
        level: Some(0),
        ..Default::default()
    };
    let before = [17, 20, 23];
    publish(&mut audit, before);
    audit.core.set_fine(&audit.rig.gpu, &audit.rig.r, Some(scene.clone())).unwrap();
    let first = view(-18.0);
    crowns(&frame(&mut audit, &first), &first, before);

    // The outside trees trade places in the list while keeping their roots and slots.
    scene.instances.swap(0, 2);
    audit.core.set_fine_instances(scene.instances.clone(), scene.look, scene.level);
    let turned = view(15.0);
    crowns(&frame(&mut audit, &turned), &turned, before);

    // The right tree takes slot 0. A new left tree takes slot 2 at a different root.
    // The middle tree keeps its key and slot but its replacement model needs more colours.
    let after = [23, 20, 16];
    publish(&mut audit, after);
    scene.instances[0] = outer(102, 0, 23.0);
    scene.instances[2] = outer(103, 2, 16.0);
    let middle = &mut scene.models[0];
    middle.palette[1].base = [0.9, 0.1, 0.2];
    middle.palette.push(Colour { base: [0.4; 3], emit: None });
    assert!(audit.core.put_fine_model(&audit.rig.gpu, 0, middle.clone()).unwrap());
    audit.core.set_fine_instances(scene.instances.clone(), scene.look, scene.level);
    let full = frame(&mut audit, &turned);
    crowns(&full, &turned, after);

    let full_scene = scene.clone();
    let FinePlace::Grown { morph, .. } = &mut scene.instances[0].place else { unreachable!() };
    morph.handover = 0.4;
    audit.core.set_fine_instances(scene.instances.clone(), scene.look, scene.level);
    let fading = frame(&mut audit, &turned);
    assert!(fading.image.rgba != full.image.rgba, "the handover shows in the picture");

    for (what, held, input) in [("new owners", full, full_scene), ("handover", fading, scene)] {
        audit.core.set_fine(&audit.rig.gpu, &audit.rig.r, Some(input)).unwrap();
        let fresh = frame(&mut audit, &turned);
        let same_picks = held.image.surface.iter().zip(&fresh.image.surface).all(|(&a, &b)| plant_pick_slot(a) == plant_pick_slot(b));
        assert!(same_picks, "{what}: the same plants must be picked as in a fresh pass");
        assert!(held.image.rgba == fresh.image.rgba, "{what}: colours differ from a fresh pass");
    }
    audit.finish();
}

/// Three figures change level together. Each camera layer has a skinned
/// direct draw between two batchable draws, after the tree's plant records.
/// The two patches straddle the seam, so their sides face opposite ways.
#[test]
fn fine_camera_batches_keep_both_fading_layers_beside_plants_and_cover() {
    use crate::fine::LodLook;
    use crate::fine_skin::{MeshVoxel, model_from_voxels_in};

    let Some(mut audit) = Audit::new() else { return };
    audit.publish(&[stand(wood([35, 4, 10]), 0.0)]);
    let points = [[0, 0, 0], [2, 0, 0], [2, 0, 2], [2, 2, 2]];
    let voxels = points.map(|p| MeshVoxel { p, srgb: [230, 150, 40], inf: [(0, 1.0), (0, 0.0), (0, 0.0), (0, 0.0)] });
    let skin = model_from_voxels_in("middle", &voxels, 0.5, 2, None).unwrap();
    assert!(skin.levels.iter().all(|l| !l.skin.is_empty()));
    let shape = |base, finest, grid| Model::build(
        &ModelSpec { name: "steps".into(), finest, anchor: [0.0; 3], levels: 2, fill: Fill::Ball, rigged: false },
        grid, vec![Colour { base, emit: None }],
    ).unwrap();
    let steps = Grid::from_cells(points.map(|p| (p, 0, 0)));
    let moss = Grid::from_cells((0..36).map(|i| ([i % 6, 0, i / 6], 0, 0)));
    let models = vec![tree(), shape([0.8, 0.1, 0.2], 0.5, steps.clone()), skin,
        shape([0.1, 0.3, 0.9], 0.5, steps), shape([0.3, 0.8, 0.1], 0.25, moss)];
    let free = |model, x| FineInstance { key: model as u64, model,
        place: FinePlace::Free { pos: [x, 4.0, 10.0], heading: std::f32::consts::FRAC_PI_2 } };
    let patch = |key, x| FineInstance { key, model: 4, place: FinePlace::Meadow { pos: [x, 4.0, 7.0], layered: true, still: true } };
    let list = vec![grown(0, [35.0, 4.0, 10.0], 0), free(1, 37.0), free(2, 0.0), free(3, 3.0), patch(4, 37.0), patch(5, 3.0)];
    let view = perspective([0.0, 5.0, 10.5], 0.0, 36.0, 9.0);
    let lod = LodLook { target_px: 0.01, hysteresis: 0.0, fade_s: 1.0 };
    let scene = FineScene { models, instances: list.clone(), look: lod, ..Default::default() };
    audit.core.set_fine(&audit.rig.gpu, &audit.rig.r, Some(scene)).unwrap();
    audit.core.set_fine_shadows(false);
    let pass = audit.core.fine.as_mut().unwrap();
    assert!(pass.indirect, "the adapter supports indirect first instances");
    pass.dirs_cull = true;
    pass.cover_walk = true;
    let fine = audit.frame(&view);
    audit.core.set_fine_instances(list, LodLook { target_px: 1000.0, ..lod }, None);
    audit.frame(&view);
    audit.core.set_fine_clock(0.375);
    let mixed = audit.frame(&view);
    let stats = audit.core.fine_stats().unwrap();
    assert_eq!((stats.plants_drawn, stats.fading), (1, 3), "{stats:?}");
    assert!(mixed.picked(0) && stats.records > 0 && stats.faces < stats.faces_whole, "{stats:?}");
    assert_eq!(audit.core.fine_cpu().unwrap().cover_walked, 2);

    // Same instant, each face submitted directly, patches expanded from the list.
    let pass = audit.core.fine.as_mut().unwrap();
    pass.indirect = false;
    pass.dirs_cull = false;
    pass.cover_walk = false;
    let direct = audit.frame(&view);
    let reference = audit.core.fine_stats().unwrap();
    assert_eq!(reference.records, 0);
    assert_eq!(reference.faces, stats.faces_whole);
    audit.compare("tree, fading figures and moss", &direct, &mixed);
    audit.core.set_fine_clock(2.0);
    let coarse = audit.frame(&view);
    assert!(fine.image.rgba != direct.image.rgba && coarse.image.rgba != direct.image.rgba, "both levels must contribute");
    audit.finish();
}

/// Looking along +z, a wall ends at x=25. The last crown reaches only x=24.25
/// at rest. Its top row sways another 1.5 * 2.375 / 3, enough to peek out.
/// The other tree in its draw is hidden, as is the first model's entire draw.
#[test]
fn fine_plant_terrain_cull_preserves_the_windblown_crown_and_reveals_cached_trees() {
    let Some(mut audit) = Audit::new() else { return };
    if !audit.rig.gpu.device.features().contains(wgpu::Features::INDIRECT_FIRST_INSTANCE) {
        eprintln!("skipped: no indirect first instance");
        audit.finish();
        return;
    }

    // The low patch below the picture gives the feed at least one cell per
    // 8x8 terrain depth tile (12 x 8 tiles). Only the fine trees reach y=10.
    let xs = [15, 20, 23];
    let mut stands = Vec::from(xs.map(|x| stand(wood([x, 8, 18]), 0.0)));
    stands[2].tip = 1.5;
    stands.push(Plant {
        cells: (0..10).flat_map(|x| (0..10).map(move |z| wood([x, 0, z]))).collect(),
        tip: 0.0,
    });
    let draw = audit.publish(&stands);
    assert!(draw.out.cells.size() / 16 >= u64::from(PIC.0.div_ceil(8) * PIC.1.div_ceil(8)));
    let scene = FineScene {
        models: vec![tree(), tree()],
        instances: xs.into_iter().enumerate().map(|(slot, x)| FineInstance {
            model: usize::from(slot != 0),
            ..grown(slot as u32, [x as f32, 8.0, 18.0], 0)
        }).collect(),
        level: Some(0),
        ..Default::default()
    };
    audit.core.set_fine(&audit.rig.gpu, &audit.rig.r, Some(scene)).unwrap();
    audit.core.set_fine_shadows(false);
    let view = parallel([20.0, 10.0, 18.5], false, 0.25);
    assert!(audit.core.culls_life(&view));
    let frame = |audit: &mut Audit| audit.frame_with_indices(&view, true);
    let indices = |audit: &Audit| {
        let (args, bytes) = audit.core.culled_plant_args().expect("fine plant depth cull must run");
        let words = read_words(&audit.rig.gpu, args, bytes).unwrap();
        words.chunks_exact(5).map(|a| u64::from(a[0]) * u64::from(a[1])).sum::<u64>()
    };

    audit.core.set_cull_fine_plants(false);
    audit.rig.load(&Scene::empty());
    let open = frame(&mut audit);
    for (slot, x) in xs.into_iter().enumerate() {
        let [u, v, _] = view.project([x as f32 + 0.5, 8.375, 18.5], PIC).unwrap();
        assert_eq!(open.pick_at(u as u32, v as u32), Some(slot as u32), "trunk at x={x}");
    }
    let mut wall = Scene::empty();
    for x in 0..25 {
        for y in 0..H {
            wall.solid(x, y, 3, 2);
        }
    }
    // Rig::load uploads voxels to the renderer. The existing core still
    // needs the terrain update, just as it does for a live terrain edit.
    audit.rig.load(&wall);
    audit.core.rebuild_bricks(&audit.rig.gpu).unwrap();
    let reference = frame(&mut audit);
    assert!(!reference.picked(0) && !reference.picked(1));
    assert!(reference.picked(2), "the wind must expose the last crown");
    assert!(audit.core.culled_plant_args().is_none());

    audit.core.set_cull_fine_plants(true);
    let hidden = frame(&mut audit);
    let behind_wall = indices(&audit);
    assert!(hidden.image.rgba == reference.image.rgba, "colour changed at the wall");
    assert!(hidden.image.surface == reference.image.surface, "surface or pick changed at the wall");
    // Hidden fragments can disappear from the intermediate plant layer.
    // Every sample beyond the wall must retain its original owner and face.
    let edge = view.project([25.0, 10.0, 3.0], PIC).unwrap()[0].round() as usize;
    let row = PIC.0 as usize * 2 * 8;
    for (a, b) in reference.samples.chunks_exact(row).zip(hidden.samples.chunks_exact(row)) {
        assert!(a[edge * 2 * 8..] == b[edge * 2 * 8..], "visible crown samples changed");
    }
    assert!(hidden.samples != reference.samples, "the hidden draw was still rasterized");

    // Only terrain changes. The already filtered arguments must not become
    // the next frame's input, even though the CPU reuses the prepared draws.
    audit.rig.load(&Scene::empty());
    audit.core.rebuild_bricks(&audit.rig.gpu).unwrap();
    let revealed = frame(&mut audit);
    assert!(audit.core.fine_cpu().unwrap().reused, "fixture lost cached fine draws");
    let unobstructed = indices(&audit);
    assert!(behind_wall > 0 && behind_wall < unobstructed, "indices with wall {behind_wall}, without {unobstructed}");
    audit.compare("trees revealed", &open, &revealed);
    audit.finish();
}

/// A bank ending at x=22 hides both yellow patches, only the first red
/// patch, and (in calm air) the grass. Red and blue overlap at equal depth
/// so reordering the surviving draws can change the picture. A tree before
/// the cover records makes layer A start at a nonzero command offset.
#[test]
fn fine_cover_terrain_cull_keeps_wind_and_draw_order_and_reveals_resident_patches() {
    use crate::wgpu_backend::render_core::{Primary, meadow::GroundPaint};

    let Some(mut audit) = Audit::new() else { return };
    if !audit.rig.gpu.device.features().contains(wgpu::Features::INDIRECT_FIRST_INSTANCE) {
        eprintln!("skipped: no indirect first instance");
        audit.finish();
        return;
    }
    // The coarse cells below the picture supply one cell per 8x8 depth tile.
    audit.publish(&[
        stand(wood([25, 8, 18]), 0.0),
        Plant {
            cells: (0..PIC.0.div_ceil(8)).flat_map(|x| (0..PIC.1.div_ceil(8)).map(move |z| wood([x, 0, z]))).collect(),
            tip: 0.0,
        },
    ]);
    let mut bank = Scene::empty();
    for x in 0..22 {
        for y in 0..H {
            bank.solid(x, y, 3, 2);
        }
    }
    // A painted support enables the gust field. The blade's right edge is
    // flush with the bank at rest. Its four tiers lean towards +x.
    bank.solid(21, 8, 23, 3);
    audit.rig.load(&bank);
    let gpu = &audit.rig.gpu;
    audit.core.rebuild_bricks(gpu).unwrap();
    audit.core.sync_meshes(gpu, &audit.rig.r, &bank.cells).unwrap();
    let paint = GroundPaint { site: [21, 8, 23], rgba: 0xff338833 };
    audit.core.set_meadow(gpu, &[paint], None, true).unwrap();
    let tuft = |base| Model::build(
        &ModelSpec { name: "tuft".into(), finest: 0.25, anchor: [0.0; 3], levels: 1, fill: Fill::Ball, rigged: false },
        Grid::from_cells((0..4).flat_map(|y| (0..2).map(move |x| ([x, y, 0], 0, y as u8)))),
        vec![Colour { base, emit: None }],
    ).unwrap();
    let patch = |key, model, x, still| FineInstance {
        key, model, place: FinePlace::Meadow { pos: [x, 9.0, 23.0], layered: true, still },
    };
    let scene = FineScene {
        models: vec![tree(), tuft([0.8, 0.8, 0.1]), tuft([0.9, 0.1, 0.1]), tuft([0.1, 0.1, 0.9]), tuft([0.1, 0.9, 0.1])],
        instances: vec![
            grown(0, [25.0, 8.0, 18.0], 0),
            patch(1, 1, 15.0, true), patch(2, 1, 16.0, true),
            patch(3, 2, 17.0, true), patch(4, 2, 23.5, true),
            patch(5, 3, 23.5, true), patch(6, 4, 21.5, false),
        ],
        level: Some(0),
        ..Default::default()
    };
    audit.core.set_fine(gpu, &audit.rig.r, Some(scene)).unwrap();
    audit.core.set_fine_shadows(false);

    let frame = |audit: &mut Audit, view: &CoreView, cull, wind| {
        audit.core.reset_history();
        audit.core.set_cull_fine_plants(cull);
        let mut look = CoreLook {
            primary: Primary::Mesh { samples: 4 }, indexed_plant_quads: true,
            life: true, water: false, haze: false, ..plain()
        };
        look.meadow.strength = [wind; 3];
        audit.rig.shot(&mut audit.core, view, look)
    };
    let commands = |audit: &Audit| {
        let (args, offset, bytes) = audit.core.culled_cover_args().expect("expected a cover depth cull");
        let words = read_words(&audit.rig.gpu, args, offset + bytes).unwrap();
        assert_eq!(bytes % 20, 0);
        words[offset as usize / 4..].chunks_exact(5).map(|a| <[u32; 5]>::try_from(a).unwrap()).collect::<Vec<_>>()
    };
    // HIDDEN-CULL: the camera instances each record draws, read through the cull's list.
    let drawn = |audit: &Audit, records: &[[u32; 5]]| -> Vec<Vec<u32>> {
        let n = records.iter().map(|a| a[4] + a[1]).max().unwrap_or(0).max(1);
        let list = read_words(&audit.rig.gpu, audit.core.culled_remap().expect("the entry cull's list"), 4 * u64::from(n)).unwrap();
        records.iter().map(|a| list[a[4] as usize..(a[4] + a[1]) as usize].to_vec()).collect()
    };
    let same = |label, want: &Shot, got: &Shot| {
        assert!(want.rgba == got.rgba, "{label}: colour changed");
        assert!(want.surface == got.surface, "{label}: surface or pick changed");
    };

    // The two views differ only in depth. Advancing from z=-2 to z=6
    // takes the camera past the bank, without moving the patches on screen.
    let far = parallel([20.0, 10.0, 18.0], false, 0.125);
    let near = parallel([20.0, 10.0, 26.0], false, 0.125);
    let open = frame(&mut audit, &near, false, 4.0);
    let calm = frame(&mut audit, &far, false, 0.0);
    assert_eq!(audit.core.fine_cpu().unwrap().cover_walked, 6);
    let gust = frame(&mut audit, &far, true, 4.0);
    assert!(audit.core.fine_cpu().unwrap().reused, "wind alone must reuse the prepared frame");
    let filtered = commands(&audit);
    let filtered_rows = if crate::wgpu_backend::life_feed::entry_cull_on() { drawn(&audit, &filtered) } else { Vec::new() };
    let reference = frame(&mut audit, &far, false, 4.0);
    assert!(audit.core.culled_cover_args().is_none() && audit.core.culled_plant_args().is_none());
    same("behind the bank", &reference, &gust);

    let covered = |shot: &Shot, x| {
        let [u, v, _] = far.project([x, 10.0, 23.0], PIC).unwrap();
        (v as u32..v as u32 + 8).any(|y| kind(shot.surface[(y * PIC.0 + u as u32) as usize]) == 3)
    };
    let edge = 22.0 + 0.5 * 0.125; // centre of the first pixel past the bank
    assert!(!covered(&calm, edge) && covered(&reference, edge), "only the gust exposes the grass");
    assert!(covered(&reference, 23.75), "the overlapping patches must show");
    for x in [15.25, 16.25, 17.25] {
        assert!(!covered(&reference, x) && covered(&open, x), "bank must hide the patch at {x}");
    }

    let revealed = frame(&mut audit, &near, true, 4.0);
    assert_eq!(audit.core.fine_cpu().unwrap().rows_made, 0, "camera move rebuilt resident rows");
    same("past the bank", &open, &revealed);
    let full = commands(&audit);
    if crate::wgpu_backend::life_feed::entry_cull_on() {
        // HIDDEN-CULL: each patch is tested by itself. Past the bank every patch is drawn, so
        // the list names them all in order; behind it the three the bank hides (x 15, 16, 17:
        // the whole first pair and the first of the second) are left out, and every record
        // keeps its faces and draws the rest of its run, in order, through the list.
        let full_rows = drawn(&audit, &full);
        let mut batches = full_rows.clone();
        batches.dedup();
        assert_eq!(batches, [vec![1, 2], vec![3, 4], vec![5], vec![6]]);
        assert_eq!(filtered.len(), full.len());
        for ((draw, rows), (whole, whole_rows)) in filtered.iter().zip(&filtered_rows).zip(full.iter().zip(&full_rows)) {
            assert_eq!([draw[0], draw[2], draw[3]], [whole[0], whole[2], whole[3]], "a record's faces changed");
            let kept: Vec<u32> = whole_rows.iter().copied().filter(|i| ![1, 2, 3].contains(i)).collect();
            assert_eq!(*rows, kept, "a record draws the shown patches of its run, in order");
        }
        audit.finish();
        return;
    }
    // The only fully hidden batch is the first pair. The second pair
    // must survive whole, at its original first instance and in order.
    // A batch can have separate draws for disjoint runs of faces.
    let mut batches = full.iter().map(|a| (a[4], a[1])).collect::<Vec<_>>();
    batches.dedup();
    assert_eq!(batches, [(1, 2), (3, 2), (5, 1), (6, 1)]);
    let hidden = full.partition_point(|a| a[4] == 1);
    for (draw, visible) in filtered[..hidden].iter().zip(&full[..hidden]) {
        let mut expected = *visible;
        assert!(expected[0] > 0);
        expected[1] = 0;
        assert_eq!(*draw, expected, "only the instance count should change");
    }
    assert_eq!(filtered[hidden..], full[hidden..], "visible commands changed");
    audit.finish();
}
