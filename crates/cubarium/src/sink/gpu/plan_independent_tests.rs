use super::*;
use crate::voxel::{Lighting, figure::PlantDraw, plan::PlanConfig};
use cubarium_gpu::wgpu_backend::render_core::Antialias;
use cubarium_voxel::{Command, Config, Material};
use cubarium_voxel_fauna::FaunaConfig;
use cubarium_voxel_flora::FloraConfig;
use cubarium_voxel_sim::colony::marks::{
    ColonyMarks, DesignationMark, GhostMark, PendingMark, PublishedMarks,
};

#[test]
fn plan_blend_follows_the_frame_clock_and_reverses_in_place() {
    for seconds in [0.5, 1.25] {
        let config = PlanConfig {
            enabled: false,
            transition_seconds: seconds,
            ..PlanConfig::default()
        };
        let mut view = PlanView::new(&config);
        let step = seconds / 8.0;

        for (enabled, start, end) in [(true, 0.0, 1.0), (false, 1.0, 0.0)] {
            view.enabled = enabled;
            assert_eq!(view.advance(0.0, &config).amount, start);
            let samples: [f32; 8] = std::array::from_fn(|_| view.advance(step, &config).amount);
            let mut previous = start;
            for amount in samples {
                assert!(
                    if enabled { previous < amount } else { previous > amount },
                    "blend stalled or moved the wrong way: {previous} → {amount}"
                );
                previous = amount;
            }
            assert_eq!(samples[7], end);
            let middle = (samples[4] - samples[3]).abs();
            assert!((samples[0] - start).abs() < middle, "switch did not ease in");
            assert!((end - samples[6]).abs() < middle, "switch did not ease out");
            assert_eq!(view.advance(step, &config).amount, end);
        }

        view.enabled = true;
        let during = view.advance(3.0 * step, &config).amount;
        assert!((0.0..1.0).contains(&during) && during > 0.0);
        view.enabled = false;
        assert_eq!(view.advance(0.0, &config).amount, during, "reversal jumped");
        let reversed = view.advance(step, &config).amount;
        assert!(0.0 < reversed && reversed < during, "reversal went {during} → {reversed}");
        assert_eq!(view.advance(seconds, &config).amount, 0.0);
    }
}

const SIZE: (u32, u32) = (128, 96);
const GHOST: [u32; 3] = [3, 1, 3];
const DESIGNATED: [u32; 3] = [7, 1, 3];
const PENDING: [u32; 3] = [11, 1, 3];
const BLOCKED: [u32; 3] = [3, 1, 8];
const REFUSED: [u32; 3] = [11, 1, 8];

fn designation(id: u64, cell: [u32; 3]) -> DesignationMark {
    DesignationMark {
        id,
        kind: "dig".into(),
        status: "open".into(),
        cells: vec![cell],
        blocked: None,
        refused: false,
    }
}

fn marks() -> ColonyMarks {
    ColonyMarks {
        version: 1,
        ghosts: vec![GhostMark {
            building: 1,
            cell: GHOST,
            material: "rock".into(),
            supplied: false,
        }],
        designations: vec![
            designation(1, DESIGNATED),
            DesignationMark { blocked: Some("unreachable".into()), ..designation(2, BLOCKED) },
            DesignationMark { refused: true, ..designation(3, REFUSED) },
        ],
        pending: vec![PendingMark { op: 1, cell: PENDING, kind: "build".into() }],
        ..ColonyMarks::default()
    }
}

