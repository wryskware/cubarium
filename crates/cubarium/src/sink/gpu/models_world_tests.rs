//! MODELS-WORLD (GPU): the colony's buildings as fine models, end to end through the hosted
//! presenter: the colony's published standing marks reach the fine pass and draw where the
//! building stands; a candidate switch changes the picture, eases through a mix, and switching
//! back returns it; a missing candidate leaves today's picture; none of it touches the terrain
//! feed. The models are small boxes written here (not `art/buildings/`), so nothing pins a
//! candidate's look; expectations are "changed or not" and hue, never pixel values.
use super::*;
use crate::voxel::Lighting;
use crate::voxel::buildings::BuildingsConfig;
use crate::voxel::figure::PlantDraw;
use crate::voxel::plan::PlanConfig;
use cubarium_gpu::wgpu_backend::render_core::Antialias;
use cubarium_voxel::{Command, Config, Material};
use cubarium_voxel_fauna::FaunaConfig;
use cubarium_voxel_flora::FloraConfig;
use cubarium_voxel_sim::colony::marks::{ColonyMarks, PublishedMarks, StandingKind, StandingMark};

const SIZE: (u32, u32) = (128, 96);
/// The store's floor face; its model stands on the air cell over it.
const STORE: [u32; 3] = [4, 0, 4];

