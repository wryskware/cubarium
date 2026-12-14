//! **FINE-BOOKS-TESTS: the independent pass on the books on the device.** Three passes are
//! shown the same scenes frame by frame: one building its frame whole and writing as it goes
//! (today's frame, the reference), one recording its writes and installing them whole, one split
//! into a static list (recorded and installed) and a dynamic list (written) merged for the draw.
//! The requirement (FINE-ASIDE plan, P1; the FINE-BOOKS brief): the recorded pass leaves the
//! same bytes in the arena, the copies and the bones and draws the same picture, and the split
//! pass draws the same picture, through what the implementers' own test does not reach: cover
//! bricks drawn from resident patches whose copies buffer is made afresh as they grow (the
//! split pass then rewrites its dynamic copies whole), figure-following animals beside posed
//! ones, a whole new model list, an arena that shrinks, the split switched off and on between
//! frames, and the LIVE style.

use super::*;
use super::cover_put_indep::block;
use crate::figures::{FigureFrame, FigureInstance, FigureTile, PaletteEntry};
use crate::fine::{Colour, Fill, FineStyle, Grid, LodLook, Model, ModelSpec};
use crate::frig::{IDENTITY, bending_cylinder};
use crate::wgpu_backend::render_core::{FineInstance, FineLive, FinePlace, FineScene};

fn look() -> LodLook {
    LodLook { fade_s: 0.0, ..LodLook::default() }
}

fn view_at(x: f32) -> CoreView {
    CoreCamera::framing([x, 5.0, 8.0], 20.0, 30.0, 35.0, 24.0, PIC).view(PIC)
}

fn free(key: u64, model: usize, x: f32, z: f32) -> FineInstance {
    FineInstance { key, model, place: FinePlace::Free { pos: [x, 5.0, z], heading: 0.0 } }
}

/// A settled cover brick (drawn from the copies buffer's resident patches once settled).
fn meadow(key: u64, x: f32, z: f32) -> FineInstance {
    FineInstance { key, model: 2, place: FinePlace::Meadow { pos: [x, 4.0, z], layered: true, still: true } }
}

fn follower(key: u64, id: u64) -> FineInstance {
    FineInstance { key, model: 1, place: FinePlace::Figure { id, pose: None, tint: 0 } }
}

fn posed(key: u64, x: f32, z: f32) -> FineInstance {
    FineInstance { key, model: 0, place: FinePlace::Posed { pos: [x, 5.0, z], heading: 0.5, first: 0, count: 2 } }
}

fn body(id: u64, pos: [f32; 3]) -> FigureInstance {
    let tile = FigureTile {
        first: 0, count: 1, pos, axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        centre: [0.0, 0.5, 0.0], radius: 1.0, pose: [0.0; 4], palette: 0, bones: None,
    };
    FigureInstance { id, a: tile, b: None, weight_b: 0.0, alpha: 1.0, highlight: 0.0 }
}

fn figures(bodies: Vec<FigureInstance>) -> FigureFrame {
    FigureFrame { figures: bodies, palette: vec![PaletteEntry { base: [0.8, 0.3, 0.1], emit: None }], ..FigureFrame::default() }
}

/// Cover tufts at the coarse band's half voxel, one level (a layered level of a whole voxel or
/// more draws only with `cover_far_px` on).
fn tuft(rgb: [f32; 3], n: i32) -> Model {
    let spec = ModelSpec { name: "tuft".into(), finest: 0.5, anchor: [0.0; 3], levels: 1, fill: Fill::Ball, rigged: false };
    let cells = (0..n).map(|i| ([2 * (i % 4), 0, 2 * (i / 4)], 0u16, 0));
    Model::build(&spec, Grid::from_cells(cells), vec![Colour { base: rgb, emit: None }]).unwrap()
}

