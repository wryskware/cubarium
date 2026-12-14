//! Drive the paused presenter's frame boundaries in order. The camera, world
//! clock and daylight are fixed. Each reference starts with a new render core.
use super::*;
use cubarium_voxel::{Topology, registry::SunShadows};
use SunShadows::{Map, Traced};

fn sun(choice: SunShadows) -> SunPath {
    match choice {
        Map => SunPath::Cached { include_ground: false, filtered: true },
        Traced => SunPath::HardwarePlantMarch,
    }
}

#[test]
fn resolve_default_and_explicit_config_reach_the_free_camera() {
    use cubarium_voxel::registry::Antialiasing;
    let h = host_configured("resolve-default", "");
    h.set_free(true);
    let app = free_cam::app_look();
    let look = h.free_look().unwrap();
    assert_eq!(app.temporal, look.temporal);
    assert_eq!(look.primary, cubarium_gpu::wgpu_backend::render_core::Primary::Mesh { samples: 1 });
    assert_eq!(look.sun, SunPath::FILTERED_MAP);
    assert!(look.far_cover.is_none());
    assert_eq!(look.image_aa, cubarium_gpu::wgpu_backend::render_core::image_aa::ImageAa::Off);
    let settings = look.temporal.unwrap();
    assert_eq!((settings.render_ratio, settings.move_frames), (1.0, 8.));
    let other = host_configured("explicit-sampling", "antialiasing = 'four_samples'\ntaa_render_ratio = 2.0");
    other.set_free(true);
    let four = other.free_look().unwrap();
    assert_eq!(four.primary, CoreLook::four_samples().primary);
    assert!(four.temporal.is_none());
    assert_eq!(four.upscale, 2., "AA-SETTINGS: the configured scale applies under four samples");
    other.set_free(false);
    other.set_antialiasing(Antialiasing::Smooth);
    other.set_free(true);
    assert_eq!(other.free_look().unwrap().temporal.unwrap().render_ratio, 2.);
}

