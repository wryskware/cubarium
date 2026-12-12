//! FINE-MOVE: the settled cover bricks' walk draws what the walk one by one draws, on any
//! number of helper threads, as the camera moves; their kept rows are made again only for
//! the bricks that changed.

use std::sync::Arc;

use super::*;
use super::cover_put_indep::block;
use crate::fine::{LodLook, Model};
use crate::wgpu_backend::render_core::fine::{FinePass, FinePick, FineStats};
use crate::wgpu_backend::render_core::{FineInstance, FinePlace, FineScene};

fn brick(key: u64, model: usize, x: f32, z: f32, layered: bool) -> FineInstance {
    FineInstance { key, model, place: FinePlace::Meadow { pos: [x, 4.0, z], layered, still: key % 2 == 0 } }
}

fn models() -> Vec<Model> {
    vec![
        block(&[[0.2, 0.8, 0.3], [0.6, 0.9, 0.2]], 6),
        block(&[[0.1, 0.5, 0.2]], 8),
        block(&[[0.7, 0.7, 0.2], [0.3, 0.6, 0.1]], 5),
    ]
}

/// Cover bricks over the whole ring (two runs of the walk and more), with the instances it
/// leaves to the general walk among them: a brick past the base lap, an unlayered brick and a
/// free model.
fn instances() -> Vec<FineInstance> {
    let mut out = Vec::new();
    for x in (0..W).step_by(2) {
        for z in (0..D).step_by(2) {
            out.push(brick(1000 + u64::from(x * 100 + z), ((x + z) % 3) as usize, x as f32, z as f32, true));
        }
    }
    out.insert(17, brick(7, 1, -3.0, 5.0, true));
    out.insert(140, brick(8, 2, 9.0, 9.0, false));
    out.insert(200, FineInstance { key: 9, model: 0, place: FinePlace::Free { pos: [14.0, 5.0, 6.0], heading: 0.3 } });
    out
}

/// A turn round the world's middle, then a step in.
fn views() -> Vec<CoreView> {
    let mut v: Vec<CoreView> = [0.0, 30.0, 75.0, 160.0, 250.0]
        .iter()
        .map(|&yaw| CoreCamera::framing([20.0, 4.0, 12.0], yaw, 40.0, 35.0, 30.0, PIC).view(PIC))
        .collect();
    // Close over a corner, looking down: tiles fall out of view.
    v.push(CoreCamera::framing([6.0, 4.0, 5.0], 0.0, 80.0, 35.0, 8.0, PIC).view(PIC));
    v
}

/// What one frame drew: its stats, picks, entries (each naming its figure record) and picture.
#[derive(Debug, PartialEq)]
struct Drawn {
    stats: FineStats,
    picks: Vec<FinePick>,
    entries: Vec<u8>,
    pic: Vec<u8>,
}

fn frame(rig: &Rig, core: &mut RenderCore, view: &CoreView) -> (Drawn, u32) {
    let pic = rig.shot(core, view, CoreLook::default()).rgba;
    let f = core.fine.as_ref().unwrap();
    // The model buffers' bytes follow the arena's history (a put model keeps its room), not
    // what is drawn.
    // And the bytes uploaded follow what the device held before (a pass uploads what differs).
    // FINE-PLANTS-2: the arena's size, as the models' bytes, depends on how it grew, not on what it draws.
    let stats = FineStats { model_bytes: 0, arena_bytes: 0, upload_bytes: 0, ..f.stats };
    (Drawn { stats, picks: f.picks.clone(), entries: f.entry_bytes(), pic }, f.cpu.cover_walked)
}

/// FINE-PLANTS-6: `d` with its entries' arena slots zeroed (a put model lands wherever there is
/// room; a fresh pass packs it), for comparing with a fresh pass.
fn addressless(d: Drawn) -> Drawn {
    Drawn { entries: FinePass::addressless(&d.entries), ..d }
}

/// Each view's frame after a first (which settles every brick's model), and the bricks the
/// cover walk took on each.
fn run(rig: &Rig, walk: bool, helpers: Option<Arc<rayon::ThreadPool>>) -> Vec<(Drawn, u32)> {
    let mut core = rig.core();
    core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: models(), ..Default::default() })).unwrap();
    core.set_helpers(helpers);
    let f = core.fine.as_mut().unwrap();
    f.cover_walk = walk;
    f.tile = 4.0;
    core.set_fine_instances(instances(), LodLook::default(), None);
    let views = views();
    frame(rig, &mut core, &views[0]);
    views.iter().map(|v| frame(rig, &mut core, v)).collect()
}