fn mark_cost(world_side: u32, length: u32, depth: u32) {
    let Some(mut scene) = Scene::with_size(world_side, world_side, 1) else { return };
    let cells: Vec<_> = (0..length).flat_map(|x| (0..depth).map(move |z| [x, 1, z])).collect();
    let mut marks = ColonyMarks {
        version: 1, designations: vec![DesignationMark { cells, ..designation(1, [0; 3]) }],
        ..Default::default()
    };
    let stats = |scene: &Scene| scene.host.shared.sink.lock().unwrap().as_ref().unwrap()
        .sink.core.as_ref().unwrap().0.plan_mark_stats();
    scene.publish(marks.clone());
    scene.plan(PlanTreatment::Volumetric);
    let first = stats(&scene);
    scene.host.set_plan_highlight(vec![[0, 1, 0]]);
    scene.picture();
    let selected = stats(&scene);
    scene.host.set_plan_highlight(vec![[1, 1, 0]]);
    scene.picture();
    let moved = stats(&scene);
    eprintln!("{length}x{depth} marks: {} vertices/copy, {} uploads ({} bytes); moved highlight: {} vertices, +{} uploads ({} bytes)",
        first.vertices, first.uploads, first.bytes, moved.vertices, moved.uploads - selected.uploads, moved.bytes - selected.bytes);
    // A change to loose stock also publishes a new version.
    marks.version += 1;
    use cubarium_voxel_sim::colony::{Item, marks::ItemMark};
    marks.items.push(ItemMark { id: 9, item: Item::Spoil, at: [0.; 3], items: 1. });
    scene.publish(marks.clone());
    let shared = &scene.host.shared;
    shared.present_free(shared.sink.lock().unwrap().as_mut().unwrap(), &mut Vec::new()).unwrap();
    let stock = stats(&scene);
    eprintln!("stock: +{} uploads ({} bytes)", stock.uploads - moved.uploads, stock.bytes - moved.bytes);
    assert!(first.vertices < u64::from(length) * u64::from(depth) * 36, "hidden faces submitted");
    assert_eq!(moved.geometry_uploads, first.geometry_uploads, "selecting occupied cells rebuilt their geometry");
    assert_eq!(stock.uploads, moved.uploads, "stock update uploaded marks");
    if length == world_side && depth == world_side {
        assert!(first.vertices < u64::from(length) * u64::from(depth), "one contiguous layer should merge its planar faces");
        marks.version += 1;
        marks.blocked_cells.push([0, 1, 0]);
        scene.publish(marks);
        scene.picture();
        let edit = stats(&scene);
        assert_eq!(edit.geometry_uploads - stock.geometry_uploads, 1, "one changed tile uploads its own geometry");
    }
}

#[test]
fn plan_mark_cost_two_adjoining_cells() { mark_cost(16, 2, 1); }

#[test]
fn plan_mark_cost_full_layer() { mark_cost(512, 512, 512); }

struct Scene {
    host: crate::sink::gpu::voxel::hosted::hosted_frame_tests::TestHost,
    world: World,
    flora: Flora,
    fauna: Fauna,
    hook: LiveHook,
    cam: CoreCamera,
}

impl Scene {
    fn new() -> Option<Self> { Self::with_size(16, 12, VoxelConfig::default().px_per_voxel) }