/// Switching sampling restarts the scene: each first frame after a change is its cold frame.
/// RESOLVE-TESTS-2, by the parent's requirements of 2026-12-02: a change of sampling (the
/// antialiasing, or the scale under Smooth) starts the fit afresh (R1, R2), so after a step
/// down a scale change draws the full picture again, its scene cold at the size the fit then
/// has; with no change the fit chooses the picture and the scale divides it (R4). The fit's
/// schedule is explicit (strikes 2, no retry or forgetting within the test).
#[test]
fn switching_sampling_restarts_the_scene_at_the_fitted_size() {
    use cubarium_voxel::registry::Antialiasing::{FourSamples, Smooth};
    let _queues = preview_queues();
    let h = paused_fit("sampling-restart", 2);
    let mut state = install(&h, &wall(Topology::Ring, 4));
    let output = (97, 63);
    h.free_set_size(output);
    let frame = |st: &mut SinkState, picture: (u32, u32), scene: (u32, u32), when: &str| {
        let frame = step(&h, st).unwrap_or_else(|| panic!("{when}: no frame"));
        assert_eq!((frame.width, frame.height), picture, "{when}: the picture");
        let core = &st.sink.core.as_ref().unwrap().0;
        let (surface, _) = core.surface_texel((0, 0)).unwrap();
        assert_eq!((surface.width(), surface.height()), scene, "{when}: the scene");
        frame.rgba
    };
    let draw = |st: &mut SinkState, scene: (u32, u32)| frame(st, output, scene, "sampling change");
    h.set_antialiasing(Smooth);
    h.set_render_ratio(1.5);
    let cold = draw(&mut state, (65, 42));
    draw(&mut state, (65, 42));
    h.set_render_ratio(2.);
    draw(&mut state, (49, 32));
    h.set_render_ratio(1.);
    let cold_full = draw(&mut state, output);
    h.set_render_ratio(1.5);
    compare(&draw(&mut state, (65, 42)), &cold, "return to the first render scale");
    // AA-SETTINGS: the render scale applies under four samples too (it drew the output size).
    h.set_antialiasing(FourSamples);
    draw(&mut state, (65, 42));
    h.set_antialiasing(Smooth);
    compare(&draw(&mut state, (65, 42)), &cold, "return from four samples");

    // Hand-worked: 3/4 of 97 x 63 is 73 x 47 (72.75, 47.25); at 67 % its scene is 49 x 31
    // (48.67, 31.33), at 100 % 73 x 47. No ties.
    let fitted = (73, 47);
    let fault = cubarium_gpu::wgpu_backend::memory::GpuFault::OutOfMemory("test allocation".into());
    let low = free_cam::FitNotice::LowerResolution as u8;
    let full = free_cam::FitNotice::Full as u8;
    let notice = || (h.stats().free_fit_notice, h.stats().free_fit_step);
    let strikes = h.shared.cfg.render.fit.strikes;
    assert_eq!(strikes, 2, "fixture: the strikes set by paused_fit");
    for (ratio, scene, next, next_scene, next_cold) in [(1.5, (49, 31), 1., output, &cold_full), (1., fitted, 1.5, (65, 42), &cold)] {
        // R4: earned faults with no sampling change since: the fit's smaller picture, the scale
        // dividing it; it stays while nothing changes (Smooth draws every pass).
        for _ in 0..strikes {
            state.free_flight.fit.failed(output, &fault, Instant::now(), String::new);
        }
        frame(&mut state, fitted, scene, &format!("the fitted picture at ratio {ratio}"));
        assert_eq!(notice(), (low, 3), "fitted at ratio {ratio}: (notice, fit step)");
        frame(&mut state, fitted, scene, &format!("the fitted picture stays at ratio {ratio}"));
        assert_eq!(notice(), (low, 3), "no change at ratio {ratio}: (notice, fit step)");
        // R1: the other scale chosen: afresh at the full size, its scene's history cold.
        h.set_render_ratio(next);
        let after = frame(&mut state, output, next_scene, &format!("the scale changed from {ratio} to {next} while stepped down"));
        assert_eq!(notice(), (full, 0), "a scale change under Smooth starts the fit afresh");
        compare(&after, next_cold, &format!("the first frame after {ratio} -> {next} while stepped down"));
    }
}
/// AA-SETTINGS: antialiasing and render scale are two settings. Every pair of (Off, Smooth,
/// Four samples) x (100, 67, 50 %) reaches the free camera's look as chosen, and the frame is
/// the picture's size over a scene of the picture over the ratio, whatever the antialiasing.
/// Hand-worked for 97 x 63: 67 % is 65 x 42 (64.67, 42), 50 % is 49 x 32 (48.5, 31.5, halves
/// rounded away from zero).
#[test]
fn every_antialiasing_choice_draws_at_every_render_scale() {
    use cubarium_gpu::wgpu_backend::render_core::{Antialias, MESH_4X, Primary};
    use cubarium_voxel::registry::Antialiasing::{FourSamples, Off, Smooth};
    let _queues = preview_queues();
    let h = paused_fit("aa-settings-pairs", 2);
    let mut state = install(&h, &wall(Topology::Ring, 4));
    let output = (97, 63);
    h.free_set_size(output);
    for mode in [Off, Smooth, FourSamples] {
        for (percent, ratio, scene) in [(100, 1.0, output), (67, 1.5, (65, 42)), (50, 2.0, (49, 32))] {
            let when = format!("{mode:?} at {percent} %");
            h.set_antialiasing(mode);
            h.set_render_ratio(ratio);
            assert_eq!(h.sampling(), (mode, ratio), "{when}: the choice kept");
            let look = h.free_look().unwrap();
            match mode {
                Off => {
                    assert_eq!((look.primary, look.aa), (Primary::Mesh { samples: 1 }, Antialias::None), "{when}");
                    assert!(look.temporal.is_none(), "{when}: no blending over frames");
                    assert_eq!(look.upscale, ratio, "{when}");
                }
                Smooth => {
                    assert_eq!(look.temporal.map(|t| t.render_ratio), Some(ratio), "{when}");
                    assert_eq!(look.upscale, 1.0, "{when}: the temporal resolve scales");
                }
                FourSamples => {
                    assert_eq!(look.primary, MESH_4X, "{when}");
                    assert!(look.temporal.is_none(), "{when}");
                    assert_eq!(look.upscale, ratio, "{when}");
                }
            }
            let frame = step(&h, &mut state).unwrap_or_else(|| panic!("{when}: no frame"));
            assert_eq!((frame.width, frame.height), output, "{when}: the picture");
            assert!(frame.rgba.chunks_exact(4).any(|p| p != &frame.rgba[..4]), "{when}: an empty picture");
            let core = &state.sink.core.as_ref().unwrap().0;
            let (surface, _) = core.surface_texel((0, 0)).unwrap();
            assert_eq!((surface.width(), surface.height()), scene, "{when}: the scene");
        }
    }
    assert!(h.error().is_none(), "a renderer error: {:?}", h.error());
}

