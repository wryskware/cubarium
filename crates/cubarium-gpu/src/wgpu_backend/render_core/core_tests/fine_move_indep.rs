//! MOVE-TESTS (independent): **the fine pass that keeps its cover rows, walks its cover on
//! helper threads, makes only the entries the cap keeps and uploads only what changed draws
//! what a pass made from scratch draws.**
//!
//! Oracles: a fresh pass (a new core given the final models and instances, its first frame,
//! when no brick has taken the cover walk yet); the pass with the cover walk off on the calling
//! thread (the walk one by one); the device's own entries buffer read back; and, under the cap,
//! the documented rule worked out here from the bricks' places (the nearest copies to the eye
//! are kept). Each fixture checks that the thing under test happened (the cover walk took
//! bricks, the change shows, the cap bound), so an equality cannot pass on a frame that never
//! held it. Nothing here pins a default, a count of the code's or a hash: the cap is read from
//! the pass ([`max_entries`]) and the fixture sized from it.
//!
//! A child of `core_tests`, GPU only; skips without an adapter as every test here does.
#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::sync::Arc;

use super::*;
use crate::fine::{Colour, Fill, Grid, LodLook, Model, ModelSpec};
use crate::wgpu_backend::render_core::fine::{FinePass, FinePick, FineStats, max_entries};
use crate::wgpu_backend::render_core::{FineInstance, FinePlace, FineScene, Primary};

/// The floor's top (`Scene::floor`).
const G: f32 = 2.0;
/// Bytes of one logical entry after expanding compact cover references.
const ENTRY: usize = crate::wgpu_backend::render_core::fine::ENTRY_BYTES as usize;

/// A model of `cells` cells (three to a row along x, rows along z), `levels` levels from
/// `finest`, one colour.
fn model(cells: i32, finest: f32, levels: usize, rgb: [f32; 3]) -> Model {
    Model::build(
        &ModelSpec { name: "move-indep".into(), finest, anchor: [0.0; 3], levels, fill: Fill::Ball, rigged: false },
        Grid::from_cells((0..cells).map(|i| ([i % 3, (i / 9) % 2, (i / 3) % 3], 0u16, 0u8))),
        vec![Colour { base: rgb, emit: None }],
    )
    .unwrap()
}

fn brick(key: u64, model: usize, x: f32, z: f32, still: bool) -> FineInstance {
    FineInstance { key, model, place: FinePlace::Meadow { pos: [x, G, z], layered: true, still } }
}

fn pool(n: usize) -> Option<Arc<rayon::ThreadPool>> {
    Some(Arc::new(rayon::ThreadPoolBuilder::new().num_threads(n).build().unwrap()))
}

/// No level fades and no hysteresis: an instance's level is its distance's alone, not the
/// views before (so a pass with a history draws its free models at a fresh pass's levels).
fn look() -> LodLook {
    LodLook { fade_s: 0.0, hysteresis: 0.0, ..LodLook::default() }
}

/// What one frame drew: its stats (less the model arena's bytes, which follow its history of
/// puts, and the bytes uploaded, which follow what the device held), picks, entries, picture.
#[derive(PartialEq)]
struct Drawn {
    stats: FineStats,
    picks: Vec<FinePick>,
    entries: Vec<u8>,
    pic: Vec<u8>,
}

fn draw(rig: &Rig, core: &mut RenderCore, scene: &Scene, view: &CoreView, look: CoreLook) -> Drawn {
    if matches!(look.primary, Primary::Mesh { .. }) {
        core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).expect("sync meshes");
    }
    let (pic, _) = core.render(&rig.gpu, &rig.r, view, look, PIC).expect("core frame");
    let f = core.fine.as_ref().unwrap();
    // FINE-PLANTS-2: the arena's size, as the models' bytes, depends on how it grew, not on what it draws.
    let stats = FineStats { model_bytes: 0, arena_bytes: 0, upload_bytes: 0, ..f.stats };
    Drawn { stats, picks: f.picks.clone(), entries: f.entry_bytes(), pic }
}

/// `a` and `b` draw the same, with a message that says where they part.
fn same(a: &Drawn, b: &Drawn, what: &str) {
    assert_eq!(a.stats, b.stats, "{what}: stats");
    assert!(a.picks == b.picks, "{what}: picks differ ({} and {})", a.picks.len(), b.picks.len());
    if a.entries != b.entries {
        let (ea, eb) = (a.entries.chunks(ENTRY), b.entries.chunks(ENTRY));
        let first = ea.zip(eb).position(|(x, y)| x != y);
        panic!("{what}: entries differ ({} and {} entries, first differing {first:?})", a.entries.len() / ENTRY, b.entries.len() / ENTRY);
    }
    let px = a.pic.chunks_exact(4).zip(b.pic.chunks_exact(4)).filter(|(p, q)| p != q).count();
    assert!(a.pic == b.pic, "{what}: {px} pixels differ");
}

/// A fresh pass's first frame of `models` and `list`, tiles of `tile`, at `view`. Its
/// `passed` is 0 by design (a frame meeting keys first tests each brick, FINE-PREP: "the same
/// frame, fewer tested"), so a comparison with it leaves that count out ([`same_as_fresh`]).
fn fresh(rig: &Rig, scene: &Scene, models: &[Model], list: &[FineInstance], tile: f32, view: &CoreView, look: CoreLook) -> Drawn {
    let mut core = rig.core();
    core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: models.to_vec(), ..Default::default() })).unwrap();
    core.fine.as_mut().unwrap().tile = tile;
    core.set_fine_instances(list.to_vec(), self::look(), None);
    let d = draw(rig, &mut core, scene, view, look);
    assert_eq!(core.fine_cpu().unwrap().cover_walked, 0, "a fresh pass's first frame walks every brick one by one");
    d
}