    fn with_size(width: u32, depth: u32, px_per_voxel: u32) -> Option<Self> {
        let gpu = match warm::shared_gpu() {
            Ok(gpu) => gpu,
            Err(error) => {
                eprintln!("skipped: no GPU device ({error:#})");
                return None;
            }
        };
        let info = gpu.adapter.get_info();
        eprintln!("plan render GPU: {} ({:04x}:{:04x})", info.name, info.vendor, info.device);
        if std::env::var("MESA_VK_DEVICE_SELECT").as_deref() == Ok("10de:2b85!") {
            assert_eq!((info.vendor, info.device), (0x10de, 0x2b85));
        }

        let config = Config { width, height: 8, depth, ..Config::default() };
        let mut world = World::empty(config);
        for x in 0..16 {
            for z in 0..12 {
                world.apply(Command::SetMaterial { x, y: 0, z, material: Material::Soil });
            }
        }
        for y in 1..4 {
            world.apply(Command::SetMaterial { x: 8, y, z: 6, material: Material::Rock });
        }

        let manifest = crate::manifest_dir();
        let mut host = crate::sink::gpu::voxel::hosted::hosted_frame_tests::TestHost::from(Hosted::new(HostedOptions {
            config: manifest.join("voxel.example.toml"),
            root: manifest.join("../.."),
            screen: SIZE,
            fps: 60.0,
            highlight_mix: 0.4,
        }).expect("hosted renderer"));
        // Join the idle presenter and submit frames on this test thread.
        host.shared.shutdown();
        let shared = Arc::get_mut(&mut host.shared).expect("idle presenter joined");
        shared.quit.store(false, Ordering::SeqCst);
        shared.lane = PackLane::default();
        shared.cfg = VoxelConfig {
            px_per_voxel,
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
        shared.controls.get_mut().unwrap().plan = PlanView::new(&shared.cfg.plan);
        // A paused hook period has no terrain to post to a pack worker.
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

        let mut scene = Self {
            host,
            world,
            flora: Flora::new(FloraConfig::default()),
            fauna: Fauna::new(FaunaConfig::default()),
            hook,
            cam: CoreCamera::orthographic([8.0, 2.0, 6.0], 0.0, 90.0, 11.0),
        };
        scene.host.set_core_only(true);
        scene.host.free_set_sync(true);
        scene.host.free_set_look(CoreLook {
            aa: Antialias::None,
            life: false,
            haze: false,
            water: false,
            ..CoreLook::default()
        });
        scene.install();
        Some(scene)
    }

    fn install(&mut self) {
        let shared = &self.host.shared;
        let cfg = &shared.cfg;
        let proj = Projection::new(
            cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, self.world.config(),
        ).expect("test projection");
        let mut sink = VoxelGpuSink::offscreen_with(
            cfg, proj, None,
            OffscreenOptions { pipelines: Pipelines::Still, sky: SkyBake::Never, sky_fade_s: 0.0 },
        ).expect("offscreen sink");
        let fixed_clock = Instant::now();
        assert!(sink.stage_world(&self.world, &self.flora, &self.fauna), "stage test terrain");
        sink.set_presenter_clock(Some(fixed_clock));
        self.hook.generation = shared.install(sink, proj, true, shared.warm_progress.begin())
            .expect("install test world");
        let mut controls = shared.controls.lock().unwrap();
        let free = controls.free.as_mut().unwrap();
        free.rig = Some(FreeRig::new(self.cam));
        free.collide = Collide::Off;
    }

    fn publish(&mut self, marks: ColonyMarks) {
        self.fauna.ecs_mut().insert_resource(PublishedMarks(Arc::new(marks)));
        self.hook.period(
            &self.world, &self.flora, &self.fauna, false,
            HookClock { tick: 0, stepped: 0, speed: 1.0, paused: true },
        );
    }

    fn picture(&self) -> Vec<u8> {
        let shared = &self.host.shared;
        // Supply an elapsed frame time long enough for the test's configured transition.
        shared.controls.lock().unwrap().free.as_mut().unwrap().last =
            Some(Instant::now() - Duration::from_secs(1));
        let mut state = shared.sink.lock().unwrap();
        let state = state.as_mut().unwrap();
        let mut frames = Vec::new();
        shared.present_free(state, &mut frames).expect("present plan frame");
        assert_eq!(frames.len(), 1, "the changed view did not deliver a frame");
        let frame = frames.pop().unwrap();
        assert_eq!((frame.width, frame.height), SIZE);
        assert_eq!(frame.rgba.len(), (SIZE.0 * SIZE.1 * 4) as usize);
        let errors = state.sink.gpu.take_errors();
        assert!(errors.is_empty(), "GPU validation errors: {errors:?}");
        frame.rgba
    }

    fn plan(&self, treatment: PlanTreatment) -> Vec<u8> {
        self.host.set_plan_treatment(treatment);
        self.host.set_plan_mode(true);
        self.picture()
    }

    fn terrain_uploads(&self) -> ((u64, u64), u64, u64, u64) {
        let state = self.host.shared.sink.lock().unwrap();
        let renderer = &state.as_ref().unwrap().sink.renderer;
        assert!(renderer.waiting_carried().is_none(), "terrain pack queued by a marks-only edit");
        let stats = self.host.stats();
        (renderer.upload_totals(), stats.free_uploads, stats.free_uploads_owed, stats.whole_paths)
    }

    /// Find a changed pixel of the expected colour in the projected cell footprint.
    fn assert_mark(
        &self,
        before: &[u8],
        after: &[u8],
        cell: [u32; 3],
        label: &str,
        colour: fn([u8; 3]) -> bool,
    ) {
        // From directly above, opposite corners project to opposite corners of the footprint.
        let view = self.cam.view(SIZE);
        let corner = cell.map(|v| v as f32);
        let a = view.project(corner, SIZE).unwrap();
        let b = view.project(corner.map(|v| v + 1.0), SIZE).unwrap();
        let range = |i: usize| a[i].min(b[i]).floor() as u32..a[i].max(b[i]).ceil() as u32;
        let mut colours = Vec::new();
        for y in range(1) {
            for x in range(0) {
                let index = (4 * (y * SIZE.0 + x)) as usize;
                let rgb: [u8; 3] = after[index..index + 3].try_into().unwrap();
                if before[index..index + 3] != rgb {
                    if colour(rgb) {
                        return;
                    }
                    if !colours.contains(&rgb) {
                        colours.push(rgb);
                    }
                }
            }
        }
        panic!("{label} at {cell:?}: no expected colour in its footprint; changed RGBs {colours:?}");
    }
}

fn difference(before: &[u8], after: &[u8]) -> usize {
    before.chunks_exact(4).zip(after.chunks_exact(4)).filter(|(a, b)| a[..3] != b[..3]).count()
}

fn amber([r, g, b]: [u8; 3]) -> bool {
    r > g && g > b
}

fn red([r, g, b]: [u8; 3]) -> bool {
    r.saturating_sub(b) >= 40 && b > g
}

fn white([r, g, b]: [u8; 3]) -> bool {
    let low = r.min(g).min(b);
    low >= 180 && r.max(g).max(b) - low <= 40
}

#[test]
fn plan_round_trip_restores_normal_pixels() {
    let Some(scene) = Scene::new() else { return };
    let normal = scene.picture();
    let plan = scene.plan(PlanTreatment::Volumetric);
    assert!(difference(&normal, &plan) > 0, "entering plan mode changed no pixels");
    scene.host.set_plan_mode(false);
    assert_eq!(difference(&normal, &scene.picture()), 0, "normal picture changed after a round trip");
}

#[test]
fn plan_treatments_give_pairwise_distinct_pictures() {
    let Some(scene) = Scene::new() else { return };
    let frames = [
        ("normal", scene.picture()),
        ("minimal", scene.plan(PlanTreatment::Minimal)),
        ("volumetric", scene.plan(PlanTreatment::Volumetric)),
        ("solid", scene.plan(PlanTreatment::Solid)),
    ];
    for (i, (name, rgba)) in frames.iter().enumerate() {
        for (earlier, other) in &frames[..i] {
            assert!(difference(rgba, other) > 0, "{name} and {earlier} drew identical pictures");
        }
    }
}

#[test]
fn plan_published_marks_have_status_colours_at_their_cells() {
    let Some(mut scene) = Scene::new() else { return };
    let empty = scene.plan(PlanTreatment::Volumetric);
    scene.publish(marks());
    let marked = scene.picture();
    for (cell, label) in [(GHOST, "unbuilt blueprint"), (DESIGNATED, "designation"), (PENDING, "pending op")] {
        scene.assert_mark(&empty, &marked, cell, label, amber);
    }
    for (cell, label) in [(BLOCKED, "blocked designation"), (REFUSED, "refused designation")] {
        scene.assert_mark(&empty, &marked, cell, label, red);
    }
}

#[test]
fn plan_white_highlight_wins_over_amber_and_red_and_clears() {
    let Some(mut scene) = Scene::new() else { return };
    let mut marks = marks();
    marks.pending.clear();
    marks.designations.retain(|mark| mark.cells == [BLOCKED]);
    scene.publish(marks);
    let marked = scene.plan(PlanTreatment::Volumetric);
    scene.host.set_plan_highlight(vec![GHOST, BLOCKED]);
    let highlighted = scene.picture();
    for cell in [GHOST, BLOCKED] {
        scene.assert_mark(&marked, &highlighted, cell, "highlight", white);
    }
    scene.host.set_plan_highlight(Vec::new());
    assert_eq!(difference(&marked, &scene.picture()), 0, "clearing highlight did not restore the marks");
    scene.host.set_plan_highlight(vec![GHOST, BLOCKED]);
    scene.publish(ColonyMarks { version: 2, ..ColonyMarks::default() });
    assert_eq!(difference(&highlighted, &scene.picture()), 0, "underlying marks affected the white highlights");
}

#[test]
fn plan_paused_marks_only_edit_redraws_without_terrain_uploads() {
    let Some(mut scene) = Scene::new() else { return };
    let before = scene.plan(PlanTreatment::Volumetric);
    let uploads = scene.terrain_uploads();
    assert!(uploads.0.0 > 0, "the fixture never uploaded terrain");
    scene.publish(marks());
    assert_eq!(scene.terrain_uploads(), uploads, "publishing marks dirtied terrain");
    let after = scene.picture();
    assert_ne!(difference(&before, &after), 0, "paused marks edit changed no pixels");
    assert_eq!(scene.terrain_uploads(), uploads, "a marks-only redraw requested terrain work");
}

/// Signal after the production hook has completed the paused period being observed.
struct ObservePlan {
    live: Box<dyn LoopHook>,
    shared: Arc<Shared>,
    seen: Option<u64>,
    published: std::sync::mpsc::Sender<u64>,
}

impl LoopHook for ObservePlan {
    fn installed(&mut self, world: &World, flora: &Flora, fauna: &Fauna, clock: HookClock) {
        self.live.installed(world, flora, fauna, clock);
    }