/// FSR-PORT: `light.smooth_resolve` (FSR unless set, FSR-ON) and the run-time
/// switch reach the free camera's look, FSR's with the config's sharpness and the drawn world's
/// voxel size; through FSR, Smooth draws the picture's size over the scaled scene at 100, 67
/// and 50 % (the scene sizes hand-worked as in the test above), and switching back and forth
/// between frames keeps drawing, each switch a cut.
#[test]
fn the_smooth_resolve_switch_reaches_the_look_and_fsr_draws_at_every_render_scale() {
    use cubarium_voxel::registry::{Antialiasing::Smooth, SmoothResolve::{Fsr, Own}};
    let _queues = preview_queues();
    let h = host_configured("fsr-default", "antialiasing = 'smooth'\n");
    h.set_free(true);
    assert_eq!(h.smooth_resolve(), Fsr, "FSR by default (FSR-ON)");
    assert_eq!(h.free_look().unwrap().fsr.map(|f| (f.sharpness, f.reactive)), Some((0.0, 0.5)),
        "the config's default sharpness and reactive mask");
    drop(h);
    let h = host_configured("fsr-own", "antialiasing = 'smooth'\nsmooth_resolve = 'own'\n");
    h.set_free(true);
    assert_eq!(h.smooth_resolve(), Own, "the config asked for the own resolve");
    assert_eq!(h.free_look().unwrap().fsr, None);
    drop(h);
    let h = paused_with("fsr-switch", "smooth_resolve = 'fsr'\nfsr_sharpness = 0.25\n", 2);
    let mut state = install(&h, &wall(Topology::Ring, 4));
    assert_eq!(h.smooth_resolve(), Fsr, "the config's choice");
    let fsr = |look: CoreLook| look.fsr.map(|f| (f.sharpness, f.meters_per_voxel));
    let metres = h.shared.voxel_m(&h.shared.cfg) as f32;
    assert!(metres > 0.0);
    let output = (97, 63);
    h.free_set_size(output);
    h.set_antialiasing(Smooth);
    for (percent, ratio, scene) in [(100, 1.0, output), (67, 1.5, (65, 42)), (50, 2.0, (49, 32))] {
        let when = format!("FSR at {percent} %");
        h.set_render_ratio(ratio);
        let look = h.free_look().unwrap();
        assert_eq!(look.temporal.map(|t| t.render_ratio), Some(ratio), "{when}");
        assert_eq!(fsr(look), Some((0.25, metres)), "{when}");
        let frame = step(&h, &mut state).unwrap_or_else(|| panic!("{when}: no frame"));
        assert_eq!((frame.width, frame.height), output, "{when}: the picture");
        assert!(frame.rgba.chunks_exact(4).any(|p| p != &frame.rgba[..4]), "{when}: an empty picture");
        let core = &state.sink.core.as_ref().unwrap().0;
        let (surface, _) = core.surface_texel((0, 0)).unwrap();
        assert_eq!((surface.width(), surface.height()), scene, "{when}: the scene");
    }
    for (k, resolve) in [Own, Fsr, Own, Fsr].into_iter().enumerate() {
        let epoch = h.free_look().unwrap().camera_epoch;
        h.set_smooth_resolve(resolve);
        let look = h.free_look().unwrap();
        assert_eq!(fsr(look), (resolve == Fsr).then_some((0.25, metres)), "switch {k}");
        assert_ne!(look.camera_epoch, epoch, "switch {k} is a cut");
        for _ in 0..2 {
            let frame = step(&h, &mut state).unwrap_or_else(|| panic!("switch {k}: no frame"));
            assert_eq!((frame.width, frame.height), output, "switch {k}");
            assert!(frame.rgba.chunks_exact(4).any(|p| p != &frame.rgba[..4]), "switch {k}: an empty picture");
        }
    }
    let epoch = h.free_look().unwrap().camera_epoch;
    h.set_smooth_resolve(Fsr);
    assert_eq!(h.free_look().unwrap().camera_epoch, epoch, "the same choice again is no cut");
    assert!(h.error().is_none(), "a renderer error: {:?}", h.error());
}