/// [`same`] against a fresh pass's first frame, the count of bricks passed over by tile left
/// out (how the frame was found, not what it draws).
fn same_as_fresh(got: &Drawn, want: &Drawn, what: &str) {
    // FINE-PLANTS-6: and the entries' arena slots (where a put model landed, not what it draws).
    let strip = |d: &Drawn| Drawn { stats: FineStats { passed: 0, ..d.stats }, picks: d.picks.clone(), entries: FinePass::addressless(&d.entries), pic: d.pic.clone() };
    same(&strip(got), &strip(want), what);
}

fn perspective(focus: [f32; 3], yaw: f32, across: f32) -> CoreView {
    CoreCamera::framing(focus, yaw, 40.0, 35.0, across, PIC).view(PIC)
}

/// The pass's frame state, by its public meters.
fn cpu(core: &RenderCore) -> crate::wgpu_backend::render_core::fine::FineCpu {
    core.fine_cpu().unwrap()
}

/// Bricks over the whole ring, two runs of the walk and more, three models, with a free model
/// and an unlayered brick among them (the general walk's).
fn field() -> Vec<FineInstance> {
    let mut out = Vec::new();
    for x in (0..W).step_by(2) {
        for z in (0..D).step_by(2) {
            let i = out.len() as u64;
            out.push(brick(500 + i, (i % 3) as usize, x as f32 + 0.5, z as f32 + 0.25, i % 2 == 0));
        }
    }
    out.insert(60, FineInstance { key: 9, model: 0, place: FinePlace::Free { pos: [14.0, G, 6.0], heading: 0.4 } });
    out.insert(130, FineInstance { key: 8, model: 1, place: FinePlace::Meadow { pos: [9.0, G, 9.0], layered: false, still: false } });
    out
}

fn field_models() -> Vec<Model> {
    vec![model(4, 1.0, 2, [0.2, 0.8, 0.3]), model(7, 0.5, 2, [0.8, 0.7, 0.2]), model(3, 0.25, 2, [0.3, 0.4, 0.9])]
}

/// The views a test turns through: round the middle, then close over a corner looking down
/// (tiles fall out of view, laps across the seam come in).
fn turn() -> Vec<CoreView> {
    let mut v: Vec<CoreView> = [10.0, 55.0, 140.0, 230.0].iter().map(|&yaw| perspective([20.0, G, 12.0], yaw, 34.0)).collect();
    v.push(CoreCamera::framing([3.0, G, 4.0], 300.0, 70.0, 35.0, 12.0, PIC).view(PIC));
    v
}

/// **Bricks moved, made still, turned unlayered, moved out of the world and moved to another
/// model, under a turning camera, each draw what a fresh pass draws; a camera move alone makes
/// no row.** One pass on three helpers keeps its rows throughout; after each change its frame
/// is compared with a fresh pass's of the same lists and view. Rejects a stale row (its tile,
/// sphere or cull radius) after a brick moved to another tile or left the world, an entry that
/// keeps an old `still`, a brick that keeps taking the cover walk once it is no longer a
/// layered brick, and rows made again for a camera move.
#[test]
fn bricks_changed_under_a_turning_camera_draw_what_a_fresh_pass_draws() {
    let Some(mut rig) = rig() else { return };
    let scene = Scene::empty().floor();
    rig.load(&scene);
    let models = field_models();
    let mut list = field();
    let views = turn();
    let tile = 4.0;
    let plain = CoreLook::default();
    let mut core = rig.core();
    core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: models.clone(), ..Default::default() })).unwrap();
    core.set_helpers(pool(3));
    core.fine.as_mut().unwrap().tile = tile;
    core.set_fine_instances(list.clone(), look(), None);
    draw(&rig, &mut core, &scene, &views[0], plain);
    for (i, v) in views.iter().enumerate().skip(1) {
        let got = draw(&rig, &mut core, &scene, v, plain);
        assert_eq!(cpu(&core).rows_made, 0, "view {i}: a camera move makes no row");
        assert!(cpu(&core).cover_walked > 128, "view {i}: the fixture's bricks take the cover walk ({})", cpu(&core).cover_walked);
        same_as_fresh(&got, &fresh(&rig, &scene, &models, &list, tile, v, plain), &format!("view {i} against a fresh pass"));
    }
    let find = |list: &[FineInstance], key: u64| list.iter().position(|i| i.key == key).unwrap();
    // (what, the change, whether the frame of the change itself must be a fresh pass's: a
    // brick moved to another model is culled and its level asked by the model it leaves on
    // that frame, by design, so only its settled frames are compared.)
    let steps: Vec<(&str, Box<dyn Fn(&mut Vec<FineInstance>)>, bool)> = vec![
        ("a brick moved to another tile", Box::new(move |l| {
            let n = find(l, 520);
            l[n].place = FinePlace::Meadow { pos: [33.5, G, 17.25], layered: true, still: false };
        }), true),
        ("bricks made still and made to sway", Box::new(move |l| {
            for key in [521, 522, 600, 601] {
                let n = find(l, key);
                if let FinePlace::Meadow { pos, layered, still } = l[n].place {
                    l[n].place = FinePlace::Meadow { pos, layered, still: !still };
                }
            }
        }), true),
        ("a brick turned unlayered and one moved out of the world", Box::new(move |l| {
            let n = find(l, 530);
            if let FinePlace::Meadow { pos, still, .. } = l[n].place {
                l[n].place = FinePlace::Meadow { pos, layered: false, still };
            }
            let n = find(l, 531);
            l[n].place = FinePlace::Meadow { pos: [-3.0, G, 6.0], layered: true, still: false };
        }), true),
        ("bricks moved to another model", Box::new(move |l| {
            for key in [540, 541, 542] {
                let n = find(l, key);
                l[n].model = (l[n].model + 1) % 3;
            }
        }), false),
        ("the brick out of the world back in, the unlayered brick layered again", Box::new(move |l| {
            let n = find(l, 531);
            l[n].place = FinePlace::Meadow { pos: [5.0, G, 3.0], layered: true, still: true };
            let n = find(l, 530);
            if let FinePlace::Meadow { pos, still, .. } = l[n].place {
                l[n].place = FinePlace::Meadow { pos, layered: true, still };
            }
        }), true),
    ];
    for (k, (what, change, at_once)) in steps.iter().enumerate() {
        let before = list.clone();
        change(&mut list);
        assert!(list != before, "{what}: the fixture changed the list");
        core.set_fine_instances(list.clone(), look(), None);
        let v = &views[(k + 1) % views.len()];
        let got = draw(&rig, &mut core, &scene, v, plain);
        let want = fresh(&rig, &scene, &models, &list, tile, v, plain);
        if *at_once {
            same_as_fresh(&got, &want, &format!("{what}: the changed frame against a fresh pass"));
        }
        // Settled (a moved model's swap ends), then the camera moves on: no rows, same as fresh.
        let v2 = &views[(k + 2) % views.len()];
        draw(&rig, &mut core, &scene, v2, plain);
        let got = draw(&rig, &mut core, &scene, v, plain);
        assert_eq!(cpu(&core).rows_made, 0, "{what}: the camera moving after it makes no row");
        same_as_fresh(&got, &want, &format!("{what}: settled, back at the view, against a fresh pass"));
    }
    rig.no_errors();
}