    fn period(&mut self, world: &World, flora: &Flora, fauna: &Fauna, moved: bool, clock: HookClock) {
        self.live.period(world, flora, fauna, moved, clock);
        let version = cubarium_voxel_sim::colony::marks(fauna).version;
        if clock.paused && self.shared.stats.lock().unwrap().packs > 0 && self.seen != Some(version) {
            self.seen = Some(version);
            let _ = self.published.send(version);
        }
    }
}

#[test]
fn paused_session_plan_edit_publishes_without_snapshot_pack_or_terrain_upload() {
    use cubarium_session::{Prepared, Session, SessionOptions, SimParams};
    let Some(scene) = Scene::new() else { return };
    let exec = SimParams { threads: 1, ..Default::default() };
    let session = Session::new(SessionOptions { exec: exec.clone(), feed: false, ..Default::default() });
    let (tx, rx) = std::sync::mpsc::channel();
    session.set_hook(Some(Box::new(ObservePlan {
        live: scene.host.hook(), shared: scene.host.shared.clone(), seen: None, published: tx,
    })));
    session.install(Prepared {
        world: World::empty(scene.world.config().clone()), flora: Flora::new(Default::default()),
        fauna: Fauna::new(Default::default()), label: "paused plan".into(), exec,
    });
    session.command(cubarium_observatory::Command::Pause);
    let deadline = Duration::from_secs(30);
    let revision = rx.recv_timeout(deadline).expect("paused install's initial pack");
    {
        let shared = &scene.host.shared;
        shared.adopt_ready(shared.sink.lock().unwrap().as_mut().unwrap());
        shared.controls.lock().unwrap().free.as_mut().unwrap().rig = Some(FreeRig::new(scene.cam));
        // Upload the installed world. The feed composes the last dirty bricks on the next frame.
        shared.present_free(shared.sink.lock().unwrap().as_mut().unwrap(), &mut Vec::new()).unwrap();
    }
    let before = scene.plan(PlanTreatment::Volumetric);
    let work = || {
        let stats = scene.host.stats();
        (stats.snapshots, stats.packs, scene.terrain_uploads())
    };
    let baseline = work();
    let reply = session.edit(&serde_json::json!({"colony": {
        "op": "plan", "cells": [GHOST], "target": "soil"
    }}), deadline).unwrap();
    assert_eq!(reply["ok"], true, "{reply}");
    assert!(rx.recv_timeout(deadline).unwrap() > revision);
    let after = scene.picture();
    scene.assert_mark(&before, &after, GHOST, "new blocked fill", red);
    assert_eq!(work(), baseline, "a paused mark-only edit requested scene work");
}

#[test]
fn plan_marks_and_highlight_stay_out_of_normal_frames() {
    let Some(mut scene) = Scene::new() else { return };
    let normal = scene.picture();
    scene.publish(marks());
    scene.host.set_plan_highlight(vec![[7, 1, 8]]);
    let plan = scene.plan(PlanTreatment::Volumetric);
    scene.assert_mark(&normal, &plan, GHOST, "blueprint before switching back", amber);
    scene.assert_mark(&normal, &plan, [7, 1, 8], "highlight before switching back", white);
    scene.host.set_plan_mode(false);
    assert_eq!(difference(&normal, &scene.picture()), 0, "plan overlays leaked into the normal frame");
}

#[test]
fn plan_replacing_the_world_discards_old_marks_and_highlight() {
    let Some(mut scene) = Scene::new() else { return };
    let empty = scene.plan(PlanTreatment::Volumetric);
    scene.publish(marks());
    scene.host.set_plan_highlight(vec![[7, 1, 8]]);
    let marked = scene.picture();
    scene.assert_mark(&empty, &marked, GHOST, "old blueprint", amber);
    scene.assert_mark(&empty, &marked, [7, 1, 8], "old highlight", white);

    // Same terrain at a new install, so the clean plan frame remains the pixel oracle.
    scene.install();
    assert_eq!(difference(&empty, &scene.picture()), 0, "the new world drew the old world's overlays");
}