#[test]
fn config_reaches_the_free_camera_on_creation_and_reentry() {
    assert_eq!(free_cam::app_look().sun, sun(Map));
    assert!(free_cam::app_look().shadow_hold_tiles);
    for (fields, first, other) in [("", Map, Traced), ("sun_shadows = 'traced'", Traced, Map),
        ("sun_shadows = 'map'", Map, Traced)] {
        let h = host_configured("sun-config", fields);
        h.set_free(true);
        assert_eq!(h.free_look().unwrap().sun, sun(first), "config {fields:?}");
        assert_eq!(h.sun_shadows(), first);
        assert!(h.free_look().unwrap().shadow_hold_tiles);
        h.set_free(false);
        h.set_sun_shadows(other);
        h.set_free(true);
        assert_eq!(h.free_look().unwrap().sun, sun(other));
    }
}

/// [`paused`] with the fit's schedule explicit: `strikes` faults a step, no try back up and
/// no failure forgotten within a test.
fn paused_fit(name: &str, strikes: u32) -> TestHost {
    paused_with(name, "", strikes)
}

/// [`paused_fit`] with more `[light]` lines.
fn paused_with(name: &str, light: &str, strikes: u32) -> TestHost {
    let h = host_configured(name, &format!("antialiasing = 'four_samples'\n{light}[render.fit]\nstrikes = {strikes}\nretry_s = 1000000.0\nretry_max_s = 1000000.0\nforget_s = 1000000000.0\n"));
    h.shared.shutdown();
    h.shared.quit.store(false, Ordering::SeqCst);
    h.shared.lane.lock().quit = false;
    h.set_free(true);
    h.free_set_sync(true);
    h.free_set_size(SIZE);
    h
}

fn paused() -> TestHost {
    let h = manual_host("sun-transitions");
    h.set_free(true);
    h.free_set_sync(true);
    h.free_set_size(SIZE);
    h
}

fn install(h: &Hosted, world: &World) -> SinkState {
    let (flora, fauna) = bare();
    let mut sink = staged_sink(world, &flora, &fauna);
    let mut buildings = sink.buildings_config().clone();
    buildings.enabled = false; // No authored buildings or asynchronous model arrivals.
    sink.set_buildings_config(buildings);
    let layout = sink.renderer.world_layout();
    let p = sink.renderer.params();
    if warm::claim_core(layout, &p) {
        warm::build_core(&sink.gpu, layout, &p);
    }
    let CoreWarm::Ready(base) = warm::core_for(&sink.renderer) else { panic!("warm worker did not publish the core") };
    assert!(base.map_warm_finished(), "warm worker returned with the map still uncompiled");
    install_sink(h, world, sink)
}

fn install_sink(h: &Hosted, world: &World, sink: VoxelGpuSink<Offscreen>) -> SinkState {
    let p = sink.renderer.params();
    let cfg = VoxelConfig::default();
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, 0, world.config()).unwrap();
    h.shared.install(sink, proj, true, h.shared.warm_progress.begin()).unwrap();
    let focus = [5_f32.min(p.width as f32 / 2.), 2., 7_f32.min(p.depth as f32 / 2.)];
    h.with_free(|f| {
        let mut rig = FreeRig::new(CoreCamera::orthographic(focus, 0., 89., 12.));
        rig.ease_s = 0.; // The torus constrains zoom; finish that move before comparing.
        f.rig = Some(rig);
        f.locked = false;
        f.collide = Collide::Off;
    });
    h.shared.sink.lock().unwrap().take().unwrap()
}

fn step(h: &Hosted, state: &mut SinkState) -> Option<HostedFrame> {
    let mut frames = Vec::new();
    let outcome = h.shared.present_free(state, &mut frames).unwrap();
    assert!(frames.len() <= 1);
    assert_eq!(outcome == pace::Try::Idle, frames.is_empty(), "paused synchronous host");
    frames.pop()
}