/// **Models put in place (larger, the bricks' spheres moved), a model added that bricks
/// already named, and the whole model list set again draw what a fresh pass draws; the rows
/// made are those of the bricks on what changed; after the list is set again, a camera move
/// makes no row** (even when a brick was moved just before the list was set). Rejects a stale
/// row after a model swap (its cull radius and screen sphere the old model's: levels and laps
/// culled by the old sphere), a brick naming a model that was missing kept out of the cover
/// walk, and a whole refresh that leaves the brick named before it to be made again.
#[test]
fn models_put_added_and_set_again_draw_what_a_fresh_pass_draws() {
    let Some(mut rig) = rig() else { return };
    let scene = Scene::empty().floor();
    rig.load(&scene);
    let mut models = field_models();
    let mut list = field();
    // Six bricks name model 3, not in the list yet.
    for key in [550, 551, 552, 553, 554, 555] {
        let n = list.iter().position(|i| i.key == key).unwrap();
        list[n].model = 3;
    }
    let views = turn();
    let tile = 4.0;
    let plain = CoreLook::default();
    let mut core = rig.core();
    core.set_fine(&rig.gpu, &rig.r, Some(FineScene::default())).unwrap();
    core.set_fine_models_with_room(&rig.gpu, models.clone(), 1 << 20).unwrap();
    core.set_helpers(pool(2));
    core.fine.as_mut().unwrap().tile = tile;
    core.set_fine_instances(list.clone(), look(), None);
    draw(&rig, &mut core, &scene, &views[0], plain);
    draw(&rig, &mut core, &scene, &views[1], plain);
    assert_eq!(cpu(&core).rows_made, 0);
    // The rows a put of model `m` must make: at least its layered bricks', at most every
    // instance naming it (a row is a brick's; making the others' empty rows again is allowed).
    let rows_for = |list: &[FineInstance], m: usize| {
        let bricks = list.iter().filter(|i| i.model == m && matches!(i.place, FinePlace::Meadow { layered: true, .. })).count();
        bricks..=list.iter().filter(|i| i.model == m).count()
    };

    // Model 0 put: much larger, its sphere's centre moved (its bricks' rows change).
    models[0] = model(27, 1.0, 2, [0.9, 0.3, 0.3]);
    assert!(core.put_fine_model(&rig.gpu, 0, models[0].clone()).unwrap(), "the put fits its room");
    let got = draw(&rig, &mut core, &scene, &views[2], plain);
    let made = cpu(&core).rows_made as usize;
    assert!(rows_for(&list, 0).contains(&made), "model 0 put: the rows of its bricks ({made}, want {:?})", rows_for(&list, 0));
    same_as_fresh(&got, &fresh(&rig, &scene, &models, &list, tile, &views[2], plain), "model 0 put larger");
    let got = draw(&rig, &mut core, &scene, &views[4], plain);
    assert_eq!(cpu(&core).rows_made, 0);
    same_as_fresh(&got, &fresh(&rig, &scene, &models, &list, tile, &views[4], plain), "model 0 put, the camera moved");

    // Model 2 put smaller (a brick all but emptied: one cell).
    models[2] = model(1, 0.25, 1, [0.6, 0.2, 0.8]);
    assert!(core.put_fine_model(&rig.gpu, 2, models[2].clone()).unwrap());
    let got = draw(&rig, &mut core, &scene, &views[3], plain);
    let made = cpu(&core).rows_made as usize;
    assert!(rows_for(&list, 2).contains(&made), "model 2 put: the rows of its bricks ({made}, want {:?})", rows_for(&list, 2));
    same_as_fresh(&got, &fresh(&rig, &scene, &models, &list, tile, &views[3], plain), "model 2 put smaller");

    // Model 3 added: the six bricks naming it become bricks.
    models.push(model(5, 0.5, 2, [0.2, 0.9, 0.9]));
    let walked_before = cpu(&core).cover_walked;
    assert!(core.put_fine_model(&rig.gpu, 3, models[3].clone()).unwrap());
    let got = draw(&rig, &mut core, &scene, &views[0], plain);
    assert_eq!(cpu(&core).rows_made, 6, "model 3 added: the rows of the six bricks naming it");
    same_as_fresh(&got, &fresh(&rig, &scene, &models, &list, tile, &views[0], plain), "model 3 added");
    draw(&rig, &mut core, &scene, &views[1], plain);
    let got = draw(&rig, &mut core, &scene, &views[0], plain);
    assert!(cpu(&core).cover_walked > walked_before, "settled, the bricks on model 3 take the cover walk too");
    same_as_fresh(&got, &fresh(&rig, &scene, &models, &list, tile, &views[0], plain), "model 3 added, settled");

    // A brick moved, then the whole model list set again (other sizes) before one frame.
    let n = list.iter().position(|i| i.key == 560).unwrap();
    list[n].place = FinePlace::Meadow { pos: [37.0, G, 2.5], layered: true, still: true };
    core.set_fine_instances(list.clone(), look(), None);
    models = vec![
        model(2, 0.5, 2, [0.9, 0.9, 0.3]),
        model(9, 0.25, 2, [0.3, 0.9, 0.5]),
        model(6, 1.0, 1, [0.7, 0.4, 0.9]),
        model(12, 0.5, 2, [0.9, 0.5, 0.2]),
    ];
    core.set_fine_models(&rig.gpu, models.clone()).unwrap();
    let got = draw(&rig, &mut core, &scene, &views[2], plain);
    assert_eq!(cpu(&core).rows_made as usize, list.len(), "the list set again: every row");
    same_as_fresh(&got, &fresh(&rig, &scene, &models, &list, tile, &views[2], plain), "the model list set again");
    let got = draw(&rig, &mut core, &scene, &views[3], plain);
    assert_eq!(cpu(&core).rows_made, 0, "the camera moved after the list was set again: nothing changed, no row");
    same_as_fresh(&got, &fresh(&rig, &scene, &models, &list, tile, &views[3], plain), "the model list set again, the camera moved");
    rig.no_errors();
}