/// An FVX1 file (`cubarium::voxel::fine::read_fvx`'s): static, 16 voxels a world voxel, one
/// material, a box `cells` world cells a side from the frame's origin.
fn write_box(path: &std::path::Path, material: &str, cells: [i32; 3]) {
    let mut b: Vec<u8> = b"FVX1".to_vec();
    b.push(0);
    b.extend_from_slice(&(0.125f32 / 16.0).to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.push(1);
    b.push(material.len() as u8);
    b.extend_from_slice(material.as_bytes());
    b.push(0); // no bones
    let n = cells.iter().map(|c| c * 16).product::<i32>() as u32;
    b.extend_from_slice(&n.to_le_bytes());
    for x in 0..cells[0] * 16 {
        for y in 0..cells[1] * 16 {
            for z in 0..cells[2] * 16 {
                for v in [x, y, z] {
                    b.extend_from_slice(&(v as i16).to_le_bytes());
                }
                b.extend_from_slice(&[0, 0, 0]);
            }
        }
    }
    std::fs::write(path, b).unwrap();
}

/// A models folder: two store candidates (a red box, a green box), a third listed whose file is
/// missing, and their palette and list.
fn models_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("models-world-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    write_box(&dir.join("store-tech-a.fvx"), "red", [2, 2, 2]);
    write_box(&dir.join("store-wood-a.fvx"), "green", [2, 3, 2]);
    std::fs::write(dir.join("palette.json"), r##"{"red": {"srgb": "#FF2020", "glows": false}, "green": {"srgb": "#20FF20", "glows": false}}"##).unwrap();
    std::fs::write(
        dir.join("info.json"),
        r#"{"models": [{"name": "store-tech-a", "subject": "store"}, {"name": "store-wood-a", "subject": "store"}, {"name": "store-gone-a", "subject": "store"}]}"#,
    )
    .unwrap();
    dir
}

struct Scene {
    host: crate::sink::gpu::voxel::hosted::hosted_frame_tests::TestHost,
    world: World,
    flora: Flora,
    fauna: Fauna,
    hook: LiveHook,
    cam: CoreCamera,
    clock: std::cell::Cell<Instant>,
}

impl Scene {
    fn new(tag: &str) -> Option<Scene> {
        Scene::with(models_dir(tag), |_| {}, CoreCamera::orthographic([8.0, 2.0, 6.0], 0.0, 90.0, 11.0), |_| {}, true)
    }

    /// MODELS-WORLD-TESTS: a scene over models folder `dir`, the soil floor edited by `edit`,
    /// seen by `cam`, `before` run on the presenter before its world is installed, and the
    /// install waiting for the building models to load (`wait`) or not (the app's way).
    fn with(dir: std::path::PathBuf, edit: impl FnOnce(&mut World), cam: CoreCamera, before: impl FnOnce(&mut Hosted), wait: bool) -> Option<Scene> {
        let gpu = match warm::shared_gpu() {
            Ok(gpu) => gpu,
            Err(error) => {
                eprintln!("skipped: no GPU device ({error:#})");
                return None;
            }
        };
        let info = gpu.adapter.get_info();
        eprintln!("models world GPU: {} ({:04x}:{:04x})", info.name, info.vendor, info.device);
        if std::env::var("MESA_VK_DEVICE_SELECT").as_deref() == Ok("10de:2b85!") {
            assert_eq!((info.vendor, info.device), (0x10de, 0x2b85));
        }
        // The desktop world's cell, which the models are made for (they scale by metres).
        let config = Config { width: 16, height: 8, depth: 12, voxel_m: 0.125, ..Config::default() };
        let mut world = World::empty(config);
        for x in 0..16 {
            for z in 0..12 {
                world.apply(Command::SetMaterial { x, y: 0, z, material: Material::Soil });
            }
        }
        edit(&mut world);
        let manifest = crate::manifest_dir();
        let mut host = crate::sink::gpu::voxel::hosted::hosted_frame_tests::TestHost::from(
            Hosted::new(HostedOptions {
                config: manifest.join("voxel.example.toml"),
                root: manifest.join("../.."),
                screen: SIZE,
                fps: 60.0,
                highlight_mix: 0.4,
            })
            .expect("hosted renderer"),
        );
        host.shared.shutdown();
        let shared = Arc::get_mut(&mut host.shared).expect("idle presenter joined");
        shared.quit.store(false, Ordering::SeqCst);
        shared.lane = PackLane::default();
        shared.cfg = VoxelConfig {
            textures: false,
            vine_tiles: false,
            lighting: Lighting::Lit,
            plan: PlanConfig { enabled: false, transition_seconds: 0.125, ..PlanConfig::default() },
            sim: cubarium_session::SimParams { world: world.config().clone(), ..Default::default() },
            ..VoxelConfig::default()
        };
        shared.cfg.figures.animals = AnimalDraw::Stamped;
        shared.cfg.figures.plants = PlantDraw::Stamped;
        shared.cfg.light.volumetric = false;
        shared.cfg.render.buildings = BuildingsConfig { models_dir: dir, ease_s: 0.6, ..BuildingsConfig::default() };
        shared.controls.get_mut().unwrap().plan = PlanView::new(&shared.cfg.plan);
        before(&mut host);
        let hook = LiveHook {
            shared: host.shared.clone(),
            proj: None,
            owed: false,
            copier: SnapshotCopier::new(host.shared.cfg.pack.pore_sweep),
            feed: super::super::feed::FieldFeed::new(super::super::feed::shared_pool()),
            generation: 0,
            fed: false,
            ran: false,
        };
        let mut scene = Scene {
            host,
            world,
            flora: Flora::new(FloraConfig::default()),
            fauna: Fauna::new(FaunaConfig::default()),
            hook,
            cam,
            clock: std::cell::Cell::new(Instant::now()),
        };
        scene.host.set_core_only(true);
        scene.host.free_set_sync(true);
        // The life passes on: the fine pass draws inside them.
        scene.host.free_set_look(CoreLook { aa: Antialias::None, life: true, haze: false, water: false, ..CoreLook::default() });
        scene.install_with(wait);
        Some(scene)
    }

    fn install_with(&mut self, wait: bool) {
        let shared = &self.host.shared;
        let cfg = &shared.cfg;
        let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, self.world.config()).expect("test projection");
        let mut sink = VoxelGpuSink::offscreen_with(cfg, proj, None, OffscreenOptions { pipelines: Pipelines::Still, sky: SkyBake::Never, sky_fade_s: 0.0 })
            .expect("offscreen sink");
        assert!(sink.stage_world(&self.world, &self.flora, &self.fauna), "stage test terrain");
        sink.set_presenter_clock(Some(self.clock.get()));
        if wait {
            assert!(sink.wait_buildings(Duration::from_secs(30)), "the test's building models load");
        }
        self.hook.generation = shared.install(sink, proj, true, shared.warm_progress.begin()).expect("install test world");
        let mut controls = shared.controls.lock().unwrap();
        let free = controls.free.as_mut().unwrap();
        free.rig = Some(FreeRig::new(self.cam));
        free.collide = Collide::Off;
    }

    /// The colony publishes `standing` (a paused period: no world to pack).
    fn publish(&mut self, version: u64, standing: Vec<StandingMark>) {
        self.fauna.ecs_mut().insert_resource(PublishedMarks(Arc::new(ColonyMarks { version, standing, ..ColonyMarks::default() })));
        self.hook.period(&self.world, &self.flora, &self.fauna, false, HookClock { tick: 0, stepped: 0, speed: 1.0, paused: true });
    }

    /// The frame clock moves on `s` seconds.
    fn wait(&self, s: f64) {
        self.clock.set(self.clock.get() + Duration::from_secs_f64(s));
        let mut state = self.host.shared.sink.lock().unwrap();
        state.as_mut().unwrap().sink.set_presenter_clock(Some(self.clock.get()));
    }

    fn picture(&self) -> Vec<u8> {
        let shared = &self.host.shared;
        shared.controls.lock().unwrap().free.as_mut().unwrap().last = Some(Instant::now() - Duration::from_secs(1));
        let mut state = shared.sink.lock().unwrap();
        let state = state.as_mut().unwrap();
        // The viewer's settings as `present` hands them on, then always a frame, even when
        // nothing in the presenter's own key moved.
        shared.apply_particles(&mut state.sink);
        state.free_drawn = None;
        let mut frames = Vec::new();
        shared.present_free(state, &mut frames).expect("present frame");
        assert_eq!(frames.len(), 1, "no frame delivered");
        let errors = state.sink.gpu.take_errors();
        assert!(errors.is_empty(), "GPU validation errors: {errors:?}");
        frames.pop().unwrap().rgba
    }

    /// A settled picture: fades run out.
    fn settled(&self) -> Vec<u8> {
        self.picture();
        self.wait(2.0);
        self.picture()
    }

    fn terrain_uploads(&self) -> ((u64, u64), u64) {
        let state = self.host.shared.sink.lock().unwrap();
        let renderer = &state.as_ref().unwrap().sink.renderer;
        (renderer.upload_totals(), renderer.content_version())
    }

    /// The pixels inside the screen box of world cells `lo..hi` (seen from above): the share
    /// that changed from `before` to `after`, and how many of those lean to `hue` (0 red, 1 green).
    fn footprint(&self, before: &[u8], after: &[u8], lo: [f32; 3], hi: [f32; 3], hue: usize) -> (f32, usize) {
        let view = self.cam.view(SIZE);
        let a = view.project(lo, SIZE).unwrap();
        let b = view.project(hi, SIZE).unwrap();
        let range = |i: usize| (a[i].min(b[i]).ceil() as u32)..(a[i].max(b[i]).floor() as u32);
        let (mut n, mut changed, mut leaning) = (0, 0, 0);
        for y in range(1) {
            for x in range(0) {
                let i = (4 * (y * SIZE.0 + x)) as usize;
                n += 1;
                if before[i..i + 3] != after[i..i + 3] {
                    changed += 1;
                    let p = &after[i..i + 3];
                    if p[hue] > p[1 - hue].saturating_add(20) && p[hue] > p[2].saturating_add(20) {
                        leaning += 1;
                    }
                }
            }
        }
        assert!(n > 0, "an empty footprint");
        (changed as f32 / n as f32, leaning)
    }
}

fn store(built: bool) -> StandingMark {
    StandingMark { id: 7, kind: StandingKind::Store, origin: STORE, built, cells: Vec::new() }
}

/// The model's box over the store's origin cell (2 x 2 cells), inset half a cell.
const LO: [f32; 3] = [4.5, 3.0, 4.5];
const HI: [f32; 3] = [5.5, 3.0, 5.5];

fn difference(a: &[u8], b: &[u8]) -> usize {
    a.chunks_exact(4).zip(b.chunks_exact(4)).filter(|(p, q)| p[..3] != q[..3]).count()
}

#[test]
fn a_published_building_eases_in_and_draws_its_model_where_it_stands() {
    let Some(mut scene) = Scene::new("draws") else { return };
    let empty = scene.settled();
    scene.publish(1, vec![store(false)]);
    assert_eq!(difference(&empty, &scene.settled()), 0, "a building not built yet keeps today's picture");
    scene.publish(2, vec![store(true)]);
    let first = scene.picture();
    assert_eq!(difference(&empty, &first), 0, "a building appears from nothing, not at once");
    scene.wait(0.3);
    let mid = scene.picture();
    scene.wait(2.0);
    let full = scene.picture();
    assert!(difference(&empty, &mid) > 0 && difference(&mid, &full) > 0, "the appearance eases through a mix");
    let (share, red) = scene.footprint(&empty, &full, LO, HI, 0);
    assert!(share > 0.9 && red > 0, "the model covers its footprint ({share}, {red} red pixels)");
    // Away from it the picture is today's.
    let (away, _) = scene.footprint(&empty, &full, [10.5, 1.0, 1.5], [12.5, 1.0, 3.5], 0);
    assert_eq!(away, 0.0, "pixels changed away from the building");
}

#[test]
fn switching_the_candidate_cross_fades_and_switching_back_returns_the_picture() {
    let Some(mut scene) = Scene::new("switch") else { return };
    scene.publish(1, vec![store(true)]);
    let red = scene.settled();
    scene.host.set_building_model("store", "store-wood-a").unwrap();
    assert_eq!(scene.host.building_model("store"), "store-wood-a");
    let start = scene.picture();
    scene.wait(0.2);
    let mid = scene.picture();
    scene.wait(2.0);
    let green = scene.picture();
    assert!(difference(&red, &green) > 0, "the switch changed nothing");
    assert!(difference(&mid, &red) > 0 && difference(&mid, &green) > 0, "the switch popped instead of easing");
    assert_eq!(difference(&start, &red), 0, "a switch starts from the old model whole");
    let (_, leaning) = scene.footprint(&red, &green, LO, HI, 1);
    assert!(leaning > 0, "the new candidate draws in its footprint");
    scene.host.set_building_model("store", "store-tech-a").unwrap();
    assert_eq!(difference(&red, &scene.settled()), 0, "switching back did not return the picture");
    assert!(scene.host.set_building_model("hut", "x").is_err(), "an unknown subject is refused");
}

#[test]
fn a_missing_candidate_leaves_todays_picture() {
    let Some(mut scene) = Scene::new("missing") else { return };
    let empty = scene.settled();
    scene.publish(1, vec![store(true)]);
    for gone in ["store-gone-a", "no-such-model"] {
        scene.host.set_building_model("store", gone).unwrap();
        assert_eq!(difference(&empty, &scene.settled()), 0, "{gone}: a building without its model keeps today's picture");
    }
    assert_eq!(scene.host.building_candidates("store"), ["store-tech-a", "store-wood-a", "store-gone-a"]);
}

#[test]
fn buildings_and_switches_leave_the_terrain_feed_alone() {
    let Some(mut scene) = Scene::new("feed") else { return };
    scene.settled();
    let uploads = scene.terrain_uploads();
    assert!(uploads.0.0 > 0, "the fixture never uploaded terrain");
    scene.publish(1, vec![store(true)]);
    scene.settled();
    assert_eq!(scene.terrain_uploads(), uploads, "a building dirtied the terrain feed");
    scene.host.set_building_model("store", "store-wood-a").unwrap();
    scene.settled();
    assert_eq!(scene.terrain_uploads(), uploads, "a candidate switch dirtied the terrain feed");
}

/// MODELS-WORLD-TESTS: the independent pass's tests, on this harness.
#[path = "models_world_independent_tests.rs"]
mod independent;

/// SHREDDER-APP-TESTS: the fine rig per species, independent pass (on this harness's `Scene`).
#[path = "shredder_app_indep_tests.rs"]
mod shredder_app_indep;