fn picture(h: &Hosted, state: &mut SinkState, choice: SunShadows, size: (u32, u32)) -> Vec<u8> {
    let frame = step(h, state).expect("a changed view must draw");
    assert_eq!(frame.generation, state.generation);
    assert_eq!((frame.width, frame.height), size);
    assert_eq!(frame.capture_view.unwrap().1, sun(choice));
    assert!(frame.rgba.len() == (size.0 * size.1 * 4) as usize);
    assert!(frame.rgba.chunks_exact(4).any(|p| p != &frame.rgba[..4]), "empty control picture");
    // The bare worlds contain no plant pages, particles or moving figures.
    assert!(step(h, state).is_none(), "paused host submitted again without work");
    frame.rgba
}

fn compare(actual: &[u8], expected: &[u8], when: &str) {
    assert_eq!(actual.len(), expected.len());
    let differences = actual.chunks_exact(4).zip(expected.chunks_exact(4)).filter(|(a, b)| a != b).count();
    assert_eq!(differences, 0, "{when}: differing pixels from a fresh start under the same sun");
}

fn wall(topology: Topology, x_wall: u32) -> World {
    let c = Config { width: 32, height: 16, depth: 16, topology, ..Config::default() };
    let mut world = World::empty(c.clone());
    for z in 0..c.depth {
        for x in 0..c.width {
            set(&mut world, x, 0, z, Material::Bedrock);
            set(&mut world, x, 1, z, Material::Soil);
        }
    }
    for z in 5..11 {
        for y in 2..9 {
            set(&mut world, x_wall, y, z, Material::Rock);
        }
    }
    world
}

fn fresh(world: &World, mode: SunShadows, size: (u32, u32)) -> Vec<u8> {
    let h = paused();
    // Explicit benchmark look; independent of the preference setter and its default.
    h.free_edit_look(|l| {
        l.sun = sun(mode);
        l.shadow_hold_tiles = true;
    });
    h.free_set_size(size);
    let mut state = install(&h, world);
    picture(&h, &mut state, mode, size)
}

#[test]
fn paused_default_resize_and_double_switch_match_fresh_pictures() {
    let _queues = preview_queues();
    let h = paused();
    let world = wall(Topology::Ring, 4);
    let mut state = install(&h, &world);
    assert!(!state.sink.gpu.ray_queries(), "exercise a device opened without ray queries");
    assert_eq!(h.sun_shadows(), Map);
    assert!(h.free_look().unwrap().shadow_hold_tiles);
    let original = picture(&h, &mut state, Map, SIZE);
    compare(&original, &fresh(&world, Map, SIZE), "default");
    for (choice, size) in [(Traced, SIZE), (Traced, (71, 49)), (Map, (71, 49)), (Map, SIZE)] {
        h.set_sun_shadows(choice);
        h.free_set_size(size);
        let pixels = picture(&h, &mut state, choice, size);
        compare(&pixels, &fresh(&world, choice, size), "switch or resize");
        if size == SIZE && choice == Traced {
            assert_ne!(differing(&original, &pixels), 0, "the wall must distinguish the two suns");
        }
    }
    h.set_sun_shadows(Traced);
    h.set_sun_shadows(Map);
    // Either reuse the previous correct frame or submit the final choice once.
    if let Some(frame) = step(&h, &mut state) {
        assert_eq!(frame.capture_view.unwrap().1, sun(Map));
        compare(&frame.rgba, &original, "two choices before one frame");
    }
    assert!(step(&h, &mut state).is_none());
}

#[test]
fn a_frozen_capture_keeps_the_delivered_look_while_a_redraw_is_pending() {
    let _queues = preview_queues();
    let h = paused();
    let world = wall(Topology::Ring, 4);
    let mut state = install(&h, &world);
    let frame = step(&h, &mut state).expect("the installed world drew a free frame");
    assert_eq!(frame.capture_view.unwrap().1, sun(Map));
    *h.shared.sink.lock().unwrap() = Some(state);

    h.set_sun_shadows(Traced);
    // A frozen draw invalidates the presenter's redraw key. Until the presenter
    // submits again, another capture still uses the free frame that was delivered.
    for _ in 0..2 {
        let drawn = h.with_frozen_free_frame(|_, _, _, look| Ok(look.sun)).unwrap();
        assert_eq!(drawn, sun(Map));
    }

    let replacement = install(&h, &wall(Topology::Ring, 8));
    *h.shared.sink.lock().unwrap() = Some(replacement);
    assert!(h.with_frozen_free_frame(|_, _, _, _| Ok(())).is_err());
}