/// The grass can grow or shrink without changing either tree. A new voxel size
/// fits the same face and palette slots but must still reach the affected tree.
#[test]
fn resizing_the_meadow_uploads_only_plants_whose_model_changed() {
    use crate::wgpu_backend::render_core::fine::PlantMorph;

    let Some(mut rig) = rig() else { return };
    rig.load(&Scene::empty().floor());
    let mut core = rig.core();
    let tree = |size| model(2, size, 1, [0.2, 0.7, 0.3]);
    let models = vec![tree(0.25), tree(0.25), model(1, 0.5, 1, [0.3, 0.6, 0.2])];
    core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models, ..Default::default() })).unwrap();
    let plants = [0u32, 1].map(|slot| FineInstance {
        key: 100 + u64::from(slot),
        model: slot as usize,
        place: FinePlace::Grown {
            root: [17.0 + 2.0 * slot as f32, G, 11.0], quarter: 0, plant: Some(slot),
            exponent: 1.0, top: 1.0, morph: PlantMorph::standing(0, [0; 4]),
        },
    });
    let grass = [brick(200, 2, 16.0, 9.0, true), brick(201, 2, 20.0, 9.0, true)];
    let view = perspective([18.0, G, 11.0], 0.0, 36.0);
    let frame = |core: &mut RenderCore, count: usize, uploads: u32, what: &str| {
        let mut list = plants.to_vec();
        list.extend_from_slice(&grass[..count]);
        let pass = core.fine.as_mut().unwrap();
        pass.set_instances(list, look(), Some(0));
        pass.prepare(&rig.gpu, &rig.r, &view, &view, PIC, PIC, None, None, None).unwrap();
        assert_eq!(pass.stats.plant_entries, 2, "{what}: both trees visible");
        assert_eq!(pass.cpu.rows_made, count as u32, "{what}: meadow rebuilt");
        assert_eq!(pass.cpu.plant_rows_made, uploads, "{what}: plant rows rebuilt");
        assert_eq!(pass.cpu.plant_rows_sent, uploads, "{what}: plant rows uploaded");
    };
    frame(&mut core, 1, 2, "initial upload");
    frame(&mut core, 2, 0, "add grass");
    frame(&mut core, 1, 0, "remove grass");
    assert!(core.put_fine_model(&rig.gpu, 1, tree(0.5)).unwrap());
    frame(&mut core, 2, 1, "replace the right tree and add grass");
    // The first two logical entries are the trees. Check pos.x and pos.w
    // (voxel size) together so uploading just the wrong tree cannot pass.
    let entries = core.fine.as_ref().unwrap().entry_bytes();
    let trees: Vec<_> = entries.chunks_exact(ENTRY).take(2).map(|row| {
        let pos: [f32; 4] = bytemuck::pod_read_unaligned(&row[..16]);
        (pos[0], pos[3])
    }).collect();
    assert!(trees.contains(&(17.5, 0.25)) && trees.contains(&(19.5, 0.5)), "{trees:?}");
    check_device_entries(&rig, &core, "in-place tree replacement");
    frame(&mut core, 1, 0, "remove grass after the replacement");
    rig.no_errors();
}

/// The list of `n` instances for the run-boundary test: bricks spread over the ring (three
/// models, still and swaying), and, when `seam`, the two instances either side of the first
/// run's end (127 and 128) a free model and an unlayered brick (the general walk's).
fn runs_list(n: usize, seam: bool) -> Vec<FineInstance> {
    (0..n)
        .map(|i| {
            let (x, z) = ((i * 7 % W as usize) as f32 + 0.25 * (i % 4) as f32, (i * 5 % D as usize) as f32 + 0.5 * (i % 2) as f32);
            let key = 3000 + i as u64;
            match i {
                127 if seam => FineInstance { key, model: 0, place: FinePlace::Free { pos: [x, G, z], heading: 1.0 } },
                128 if seam => FineInstance { key, model: 1, place: FinePlace::Meadow { pos: [x, G, z], layered: false, still: true } },
                _ => brick(key, i % 3, x, z, i % 2 == 0),
            }
        })
        .collect()
}

