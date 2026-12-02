//! MODELS-WORLD-TESTS: an independent pass over the colony's buildings as fine models, on the
//! implementer's presenter harness ([`Scene`]). Expectations come from the package's brief, not
//! from the implementation's output: a building draws its own subject's candidate where it
//! stands, across the world's wrap; a rack's or latrine's own timber leaves the picture while
//! its model draws and comes back whenever the model does not (not built, missing candidate,
//! models off, building gone), never touching the terrain feed; a candidate chosen before the
//! world is installed is the one drawn; models that finish loading after the first frame
//! appear on a still camera over a paused world; turning the animals' fine drawing on or off
//! leaves a drawn building as it was. The models are small boxes written here, so no
//! candidate's look is pinned: the checks are "changed or not", exact equality of settled
//! pictures of the same state, and which colour a footprint leans to.
use super::*;
use crate::voxel::FineConfig;
use crate::voxel::buildings::Subject;

/// A models folder: the store's two candidates (red, green), the rack's (a blue one-cell box,
/// and one listed whose file is missing).
fn library(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("models-world-indep-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    write_box(&dir.join("store-tech-a.fvx"), "red", [2, 2, 2]);
    write_box(&dir.join("store-wood-a.fvx"), "green", [2, 2, 2]);
    write_box(&dir.join("rack-tech-a.fvx"), "blue", [1, 1, 1]);
    std::fs::write(
        dir.join("palette.json"),
        r##"{"red": {"srgb": "#FF2020", "glows": false}, "green": {"srgb": "#20FF20", "glows": false}, "blue": {"srgb": "#2020FF", "glows": false}}"##,
    )
    .unwrap();
    std::fs::write(
        dir.join("info.json"),
        r#"{"models": [{"name": "store-tech-a", "subject": "store"}, {"name": "store-wood-a", "subject": "store"},
            {"name": "rack-tech-a", "subject": "rack"}, {"name": "rack-gone", "subject": "rack"}]}"#,
    )
    .unwrap();
    dir
}

fn top_down(x: f32) -> CoreCamera {
    CoreCamera::orthographic([x, 2.0, 6.0], 0.0, 90.0, 11.0)
}

/// The rack: its origin is the floor face at (10, 0, 4), its model the blue box over it, its
/// own timber a column of two cells beside it at x 11 (a stand-in for the sim's rack cells).
const RACK_ORIGIN: [u32; 3] = [10, 0, 4];
const TIMBER: [[u32; 3]; 2] = [[11, 1, 4], [11, 2, 4]];

fn rack(built: bool) -> StandingMark {
    StandingMark { id: 9, kind: StandingKind::HuntersRack, origin: RACK_ORIGIN, built, cells: TIMBER.to_vec() }
}

fn timber_world(world: &mut World) {
    for [x, y, z] in TIMBER {
        world.apply(Command::SetMaterial { x: i64::from(x), y, z, material: Material::TimberWall });
    }
}

/// Inside the screen box of world points `lo..hi`: the share of pixels that differ between
/// `before` and `after`, and how many of those lean clearly to red, green and blue.
fn lean(scene: &Scene, before: &[u8], after: &[u8], lo: [f32; 3], hi: [f32; 3]) -> (f32, [usize; 3]) {
    let view = scene.cam.view(SIZE);
    let a = view.project(lo, SIZE).expect("lo in view");
    let b = view.project(hi, SIZE).expect("hi in view");
    let range = |i: usize| (a[i].min(b[i]).ceil() as u32)..(a[i].max(b[i]).floor() as u32);
    let (mut n, mut changed, mut leans) = (0, 0, [0usize; 3]);
    for y in range(1) {
        for x in range(0) {
            let i = (4 * (y * SIZE.0 + x)) as usize;
            n += 1;
            if before[i..i + 3] != after[i..i + 3] {
                changed += 1;
                let p = &after[i..i + 3];
                for c in 0..3 {
                    if (0..3).filter(|&o| o != c).all(|o| p[c] > p[o].saturating_add(20)) {
                        leans[c] += 1;
                    }
                }
            }
        }
    }
    assert!(n > 0, "an empty footprint {lo:?}..{hi:?}");
    (changed as f32 / n as f32, leans)
}