#[test]
fn loaded_world_and_editor_map_keep_the_viewers_choice() {
    use cubarium_session::store::{META_FILE, load_save, save_whole};
    let _queues = preview_queues();
    let root = crate::manifest_dir().join("..");
    let editor_path = root.join("cubarium-session/tests/data/map-9187b737");
    let (_, editor) = cubarium_voxel::map::load_map(&editor_path).unwrap();
    let old = std::fs::read(root.join("cubarium-voxel/src/testdata/world-schema29.voxel")).unwrap();
    let saved = World::load(&cubarium_voxel::savefile::decompress(&old).unwrap()).unwrap();
    // Use the actual old terrain bytes and matching slot metadata. Empty,
    // current-format entity layers keep the pictured geometry fully specified.
    let slot = std::env::temp_dir().join(format!("sun-schema29-{}", std::process::id()));
    std::fs::create_dir(&slot).unwrap();
    let (flora, fauna) = bare();
    let mut meta = save_whole(&slot, &saved, &flora, &fauna).unwrap();
    meta.schema.world = 29;
    std::fs::write(slot.join(format!("world-{}.voxel", saved.tick())), old).unwrap();
    std::fs::write(slot.join(META_FILE), serde_json::to_vec(&meta).unwrap()).unwrap();
    let (first, moved, torus) = (wall(Topology::Ring, 4), wall(Topology::Ring, 8), wall(Topology::Torus, 6));
    let hosts = [paused(), paused()];
    for (case, world) in [("first", &first), ("moved wall", &moved), ("torus", &torus),
        ("old save", &saved), ("editor map", &editor)] {
        let map = fresh(world, Map, SIZE);
        let traced = fresh(world, Traced, SIZE);
        for (h, before, after, expected, next) in [
            (&hosts[0], Map, Traced, &map, &traced),
            (&hosts[1], Traced, Map, &traced, &map),
        ] {
            h.set_sun_shadows(before);
            let mut state = match case {
                "old save" => install(h, &load_save(&slot).unwrap().world),
                "editor map" => install(h, &cubarium_voxel::map::load_map(&editor_path).unwrap().1),
                _ => install(h, world),
            };
            let shown = picture(h, &mut state, before, SIZE);
            compare(&shown, expected, &format!("load {case} under {before:?}"));
            h.set_sun_shadows(after);
            let switched = picture(h, &mut state, after, SIZE);
            compare(&switched, next, &format!("switch after load {case}"));
            *h.shared.sink.lock().unwrap() = Some(state);
        }
    }
    std::fs::remove_dir_all(slot).unwrap();
}

#[cfg(feature = "rtx")]
#[test]
fn paused_switch_uses_the_ready_sun_as_each_worker_finishes() {
    use cubarium_gpu::wgpu_backend::allow_ray_queries;
    let _queues = preview_queues();
    allow_ray_queries(true);
    let h = paused();
    let world = wall(Topology::Ring, 4);
    let (flora, fauna) = bare();
    let mut sink = staged_sink(&world, &flora, &fauna);
    let mut buildings = sink.buildings_config().clone();
    buildings.enabled = false;
    sink.set_buildings_config(buildings);
    let gpu = sink.gpu.clone();
    assert!(gpu.ray_queries(), "hardware-sun readiness needs a ray-query device");
    let (base, finish_hardware) = warm::warm_tests::with_suns_pending(&gpu, &sink.renderer);
    let mut st = install_sink(&h, &world, sink);

    // Neither sun has compiled. The default must draw now with the march.
    let march = step(&h, &mut st).unwrap();
    assert!(!st.sink.core.as_ref().unwrap().0.hardware_sun_drawn());
    assert!(!base.map_warm_finished());
    h.set_sun_shadows(Traced);
    assert!(step(&h, &mut st).is_none_or(|f| f.rgba == march.rgba));

    // Request the map before it is ready. The unchanged march can be reused.
    // The worker then completes with no further input to wake the paused view.
    h.set_sun_shadows(Map);
    assert!(step(&h, &mut st).is_none_or(|f| f.rgba == march.rgba));
    base.warm_map(&gpu);
    let map = picture(&h, &mut st, Map, SIZE);
    assert!(map != march.rgba, "the wall distinguishes the filtered map from marching");

    // Switch while hardware is still pending. Its publication must wake this
    // unchanged picture once, with no camera input, and then the host can idle.
    h.set_sun_shadows(Traced);
    compare(&step(&h, &mut st).unwrap().rgba, &march.rgba, "hardware still warming");
    assert!(!st.sink.core.as_ref().unwrap().0.hardware_sun_drawn());
    finish_hardware();
    let frame = step(&h, &mut st).expect("hardware sun became ready over a paused world");
    assert!(st.sink.core.as_ref().unwrap().0.hardware_sun_drawn());
    assert_eq!(frame.capture_view.unwrap().1, sun(Traced));
    compare(&frame.rgba, &fresh(&world, Traced, SIZE), "newly ready hardware vs a fresh traced start");
    assert!(step(&h, &mut st).is_none());
    h.set_sun_shadows(Map);
    compare(&picture(&h, &mut st, Map, SIZE), &map, "return from hardware");
    allow_ray_queries(false);
}