/// **The frame is the same on no helpers, one, two and eight, at lists just below, at and
/// above a whole number of the walk's runs, and with no instances**, and it is what the walk
/// one by one draws. Lists of 0, 1, 127, 128, 129, 256, 257 and 385 instances, and 129 and 257
/// with a general instance either side of the first run's end; each drawn on a pass with the
/// cover walk off (the reference), and on passes with it on and 0, 1, 2 and 8 helpers; then
/// 129 and 257 again under the mesh primary (its screen rectangles made by the cover walk).
/// The view leaves part of the ring out (bricks passed over by tile and hidden). Rejects an
/// off-by-one where a run starts or ends (a brick's lists read from its neighbour's, the last
/// run lost), a join out of order on helpers, and lists that depend on the thread count.
#[test]
fn the_frame_is_the_same_on_any_helpers_at_any_run_boundary() {
    let Some(mut rig) = rig() else { return };
    let scene = Scene::empty().floor();
    rig.load(&scene);
    let models = field_models();
    // Steep and close: tiles out of view on every lap are passed over, others hidden.
    let view = CoreCamera::framing([14.0, G, 10.0], 40.0, 70.0, 35.0, 14.0, PIC).view(PIC);
    // A view beside it the first frame of each list is drawn at, so the compared frame is
    // always made (never the first kept) and every model's screen bounds exist by then.
    let beside = CoreCamera::framing([14.5, G, 10.5], 41.0, 70.0, 35.0, 14.0, PIC).view(PIC);
    let plain = CoreLook::default();
    let mesh = CoreLook { primary: Primary::Mesh { samples: 1 }, ..CoreLook::default() };
    let configs: [(&str, bool, Option<Arc<rayon::ThreadPool>>); 5] =
        [("one by one", false, None), ("no helpers", true, None), ("one helper", true, pool(1)), ("two", true, pool(2)), ("eight", true, pool(8))];
    let cases: Vec<(usize, bool, CoreLook)> = [0, 1, 127, 128, 129, 256, 257, 385]
        .into_iter()
        .map(|n| (n, false, plain))
        .chain([(129, true, plain), (257, true, plain), (129, true, mesh), (257, false, mesh)])
        .collect();
    let mut frames: Vec<Vec<(Drawn, u32)>> = Vec::new();
    for (_, walk, helpers) in &configs {
        let mut core = rig.core();
        core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: models.clone(), ..Default::default() })).unwrap();
        core.set_helpers(helpers.clone());
        let f = core.fine.as_mut().unwrap();
        f.cover_walk = *walk;
        f.tile = 4.0;
        let mut out = Vec::new();
        for &(n, seam, look) in &cases {
            core.set_fine_instances(runs_list(n, seam), self::look(), None);
            // The first frame meets the keys (each brick's model settles), the second is compared.
            draw(&rig, &mut core, &scene, &beside, look);
            let d = draw(&rig, &mut core, &scene, &view, look);
            assert!(!cpu(&core).reused, "{n} instances: the compared frame is made");
            out.push((d, cpu(&core).cover_walked));
        }
        frames.push(out);
    }
    let (reference, rest) = frames.split_first().unwrap();
    for (c, (i, &(n, seam, look))) in reference.iter().zip(cases.iter().enumerate()) {
        let mesh = matches!(look.primary, Primary::Mesh { .. });
        assert_eq!(c.1, 0, "{n} instances: the walk one by one takes no brick by the cover walk");
        if n >= 127 {
            assert!(c.0.stats.instances > 0 && c.0.stats.entries > 0, "{n} instances: some drawn: {:?}", c.0.stats);
        }
        for ((name, _, _), got) in configs[1..].iter().zip(rest) {
            let (d, walked) = &got[i];
            if n >= 128 {
                assert!(*walked > 64, "{n} instances (seam {seam}, mesh {mesh}), {name}: bricks take the cover walk ({walked})");
            }
            same(d, &c.0, &format!("{n} instances (seam {seam}, mesh {mesh}), {name}, against the walk one by one"));
        }
    }
    assert!(reference.iter().any(|(d, _)| d.stats.passed > 0), "the view passes some tiles over");
    assert!(reference.iter().zip(&cases).any(|((d, _), &(n, _, _))| d.stats.instances > 0 && (d.stats.instances as usize) < n),
        "the view draws some bricks and leaves some out");
    rig.no_errors();
}