/// A frame only if the presenter would draw one now (the app's way: nothing forced).
fn frame_if_due(scene: &Scene) -> Option<Vec<u8>> {
    let shared = &scene.host.shared;
    shared.controls.lock().unwrap().free.as_mut().unwrap().last = Some(Instant::now() - Duration::from_secs(1));
    let mut state = shared.sink.lock().unwrap();
    let state = state.as_mut().unwrap();
    shared.apply_particles(&mut state.sink);
    let mut frames = Vec::new();
    shared.present_free(state, &mut frames).expect("present frame");
    let errors = state.sink.gpu.take_errors();
    assert!(errors.is_empty(), "GPU validation errors: {errors:?}");
    frames.pop().map(|f| f.rgba)
}

/// Whether this process still runs the sink's model loader thread ("building models").
fn loader_running() -> bool {
    std::fs::read_dir("/proc/self/task").expect("linux /proc").filter_map(|t| t.ok()).any(|t| {
        std::fs::read_to_string(t.path().join("comm")).is_ok_and(|c| c.trim_end() == "building models")
    })
}

#[test]
fn a_racks_timber_leaves_the_picture_under_its_own_candidate_and_comes_back_whenever_its_model_does_not_draw() {
    let Some(mut scene) = Scene::with(library("timber"), timber_world, top_down(8.0), |_| {}, true) else { return };
    // The app's primary (the meshes, which leave the hidden cells out); the harness's default
    // is the ray reference.
    scene.host.set_antialiasing(cubarium_voxel::registry::Antialiasing::FourSamples);
    let timber_box = ([11.25, 3.0, 4.25], [11.75, 3.0, 4.75]);
    let model_box = ([10.25, 2.0, 4.25], [10.75, 2.0, 4.75]);
    let today = scene.settled();
    let feed = scene.terrain_uploads();
    assert!(feed.0.0 > 0, "the fixture never uploaded terrain");

    scene.publish(1, vec![rack(false)]);
    assert_eq!(difference(&today, &scene.settled()), 0, "a rack not built yet keeps today's picture, timber and all");

    scene.publish(2, vec![rack(true)]);
    let drawn = scene.settled();
    let (covered, leans) = lean(&scene, &today, &drawn, model_box.0, model_box.1);
    assert!(covered > 0.9 && leans[2] > 0, "the rack draws its model where it stands ({covered}, {leans:?})");
    assert_eq!((leans[0], leans[1]), (0, 0), "the rack drew another subject's candidate ({leans:?})");
    assert_eq!(scene.terrain_uploads(), feed, "drawing the rack (and hiding its timber) touched the terrain feed");
    let (gone, _) = lean(&scene, &today, &drawn, timber_box.0, timber_box.1);
    assert!(gone > 0.9, "the rack's own timber still shows beside its model in the app's view ({gone} of its pixels changed)");

    // Another subject's switch leaves the rack exactly as it was.
    scene.host.set_building_model("store", "store-wood-a").unwrap();
    assert_eq!(difference(&drawn, &scene.settled()), 0, "switching the store's candidate changed the rack");

    // A candidate with no file: today's picture, timber back; its own again: the model again.
    scene.host.set_building_model("rack", "rack-gone").unwrap();
    assert_eq!(difference(&today, &scene.settled()), 0, "a rack without its model keeps today's picture, timber and all");
    scene.host.set_building_model("rack", "rack-tech-a").unwrap();
    assert_eq!(difference(&drawn, &scene.settled()), 0, "the rack's candidate back did not give the same picture");

    // The models off and on.
    scene.host.set_buildings_enabled(false);
    assert_eq!(difference(&today, &scene.settled()), 0, "with the models off the timber is not back as it was");
    scene.host.set_buildings_enabled(true);
    assert_eq!(difference(&drawn, &scene.settled()), 0, "the models on again did not give the same picture");

    // The building goes: its timber shows again.
    scene.publish(3, Vec::new());
    assert_eq!(difference(&today, &scene.settled()), 0, "the rack gone, its timber is not back as it was");
    assert_eq!(scene.terrain_uploads(), feed, "hiding and showing the timber touched the terrain feed");
}