#[cfg(feature = "gpu-counters")]
#[test]
fn warmed_host_creates_no_pipelines_on_frame_boundaries() {
    let _queues = preview_queues();
    let h = paused();
    warm::compile_now(&h.shared.cfg, SIZE).unwrap();
    let world = wall(Topology::Ring, 4);
    let replacement = wall(Topology::Torus, 6);
    let mut state = install(&h, &world);
    let counts = |st: &SinkState| {
        let c = st.sink.gpu.device.get_internal_counters().hal;
        (c.render_pipelines.read(), c.compute_pipelines.read(), c.shader_modules.read())
    };
    let mut changes = Vec::new();
    for (when, choice, size) in [
        ("start", Map, SIZE), ("switch to traced", Traced, SIZE),
        ("resize traced", Traced, (71, 49)), ("switch to map", Map, (71, 49)),
        ("resize map", Map, SIZE), ("load", Map, SIZE),
        ("replace with torus under traced", Traced, SIZE),
    ] {
        let next_world = match when {
            "load" => Some(&world),
            "replace with torus under traced" => Some(&replacement),
            _ => None,
        };
        h.set_sun_shadows(choice);
        if let Some(next_world) = next_world {
            *h.shared.sink.lock().unwrap() = Some(state);
            state = install(&h, next_world);
        }
        h.free_set_size(size);
        let before = counts(&state);
        assert!(before.0 > 0 && before.1 > 0, "pipeline counters must be enabled");
        eprintln!("frame boundary begins: {when}");
        let frame = step(&h, &mut state).expect(when);
        eprintln!("frame boundary ends: {when}");
        assert_eq!(frame.capture_view.unwrap().1, sun(choice));
        let after = counts(&state);
        if before != after { changes.push((when, before, after)); }
    }
    use cubarium_voxel::registry::Antialiasing::{FourSamples, Smooth};
    for (when, sun, mode, ratio) in [
        ("smooth traced", Traced, Smooth, 1.5),
        ("smooth map", Map, Smooth, 1.5),
        ("resize scene", Map, Smooth, 2.0),
        ("full scene", Map, Smooth, 1.0),
        ("four samples", Map, FourSamples, 1.0),
    ] {
        let before = counts(&state);
        h.set_sun_shadows(sun);
        h.set_render_ratio(ratio);
        h.set_antialiasing(mode);
        let frame = step(&h, &mut state).expect(when);
        assert!(frame.rgba.chunks_exact(4).any(|p| p != &frame.rgba[..4]), "{when}: empty frame");
        let after = counts(&state);
        if before != after { changes.push((when, before, after)); }
    }
    assert!(changes.is_empty(), "on-frame (render, compute, shader module) changes: {changes:?}");
}

/// RESOLVE-TESTS: the independent pass over the sampling choices and the fit.
#[path = "hosted_resolve_default_independent.rs"]
mod resolve_default_independent;

/// FSR-ON-TESTS: the independent pass on FSR becoming Smooth, as a config reaches the presenter.
#[path = "hosted_fsr_on_indep.rs"]
mod fsr_on_indep;