/// **Under the cap, the entries kept are those of the brick copies nearest the eye, on the
/// calling thread or on helpers, and each kept entry is its own brick's.** A single-level,
/// one-cell model (always shown far away), bricks packed in x 12..28 and z 4..20 on three
/// heights, seen straight down by a parallel camera 130 voxels across: every brick is in view
/// on laps -1, 0 and +1 along x and on no other, so the candidates are the bricks' three copies
/// (checked against the pass's own count). The count is sized from the pass's cap so the
/// candidates are about twice it. Worked here from the places alone: the entries must number
/// the cap, every copy clearly nearer than the cap's farthest must be kept and none clearly
/// farther (a hair either side of it is a tie the rule settles by arrival); each kept entry must
/// stand at a copy's place with that brick's `still`, one level, and no copy twice. The cover
/// walk off, on with no helpers and on with three must draw the same. Rejects a keep by list
/// position, a lazy entry made from another candidate's instance or lap, and a choice that
/// differs between the serial and parallel walks.
#[test]
fn under_the_cap_the_nearest_copies_are_kept_on_any_helpers() {
    let Some(mut rig) = rig() else { return };
    let cap = max_entries();
    assert!(!rig.r.params().wrap_z, "the fixture's copies assume a world that wraps along x alone");
    let scene = Scene::empty().floor();
    rig.load(&scene);
    // Half a voxel is the coarse band. A one-voxel model would require
    // the opt-in far band and never submit a candidate in this scene.
    let one = model(1, 0.5, 1, [0.4, 0.9, 0.4]);
    let centre = one.centre;
    // About twice the cap in copies (three a brick).
    let n = (2 * cap).div_ceil(3);
    // Keep the same footprint as the cap grows. Power-of-two spacing makes
    // the coordinates exact even after the lap translation.
    let side = (n.div_ceil(3) - 1).isqrt() + 1;
    let step = 16.0 / side.next_power_of_two() as f32;
    let mut list = Vec::with_capacity(n);
    'fill: for y in 0..3 {
        for zi in 0..side {
            for xi in 0..side {
                if list.len() == n {
                    break 'fill;
                }
                let k = list.len() as u64;
                let pos = [12.0 + step * xi as f32, G + y as f32, 4.0 + step * zi as f32];
                list.push(FineInstance { key: 10_000 + k, model: 0, place: FinePlace::Meadow { pos, layered: true, still: k % 3 == 0 } });
            }
        }
    }
    assert_eq!(list.len(), n, "the fixture's slots hold the bricks");
    let view = CoreCamera::orthographic([20.0, G, 12.0], 0.0, PITCH_MAX, 130.0 * PIC.1 as f32 / PIC.0 as f32).view(PIC);
    let w = W as f32;
    // Every copy: (squared distance of its sphere's centre from the eye, its place, still).
    let eye = view.eye.map(f64::from);
    let mut copies: Vec<(f64, [f32; 3], bool)> = Vec::new();
    for inst in &list {
        let FinePlace::Meadow { pos, still, .. } = inst.place else { unreachable!() };
        for lap in [-1.0f32, 0.0, 1.0] {
            let at = [pos[0] + lap * w, pos[1], pos[2]];
            let d: f64 = (0..3).map(|k| (f64::from(at[k] + centre[k]) - eye[k]).powi(2)).sum();
            copies.push((d, at, still));
        }
    }
    let mut dists: Vec<f64> = copies.iter().map(|c| c.0).collect();
    dists.sort_by(f64::total_cmp);
    let edge = dists[cap - 1];
    // f32 sums of squares of a few hundred: a relative hair either side of the edge is a tie.
    let tol = edge * 1e-5;
    let by_place: HashMap<[u32; 3], (f64, bool)> = copies.iter().map(|&(d, at, still)| (at.map(f32::to_bits), (d, still))).collect();
    assert_eq!(by_place.len(), copies.len(), "every copy stands at its own place");

    let mut runs = Vec::new();
    for (name, walk, helpers) in [("one by one", false, None), ("no helpers", true, None), ("three helpers", true, pool(3))] {
        let mut core = rig.core();
        core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: vec![one.clone()], ..Default::default() })).unwrap();
        core.set_helpers(helpers);
        core.fine.as_mut().unwrap().cover_walk = walk;
        core.set_fine_instances(list.clone(), look(), None);
        draw(&rig, &mut core, &scene, &view, CoreLook::default());
        let d = draw(&rig, &mut core, &scene, &view, CoreLook::default());
        if walk && n >= 128 {
            assert!(cpu(&core).cover_walked as usize > n / 2, "{name}: the bricks take the cover walk");
        }
        assert_eq!(d.stats.candidates as usize, copies.len(), "{name}: the candidates are the bricks' three copies (the fixture's premise)");
        assert_eq!(d.stats.entries as usize, cap, "{name}: the cap binds and is filled");
        let mut seen = std::collections::HashSet::new();
        let mut farthest = 0f64;
        for (e, bytes) in d.entries.chunks_exact(ENTRY).enumerate() {
            let word = |i: usize| u32::from_le_bytes(bytes[4 * i..4 * i + 4].try_into().unwrap());
            let at = [word(0), word(1), word(2)];
            let Some(&(dist, still)) = by_place.get(&at) else {
                panic!("{name}: entry {e} stands at {:?}, no brick copy's place", at.map(f32::from_bits))
            };
            assert!(seen.insert(at), "{name}: entry {e} repeats a copy");
            assert_eq!(f32::from_bits(word(3)), 0.5, "{name}: entry {e}'s level is the model's one level");
            assert_eq!(f32::from_bits(word(21)), f32::from(u8::from(still)), "{name}: entry {e} carries its own brick's still");
            assert_eq!(word(24) as i32, -1, "{name}: entry {e} follows no bones");
            farthest = farthest.max(dist);
        }
        assert!(farthest <= edge + tol, "{name}: a kept copy ({farthest}) is farther than the cap's farthest ({edge})");
        let missed = copies.iter().filter(|c| c.0 < edge - tol && !seen.contains(&c.1.map(f32::to_bits))).count();
        assert_eq!(missed, 0, "{name}: copies clearly nearer than the cap's farthest were left out");
        runs.push((name, d));
    }
    for (name, d) in &runs[1..] {
        same(d, &runs[0].1, &format!("under the cap, {name}, against the walk one by one"));
    }
    rig.no_errors();
}

/// Check every byte of the device ranges behind the frame's logical entries:
/// the ordinary entries, the camera's references and the resident patches.
fn check_device_entries(rig: &Rig, core: &RenderCore, what: &str) {
    let ranges = core.fine.as_ref().unwrap().entries_on_device();
    let bytes = ranges.iter().map(|r| r.2.len() as u64).sum::<u64>();
    let staging = rig.gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("move-indep entries readback"),
        size: bytes,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = rig.gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
    let mut at = 0;
    for (buf, offset, expected) in ranges {
        if !expected.is_empty() {
            encoder.copy_buffer_to_buffer(buf, offset, &staging, at, expected.len() as u64);
            at += expected.len() as u64;
        }
    }
    map_read(&rig.gpu, encoder, &staging, |b| {
        let mut from = 0;
        for (i, (_, _, expected)) in ranges.iter().enumerate() {
            let to = from + expected.len();
            assert!(&b[from..to] == *expected, "{what}: range {i} on the device differs from the frame");
            from = to;
        }
    });
}