#[test]
fn a_building_across_the_worlds_wrap_draws_on_both_sides_of_it() {
    // The store's 2 x 2 model from x 15 runs over the world's edge (16 wide) to x 17, which
    // is x 1. The camera looks at x 2, so the store's own column shows only as the lap at -1.
    let Some(mut scene) = Scene::with(library("wrap"), |_| {}, top_down(2.0), |_| {}, true) else { return };
    let empty = scene.settled();
    scene.publish(1, vec![StandingMark { id: 3, kind: StandingKind::Store, origin: [15, 0, 4], built: true, cells: Vec::new() }]);
    let full = scene.settled();
    for (side, lo, hi) in [("x 15 (seen as -1)", [-0.75, 3.0, 4.5], [-0.25, 3.0, 5.5]), ("x 16 (which is x 0)", [0.25, 3.0, 4.5], [0.75, 3.0, 5.5])] {
        let (share, leans) = lean(&scene, &empty, &full, lo, hi);
        assert!(share > 0.9 && leans[0] > 0, "{side}: the store's model is missing across the wrap ({share}, {leans:?})");
    }
    let (away, _) = lean(&scene, &empty, &full, [4.5, 1.0, 4.5], [6.5, 1.0, 5.5]);
    assert_eq!(away, 0.0, "pixels changed past the model's far side");
}

#[test]
fn a_candidate_chosen_before_the_world_is_installed_is_the_one_drawn() {
    let chosen = |host: &mut Hosted| host.set_building_model("store", "store-wood-a").expect("a store candidate is taken before any world");
    let Some(mut scene) = Scene::with(library("early"), |_| {}, top_down(8.0), chosen, true) else { return };
    assert_eq!(scene.host.building_model("store"), "store-wood-a");
    let empty = scene.settled();
    scene.publish(1, vec![StandingMark { id: 7, kind: StandingKind::Store, origin: STORE, built: true, cells: Vec::new() }]);
    let (share, leans) = lean(&scene, &empty, &scene.settled(), LO, HI);
    assert!(share > 0.9 && leans[1] > 0, "the store draws the candidate chosen before the world ({share}, {leans:?})");
    assert_eq!(leans[0], 0, "the store drew the config's candidate, not the one chosen ({leans:?})");
    let refused = scene.host.set_building_model("hut", "store-wood-a").expect_err("an unknown subject is refused");
    assert!(refused.contains("hut"), "the refusal names what it refused: {refused}");
}