fn models() -> Vec<Model> {
    vec![block(&[[1.0, 0.0, 0.0], [1.0, 1.0, 0.0]], 4), block(&[[0.0, 0.0, 1.0]], 3), tuft([0.2, 0.8, 0.3], 6)]
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Mode {
    Written,
    Recorded,
    Split,
}

const MODES: [Mode; 3] = [Mode::Written, Mode::Recorded, Mode::Split];

fn pass(rig: &Rig, scene: FineScene, mode: Mode) -> RenderCore {
    let mut core = rig.core();
    core.set_fine(&rig.gpu, &rig.r, Some(scene)).unwrap();
    let f = core.fine.as_mut().unwrap();
    f.record = mode == Mode::Recorded;
    f.set_split(mode == Mode::Split);
    core
}

/// The arena, the copies and the bones, read back whole.
fn device_bytes(rig: &Rig, core: &RenderCore) -> Vec<Vec<u8>> {
    core.fine.as_ref().unwrap().written_buffers().iter().map(|b| {
        let staging = rig.gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("fine books indep readback"),
            size: b.size(),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = rig.gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        encoder.copy_buffer_to_buffer(b, 0, &staging, 0, b.size());
        map_read(&rig.gpu, encoder, &staging, |bytes| bytes.to_vec())
    }).collect()
}

/// Every pass shown `instances` and `poses` from `view`: the recorded pass holds the written
/// pass's bytes, and every pass draws the written pass's picture. The written pass's picture.
fn step(rig: &Rig, cores: &mut [RenderCore], what: &str, instances: &[FineInstance], poses: &[[[f32; 4]; 3]], view: &CoreView) -> Vec<u8> {
    let pics: Vec<Vec<u8>> = cores.iter_mut().map(|core| {
        core.set_fine_instances(instances.to_vec(), look(), None);
        core.set_fine_poses(poses.to_vec());
        rig.shot(core, view, CoreLook::default()).rgba
    }).collect();
    for (m, pic) in MODES.iter().zip(&pics).skip(1) {
        let differ = pic.chunks_exact(4).zip(pics[0].chunks_exact(4)).filter(|(a, b)| a != b).count();
        assert!(differ == 0, "{what}: the {m:?} pass's picture differs from the written pass's in {differ} pixels");
    }
    let [a, b] = [&cores[0], &cores[1]].map(|core| device_bytes(rig, core));
    for (i, (a, b)) in a.iter().zip(&b).enumerate() {
        let first = a.iter().zip(b.iter()).position(|(x, y)| x != y);
        assert!(a.len() == b.len() && first.is_none(), "{what}: buffer {i} (arena, copies, bones) of the recorded pass differs: sizes {} and {}, first byte {first:?}", a.len(), b.len());
    }
    pics.into_iter().next().unwrap()
}

fn copies_size(core: &RenderCore) -> u64 {
    core.fine.as_ref().unwrap().written_buffers()[1].size()
}

/// **The recorded and the split frames are the written frame** through the copies buffer made
/// afresh, animals that follow figures moving, a whole new model list, an arena that shrinks,
/// and deaths.
#[test]
fn recorded_and_split_frames_are_the_written_frame_through_remakes_and_shrinks() {
    let Some(mut rig) = rig() else { return };
    rig.load(&Scene::empty().floor());
    let rot = |a: f32| [[a.cos(), 0.0, a.sin(), 0.0], [0.0, 1.0, 0.0, 0.0], [-a.sin(), 0.0, a.cos(), 0.0]];
    let mut poses = vec![IDENTITY; 2];
    let mut meadows: Vec<FineInstance> = (0..3).map(|i| meadow(100 + i, 9.0 + 3.0 * i as f32, 6.0)).collect();
    let animals = |meadows: &[FineInstance], with_follower: bool| {
        let mut v = vec![free(1, 0, 8.0, 10.0), free(2, 1, 15.0, 11.0), posed(3, 12.0, 4.0)];
        if with_follower {
            v.push(follower(4, 70));
        }
        v.extend_from_slice(meadows);
        v
    };
    rig.r.set_figures(figures(vec![body(70, [17.0, 5.0, 7.0]), body(71, [6.0, 5.0, 5.0])]));
    let mut cores: Vec<RenderCore> = MODES.iter().map(|&m| pass(&rig, FineScene { models: models(), ..Default::default() }, m)).collect();
    let view = view_at(12.0);
    let first = step(&rig, &mut cores, "first", &animals(&meadows, true), &poses, &view);
    assert!(first.chunks_exact(4).any(|p| p[0] > 200 && p[2] < 80), "fixture: a red block shows");
    let stats = cores[0].fine_stats().unwrap();
    assert!(stats.instances >= 6 && stats.bones >= 2, "fixture: the instances and the posed rows ({stats:?})");
    // Settled: the cover's patches resident.
    step(&rig, &mut cores, "settled", &animals(&meadows, true), &poses, &view);
    let before: Vec<u64> = cores.iter().map(copies_size).collect();
    // Two more bricks: the copies buffer is made afresh (its patches' room doubles).
    meadows.extend((3..5).map(|i| meadow(100 + i, 9.0 + 3.0 * (i - 3) as f32, 9.5)));
    step(&rig, &mut cores, "copies remade", &animals(&meadows, true), &poses, &view);
    step(&rig, &mut cores, "copies remade, settled", &animals(&meadows, true), &poses, &view);
    let after: Vec<u64> = cores.iter().map(copies_size).collect();
    assert!(before.iter().zip(&after).all(|(b, a)| a > b), "fixture: every pass's copies buffer was made afresh ({before:?} -> {after:?})");
    // The animals move: the followed figure walks, the posed one turns.
    rig.r.set_figures(figures(vec![body(70, [16.0, 5.0, 9.0]), body(71, [6.0, 5.0, 5.0])]));
    poses = vec![rot(0.4), rot(-0.3)];
    step(&rig, &mut cores, "animals moved", &animals(&meadows, true), &poses, &view);
    step(&rig, &mut cores, "camera moved", &animals(&meadows, true), &poses, &view_at(11.0));
    // A whole new model list (the old ones first, one more).
    let mut more = models();
    more.push(block(&[[0.9, 0.9, 0.9]], 5));
    for core in &mut cores {
        core.set_fine_models(&rig.gpu, more.clone()).unwrap();
    }
    step(&rig, &mut cores, "set_models", &animals(&meadows, true), &poses, &view);
    // An arena with much room, then a put: the arena shrinks (repacked on the device).
    for core in &mut cores {
        core.set_fine_models_with_room(&rig.gpu, more.clone(), 48 << 20).unwrap();
    }
    step(&rig, &mut cores, "roomy arena", &animals(&meadows, true), &poses, &view);
    for core in &mut cores {
        assert!(core.put_fine_model(&rig.gpu, 1, block(&[[0.0, 0.6, 1.0]], 2)).unwrap());
        assert!(core.fine.as_ref().unwrap().books.arena_shrinks > 0, "fixture: the put shrinks the arena");
    }
    step(&rig, &mut cores, "arena shrunk", &animals(&meadows, true), &poses, &view);
    // Deaths: the follower and a brick.
    meadows.remove(1);
    step(&rig, &mut cores, "died", &animals(&meadows, false), &poses, &view);
    rig.no_errors();
}

/// **The split switched off and on between frames draws the whole frame** (the brief: "set_split
/// toggled between frames"): a pass holding free blocks, cover bricks after them, a posed animal
/// and a follower, its split turned off after two frames and on again, draws what the written
/// pass draws at every frame.
#[test]
fn the_split_switched_off_and_on_between_frames_draws_the_written_frame() {
    let Some(mut rig) = rig() else { return };
    rig.load(&Scene::empty().floor());
    let instances = vec![free(1, 0, 8.0, 10.0), free(2, 1, 15.0, 11.0), posed(3, 12.0, 4.0), follower(4, 70),
        meadow(100, 9.0, 6.0), meadow(101, 12.0, 6.0), meadow(102, 15.0, 6.0)];
    rig.r.set_figures(figures(vec![body(70, [17.0, 5.0, 7.0])]));
    let mut cores: Vec<RenderCore> = MODES.iter().map(|&m| pass(&rig, FineScene { models: models(), ..Default::default() }, m)).collect();
    let view = view_at(12.0);
    let poses = vec![IDENTITY; 2];
    step(&rig, &mut cores, "first", &instances, &poses, &view);
    step(&rig, &mut cores, "settled", &instances, &poses, &view);
    cores[2].fine.as_mut().unwrap().set_split(false);
    assert!(cores[2].fine.as_ref().unwrap().split.is_none());
    step(&rig, &mut cores, "split off", &instances, &poses, &view);
    cores[2].fine.as_mut().unwrap().set_split(true);
    assert!(cores[2].fine.as_ref().unwrap().split.is_some());
    step(&rig, &mut cores, "split on again", &instances, &poses, &view);
    step(&rig, &mut cores, "split on again, settled", &instances, &poses, &view);
    rig.no_errors();
}

/// **The recorded and the split frames are the written frame with the LIVE style**: a posed
/// instance of the rig's model drawn LIVE (the per-picture arm built by the pass), in view and
/// moved.
#[test]
fn recorded_and_split_frames_are_the_written_frame_with_live() {
    let Some(mut rig) = rig() else { return };
    rig.load(&Scene::empty());
    let fat = bending_cylinder(0.12, 0.25, 0.06, std::f32::consts::FRAC_PI_2, 24, 0.02);
    let thin = bending_cylinder(0.06, 0.25, 0.06, std::f32::consts::FRAC_PI_2, 24, 0.02);
    let scene = || FineScene {
        models: vec![crate::fine_skin::model("thin", &thin, 0.125, 8, 1).unwrap(), block(&[[1.0, 0.0, 0.0]], 4)],
        live: Some(FineLive { model: 0, rig: std::sync::Arc::new(fat.clone()), unit_m: 0.125 }),
        ..Default::default()
    };
    let mut cores: Vec<RenderCore> = MODES.iter().map(|&m| pass(&rig, scene(), m)).collect();
    for core in &mut cores {
        core.set_fine_style(FineStyle::Live);
    }
    let rigged = |x: f32| FineInstance { key: 1, model: 0, place: FinePlace::Posed { pos: [x, 5.0, 6.0], heading: std::f32::consts::FRAC_PI_2, first: 0, count: 2 } };
    let view = CoreCamera::framing([12.0, 5.5, 6.0], 20.0, 25.0, 35.0, 12.0, PIC).view(PIC);
    let first = step(&rig, &mut cores, "LIVE", &[rigged(10.0), free(2, 1, 14.0, 7.0)], &[IDENTITY; 2], &view);
    assert!(cores.iter().all(|c| c.fine_stats().unwrap().live > 0), "fixture: every pass draws LIVE");
    let moved = step(&rig, &mut cores, "LIVE moved", &[rigged(11.0), free(2, 1, 14.0, 7.0)], &[IDENTITY; 2], &view);
    assert!(first != moved, "fixture: the move shows");
    rig.no_errors();
}