/// **After each frame the device's entries are the frame's whole list, and that list is a
/// fresh pass's**: the first entry changed, the last changed, two bricks trading places in the
/// list, the list cut shorter, grown past every length it had, a still frame, and the camera
/// moving. Two single-level models (model 0's entries first, model 1's last), bricks in view,
/// one pass on two helpers. The device's buffer is read back after each frame. Rejects a span
/// that misses the first or last entry, a shrink whose old tail is still counted, a grow whose
/// new tail never went up, and a held list that is not what the device holds.
#[test]
fn the_device_holds_a_whole_uploads_entries_after_every_partial_upload() {
    let Some(mut rig) = rig() else { return };
    let scene = Scene::empty().floor();
    rig.load(&scene);
    // Both at the coarse cover band's half voxel: a layered level of a whole voxel or more is
    // the far level (FAR-LOOKS), drawn only with `cover_far_px` on, so it would draw nothing here.
    let models = vec![model(2, 0.5, 1, [0.9, 0.4, 0.3]), model(5, 0.5, 1, [0.3, 0.5, 0.9])];
    let mut list: Vec<FineInstance> =
        (0..48).map(|i| brick(7000 + i, (i % 2) as usize, 8.0 + (i % 8) as f32 * 3.0, 4.0 + (i / 8) as f32 * 3.0, i % 4 == 0)).collect();
    let view = perspective([18.0, G, 11.0], 25.0, 36.0);
    let moved = perspective([16.0, G, 9.0], 70.0, 30.0);
    let plain = CoreLook::default();
    let tile = 8.0;
    let mut core = rig.core();
    core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: models.clone(), ..Default::default() })).unwrap();
    core.set_helpers(pool(2));
    core.fine.as_mut().unwrap().tile = tile;
    core.set_fine_instances(list.clone(), look(), None);
    let check = |core: &mut RenderCore, list: &[FineInstance], view: &CoreView, what: &str| -> Drawn {
        let d = draw(&rig, core, &scene, view, plain);
        let count = d.entries.len() / ENTRY;
        assert!(count > 0, "{what}: the fixture draws entries");
        assert_eq!(count, d.stats.entries as usize, "{what}: the logical list has every entry");
        check_device_entries(&rig, core, what);
        same_as_fresh(&d, &fresh(&rig, &scene, &models, list, tile, view, plain), &format!("{what} against a fresh pass"));
        d
    };
    let first = check(&mut core, &list, &view, "the first frame");
    let settled = check(&mut core, &list, &view, "the bricks settled");
    let [(_, _, full), (_, _, candles), (_, _, refs), (_, _, levels)] = core.fine.as_ref().unwrap().entries_on_device();
    assert!(full.is_empty(), "settled cover alone needs no full entry");
    assert!(candles.is_empty(), "settled cover alone needs no plant dimming");
    assert!(!levels.is_empty(), "the patches are resident");
    assert_eq!(refs.len(), 32 + 16 * settled.stats.entries as usize, "frame header and one compact reference per copy");
    let mut last = first.entries.clone();
    let mut longest = last.len();
    let move_brick = |list: &mut Vec<FineInstance>, n: usize, dx: f32| {
        if let FinePlace::Meadow { pos, layered, still } = list[n].place {
            list[n].place = FinePlace::Meadow { pos: [pos[0] + dx, pos[1], pos[2] + 0.5], layered, still };
        }
    };

    // The first entry: model 0's first brick in the list.
    move_brick(&mut list, 0, 0.75);
    core.set_fine_instances(list.clone(), look(), None);
    let d = check(&mut core, &list, &view, "the first brick moved");
    assert!(d.entries[..ENTRY] != last[..ENTRY], "the fixture changed the first entry");
    last = d.entries;

    // The last entry: model 1's last brick in the list.
    let n = list.iter().rposition(|i| i.model == 1).unwrap();
    move_brick(&mut list, n, -0.75);
    core.set_fine_instances(list.clone(), look(), None);
    let d = check(&mut core, &list, &view, "the last brick moved");
    assert_eq!(d.entries.len(), last.len());
    assert!(d.entries[last.len() - ENTRY..] != last[last.len() - ENTRY..], "the fixture changed the last entry");
    last = d.entries;

    // Two bricks of one model trade places in the list (their entries trade places).
    list.swap(2, 20);
    core.set_fine_instances(list.clone(), look(), None);
    let d = check(&mut core, &list, &view, "two bricks traded places");
    assert!(d.entries != last, "the fixture's trade shows in the entries");
    last = d.entries;

    // Shorter: the list cut.
    list.truncate(30);
    core.set_fine_instances(list.clone(), look(), None);
    let d = check(&mut core, &list, &view, "the list cut shorter");
    assert!(d.entries.len() < last.len(), "the fixture's cut drops entries");
    check(&mut core, &list, &view, "the cut list settled");

    // Longer than ever: new bricks past the old length.
    for i in 0..40u64 {
        list.push(brick(8000 + i, (i % 2) as usize, 7.0 + (i % 10) as f32 * 2.5, 2.5 + (i / 10) as f32 * 4.0, i % 3 == 0));
    }
    core.set_fine_instances(list.clone(), look(), None);
    let d = check(&mut core, &list, &view, "the list grown past its old length");
    assert!(d.entries.len() > longest, "the fixture's grown list is longer than any before");
    longest = d.entries.len();
    let d = check(&mut core, &list, &view, "the grown list settled");
    assert_eq!(d.entries.len(), longest);

    // Still: the frame kept (the device untouched), then the camera moves.
    check(&mut core, &list, &view, "a still frame");
    check(&mut core, &list, &moved, "the camera moved");
    check(&mut core, &list, &view, "the camera back");
    rig.no_errors();
}