#[test]
fn as_the_camera_moves_the_cover_walk_draws_what_the_walk_one_by_one_draws_on_any_threads() {
    let Some(mut rig) = rig() else { return };
    rig.load(&Scene::empty());
    let pool = |n| Some(Arc::new(rayon::ThreadPoolBuilder::new().num_threads(n).build().unwrap()));
    let each = run(&rig, false, None);
    let alone = run(&rig, true, None);
    let three = run(&rig, true, pool(3));
    let two = run(&rig, true, pool(2));
    assert!(each.iter().all(|(_, walked)| *walked == 0), "off: no brick takes the cover walk");
    assert!(alone.iter().all(|(d, walked)| *walked > 128 && d.stats.instances > 0), "on: the bricks walked in runs, some drawn");
    assert!(each.iter().any(|(d, _)| d.stats.candidates > 0 && d.stats.passed > 0), "a view with candidates and tiles passed over");
    for (i, (((a, _), (b, _)), ((c, _), (d, _)))) in each.iter().zip(&alone).zip(three.iter().zip(&two)).enumerate() {
        assert_eq!(a, b, "view {i}: the cover walk on the calling thread draws what the walk one by one draws");
        assert_eq!(b, c, "view {i}: three helpers draw the same");
        assert_eq!(b, d, "view {i}: two helpers draw the same");
    }
    rig.no_errors();
}

#[test]
fn a_bricks_kept_row_is_made_again_only_when_it_or_its_model_changes() {
    let Some(mut rig) = rig() else { return };
    rig.load(&Scene::empty());
    let views = views();
    let made = |core: &RenderCore| core.fine.as_ref().unwrap().cpu.rows_made;
    // A fresh pass's frame of the same scene and view (what a kept row must draw).
    let fresh = |models: Vec<Model>, list: Vec<FineInstance>, view: &CoreView| {
        let mut core = rig.core();
        core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models, ..Default::default() })).unwrap();
        core.fine.as_mut().unwrap().tile = 4.0;
        core.set_fine_instances(list, LodLook::default(), None);
        frame(&rig, &mut core, view);
        frame(&rig, &mut core, view).0
    };
    let mut core = rig.core();
    let mut list = instances();
    let mut ms = models();
    core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: ms.clone(), ..Default::default() })).unwrap();
    core.fine.as_mut().unwrap().tile = 4.0;
    core.set_fine_instances(list.clone(), LodLook::default(), None);
    frame(&rig, &mut core, &views[0]);
    assert_eq!(made(&core) as usize, list.len(), "the first frame makes every row");
    frame(&rig, &mut core, &views[1]);
    assert_eq!(made(&core), 0, "a camera move makes none");
    // Growing plants and other figures precede the cover in a live list.
    // Changing only that prefix must shift the figure indices, not the patches.
    list.insert(0, FineInstance { key: 10, model: 2, place: FinePlace::Free { pos: [9.0, 5.0, 7.0], heading: 0.3 } });
    core.set_fine_instances(list.clone(), LodLook::default(), None);
    let (got, _) = frame(&rig, &mut core, &views[2]);
    assert_eq!(made(&core), 0, "inserting a figure moves no patch");
    assert_eq!(addressless(got), addressless(fresh(ms.clone(), list.clone(), &views[2])));
    list.remove(0);
    core.set_fine_instances(list.clone(), LodLook::default(), None);
    frame(&rig, &mut core, &views[1]);
    assert_eq!(made(&core), 0, "removing the figure moves no patch");
    // One brick moved: its row alone.
    list[30] = brick(list[30].key, list[30].model, 3.0, 21.0, true);
    core.set_fine_instances(list.clone(), LodLook::default(), None);
    frame(&rig, &mut core, &views[1]);
    assert_eq!(made(&core), 1, "the moved brick's row alone");
    let (got, _) = frame(&rig, &mut core, &views[2]);
    assert_eq!(addressless(got), addressless(fresh(ms.clone(), list.clone(), &views[2])), "draws as a fresh pass after the move");
    // One model put in place: the rows of the bricks on it.
    ms[1] = block(&[[0.9, 0.2, 0.2]], 3);
    assert!(core.put_fine_model(&rig.gpu, 1, ms[1].clone()).unwrap());
    frame(&rig, &mut core, &views[2]);
    assert_eq!(made(&core) as usize, list.iter().filter(|i| i.model == 1).count(), "the rows on the put model");
    frame(&rig, &mut core, &views[3]);
    assert_eq!(made(&core), 0);
    // A list of another length: made whole.
    list.pop();
    core.set_fine_instances(list.clone(), LodLook::default(), None);
    frame(&rig, &mut core, &views[3]);
    assert_eq!(made(&core) as usize, list.len(), "a list of another length makes every row");
    let (got, _) = frame(&rig, &mut core, &views[4]);
    assert_eq!(addressless(got), addressless(fresh(ms, list, &views[4])), "draws as a fresh pass");
    rig.no_errors();
}