#[test]
fn models_that_finish_loading_after_the_first_frame_appear_on_a_still_camera_over_a_paused_world() {
    // The app never waits for the models: a saved camp opened paused has its buildings
    // published before the first frame, and the camera does not move.
    let Some(mut scene) = Scene::with(library("late"), |_| {}, top_down(8.0), |_| {}, false) else { return };
    scene.publish(1, vec![StandingMark { id: 7, kind: StandingKind::Store, origin: STORE, built: true, cells: Vec::new() }]);
    let first = scene.picture();
    let limit = Instant::now() + Duration::from_secs(30);
    while loader_running() {
        assert!(Instant::now() < limit, "the building models' loader thread did not finish in 30 s");
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut last = None;
    for _ in 0..6 {
        scene.wait(1.0);
        if let Some(f) = frame_if_due(&scene) {
            last = Some(f);
        }
    }
    let delivered = last.is_some();
    let shown = last.unwrap_or(first.clone());
    let (share, leans) = lean(&scene, &first, &shown, LO, HI);
    let taken = scene.host.shared.sink.lock().unwrap().as_ref().unwrap().sink.buildings_library().0.is_some();
    assert!(
        share > 0.9 && leans[0] > 0,
        "the models loaded, but a still camera on a paused world never shows the store \
         ({share}, {leans:?}; a frame delivered since: {delivered}; the sink took the models: {taken})"
    );
}

#[test]
fn turning_the_animals_fine_drawing_on_or_off_leaves_a_drawn_building_as_it_was() {
    // The animals' models come first in the fine pass; the buildings' indices move behind them.
    let animals = crate::manifest_dir().join("../../art/gen/runs/fine-voxel-2026-10-23/models");
    if !animals.join("frondgrazer.fvx").exists() || !animals.join("bloomcrown.fvx").exists() {
        eprintln!("skipped: no fine animal models in {} (copy or link them there)", animals.display());
        return;
    }
    let off = |host: &mut Hosted| {
        let shared = Arc::get_mut(&mut host.shared).unwrap();
        shared.cfg.render.fine = FineConfig { enabled: false, models_dir: animals.clone(), rigs: Default::default(), ..FineConfig::default() };
    };
    let Some(mut scene) = Scene::with(library("animals"), |_| {}, top_down(8.0), off, true) else { return };
    let empty = scene.settled();
    scene.publish(1, vec![StandingMark { id: 7, kind: StandingKind::Store, origin: STORE, built: true, cells: Vec::new() }]);
    let drawn = scene.settled();
    let (share, leans) = lean(&scene, &empty, &drawn, LO, HI);
    assert!(share > 0.9 && leans[0] > 0, "the fixture's store draws ({share}, {leans:?})");
    scene.host.set_fine_enabled(true);
    let at_once = scene.picture();
    {
        let state = scene.host.shared.sink.lock().unwrap();
        let models = state.as_ref().unwrap().sink.fine_stats();
        assert!(models.is_some(), "the fine pass is on");
    }
    assert_eq!(difference(&drawn, &at_once), 0, "the animals' models arriving made the store pop, fade or change model");
    assert_eq!(difference(&drawn, &scene.settled()), 0, "with the animals' models in, the store is not as it was");
    scene.host.set_fine_enabled(false);
    assert_eq!(difference(&drawn, &scene.picture()), 0, "the animals' fine drawing off changed the store at once");
    assert_eq!(difference(&drawn, &scene.settled()), 0, "the animals' fine drawing off: the store is not as it was");
}

// --- without a GPU -----------------------------------------------------------------------

#[test]
fn render_buildings_round_trip_through_the_config() {
    let dir = std::env::temp_dir().join(format!("models-world-indep-config-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("buildings.toml");
    std::fs::write(&file, "[render.buildings]\nenabled = false\nstore = \"store-wood-a\"\nease_s = 0.25\n").unwrap();
    let cfg = crate::voxel::load_config(&file).expect("a [render.buildings] table loads");
    let b = &cfg.render.buildings;
    assert!(!b.enabled);
    assert_eq!(b.candidate(Subject::Store), "store-wood-a");
    assert_eq!(b.ease_s, 0.25);
    let default = BuildingsConfig::default();
    for s in [Subject::Workbench, Subject::Rack, Subject::Latrine, Subject::Beacon] {
        assert_eq!(b.candidate(s), default.candidate(s), "{s:?}: a subject not named keeps its default");
    }
    // Written out and read back: the same settings.
    let text = toml::to_string(&cfg.render.buildings).expect("the settings write as TOML");
    std::fs::write(&file, format!("[render.buildings]\n{text}")).unwrap();
    assert_eq!(crate::voxel::load_config(&file).expect("written settings load").render.buildings, *b);
    // A misspelt key is refused, not ignored.
    std::fs::write(&file, "[render.buildings]\nstores = \"store-wood-a\"\n").unwrap();
    assert!(crate::voxel::load_config(&file).is_err(), "an unknown [render.buildings] key was taken");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_generated_candidates_load_and_every_default_names_one_of_its_subjects() {
    let root = crate::manifest_dir().join("../..");
    let shipped = crate::voxel::load_config(&root.join("config/desktop/terrarium.toml")).expect("the desktop config loads");
    let dir = root.join(&shipped.render.buildings.models_dir);
    if !dir.join("info.json").exists() {
        eprintln!("skipped: no generated building models in {} (scripts/make-building-models.sh)", dir.display());
        return;
    }
    let lib = crate::voxel::buildings::load(&dir, 0.125).expect("the generated building models load");
    assert!(lib.failed.is_empty(), "candidates that did not load: {:?}", lib.failed);
    for s in Subject::ALL {
        let names = lib.names(s);
        assert!(!names.is_empty(), "{s:?} has no candidates");
        for n in &names {
            let i = lib.index(s, n).unwrap_or_else(|| panic!("{s:?} {n}: listed but not loaded"));
            // A building is a few cells to a few metres across (0.125 m cells): a wrong
            // voxel scale (16 or 1/16 times) falls far outside.
            let r = lib.models[i].radius;
            assert!(r > 1.0 && r < 40.0, "{s:?} {n}: radius {r} world cells");
        }
        for (what, cfg) in [("the code's default", &BuildingsConfig::default()), ("config/desktop/terrarium.toml", &shipped.render.buildings)] {
            let name = cfg.candidate(s);
            assert!(lib.index(s, name).is_some(), "{what}: {s:?} names {name:?}, not one of {names:?}");
        }
    }
}