/// A tree keeps its history through a turn and a list reorder. Compare both walks
/// before rasterisation, including the coarse copies suppressed and the sun entries.
#[test]
fn grown_plants_keep_their_copies_and_fades_on_helpers() {
    use crate::wgpu_backend::render_core::fine::PlantMorph;

    let Some(mut rig) = rig() else { return };
    rig.load(&Scene::empty().floor());
    let mut sky = crate::weather::noon(&rig.r.params());
    sky.sun = [0.8, 0.6, 0.0];
    rig.r.force_look_for_test(sky);
    let mut serial = rig.core();
    let mut threaded = rig.core();
    for core in [&mut serial, &mut threaded] {
        core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: field_models(), ..Default::default() })).unwrap();
        core.set_fine_shadows(true);
        core.set_fine_shadow_plants(true);
    }
    threaded.set_helpers(pool(3));
    let lod = LodLook { target_px: 3.0, hysteresis: 0.25, fade_s: 1.0 };
    let mut compare = |list: &[FineInstance], view: &CoreView, time: f64, what: &str| {
        let prepare = |core: &mut RenderCore| {
            core.set_fine_clock(time);
            core.set_fine_instances(list.to_vec(), lod, None);
            let f = core.fine.as_mut().unwrap();
            let frame = f.prepare(&rig.gpu, &rig.r, view, view, PIC, PIC, None, None, None).unwrap();
            assert!(!f.cpu.reused, "{what}: must walk the scene");
            frame.hidden_plants
        };
        let expected = prepare(&mut serial);
        let hidden = prepare(&mut threaded);
        let (a, b) = (serial.fine.as_ref().unwrap(), threaded.fine.as_ref().unwrap());
        assert_eq!(a.stats, b.stats, "{what}");
        assert_eq!(a.picks.len(), b.picks.len(), "{what}");
        for (i, (want, got)) in a.picks.iter().zip(&b.picks).enumerate() {
            assert_eq!(want, got, "{what}: pick {i}");
        }
        assert_eq!(expected, hidden, "{what}: coarse copies");
        assert!(a.entry_bytes() == b.entry_bytes(), "{what}: camera or sun entries differ");
        (b.picks.clone(), hidden, b.stats, b.cpu)
    };
    let tree = |slot: u32, x, z| FineInstance {
        key: u64::from(slot), model: 1,
        place: FinePlace::Grown {
            root: [x, G, z], quarter: (slot % 4) as u8,
            // Detached stands can cast into the picture from outside it.
            plant: (slot < 2 || slot % 5 != 0).then_some(slot),
            exponent: 1.0, top: 1.0, morph: PlantMorph::standing(0, [0; 4]),
        },
    };
    // More than eight runs before the first meadow patch. Leave a hole for
    // an ordinary model between trees so draw indices cannot be compacted.
    let mut list = vec![tree(0, W as f32 - 1.0, 12.0), tree(1, 0.0, 12.0)];
    list.extend((2..1200).map(|i| tree(i, (i % W) as f32, (i / W) as f32 * 0.75)));
    list.insert(127, FineInstance { key: 2000, model: 0, place: FinePlace::Free { pos: [1.0, G, 11.0], heading: 0.2 } });
    let prefix = list.len();
    list.extend(runs_list(257, false));
    let view = |x, yaw, across| CoreCamera::framing([x, G, 12.5], yaw, PITCH_MAX, 35.0, across, PIC).view(PIC);
    let wide = view(W as f32 - 1.5, 0.0, 48.0);
    let (picks, hidden, _, _) = compare(&list, &wide, 0.0, "wide");
    assert_eq!(picks.iter().find(|p| p.key == 0).unwrap().level, 1);
    assert_eq!(hidden.iter().find(|p| p.slot == 0).unwrap().at, Some([W as f32 - 0.5, 12.5]));

    if let FinePlace::Grown { morph, .. } = &mut list[0].place {
        morph.count = 2;
        morph.thins = true;
        morph.states[0].weight = 0.5;
        morph.states[1] = morph.states[0];
        morph.states[1].fill = [1 << 23; 4];
        morph.states[1].since = 0.25;
    }
    if let FinePlace::Grown { morph, .. } = &mut list[1].place {
        morph.handover = 0.5;
    }
    list[..prefix].reverse();
    let close = view(1.5, 0.0, 12.0);
    let (picks, hidden, stats, cpu) = compare(&list, &close, 1.0, "cross the seam");
    assert_eq!(picks.iter().find(|p| p.key == 0).unwrap().level, 0);
    assert_eq!(hidden.iter().find(|p| p.slot == 0).unwrap().at, Some([-0.5, 12.5]));
    assert!(picks.iter().any(|p| p.key == 1) && !hidden.iter().any(|p| p.slot == 1), "partial handover keeps coarse cells");
    assert!(cpu.plant_growth > 0 && cpu.plant_handover > 0 && cpu.cover_walked > 0);
    let trees = picks.iter().filter(|p| p.key < 1200).count();
    assert!(stats.casters as usize > trees + 1, "more casters than visible trees and the free model");
    let (picks, _, stats, _) = compare(&list, &view(1.5, 25.0, 12.0), 1.5, "turn mid-fade");
    let trees = picks.iter().filter(|p| p.key < 1200).count();
    assert!(stats.fading > 0 && stats.plant_entries as usize > trees, "both levels draw during a fade");

    // Same new key, different slots. The first holds lap -1 for the second:
    // 21 units across instead of 19, well inside the hold band.
    list[0] = tree(1201, W as f32 - 1.0, 12.0);
    list[1] = tree(1202, 20.0, 12.0);
    list[1].key = list[0].key;
    let across = view(1.5, 0.0, 48.0);
    let (_, hidden, _, _) = compare(&list, &across, 3.0, "shared history");
    assert_eq!(hidden.iter().find(|p| p.slot == 1202).unwrap().at, Some([-19.5, 12.5]));

    // Distance sorting moves the second tree first. Missing models cost no
    // picks, so the tree beyond the projected prefix must still draw.
    let mut past = vec![tree(1301, 7.0, 12.0), tree(1302, 1.0, 12.0)];
    past.extend((1..max_entries()).map(|i| FineInstance {
        key: 10_000 + i as u64, model: 3,
        place: FinePlace::Plant { root: [3.0, G, 12.0], quarter: 0, plant: None, exponent: 1.0, top: 1.0 },
    }));
    let (picks, _, _, _) = compare(&past, &across, 4.0, "past the projection prefix");
    assert_eq!(picks.iter().map(|p| p.key).collect::<Vec<_>>(), [1302, 1301]);
    check_device_entries(&rig, &threaded, "past the projection prefix");
    rig.no_errors();
}
