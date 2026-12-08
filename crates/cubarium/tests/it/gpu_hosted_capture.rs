//! RF-SWITCH 4c: **the capture tool's hosted path draws what the app draws.** The tool
//! (`examples/hosted_capture/live.rs`) runs a small world the way the app does (a session, the
//! hosted renderer's hook, its pack thread and presenter, the free camera through the core
//! alone), aims the free camera through the app's own controls and keeps the settled frame.
//! That frame must be drawn at the camera asked, and be the picture the app goes on showing
//! at that camera. Rejects a tool that captures a frame mid-ease, at another camera, or from
//! the fixed view.
#![forbid(unsafe_code)]

#[path = "../../examples/hosted_capture/live.rs"]
mod live;

use std::time::Duration;

use cubarium_voxel::config::Topology;
use cubarium_voxel::{Command, Config, Material, World};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{Command as FloraCommand, Flora, FloraConfig, Species};
use live::{Live, Shot};

const SIZE: (u32, u32) = (320, 180);

/// Bedrock, rock and a soil floor, a raised bank and a few stands on a small ring (a torus's
/// haze, measured from an orthographic camera's far-back eye, would hide a world this small).
fn world() -> (World, Flora, Fauna) {
    let c = Config { width: 48, height: 16, depth: 24, topology: Topology::Ring, ..Config::default() };
    let mut w = World::empty(c.clone());
    let mut set = |x: i64, y: u32, z: u32, material: Material| w.apply(Command::SetMaterial { x, y, z, material });
    for z in 0..c.depth {
        for x in 0..i64::from(c.width) {
            set(x, 0, z, Material::Bedrock);
            set(x, 1, z, Material::Rock);
            set(x, 2, z, Material::Soil);
            if (16..30).contains(&x) && (6..18).contains(&z) {
                set(x, 3, z, Material::Soil);
            }
        }
    }
    let mut flora = Flora::new(FloraConfig::default());
    for (x, z, species) in [(20i64, 10u32, Species::Umbrellafrond), (24, 12, Species::Springturf), (8, 4, Species::Umbrellafrond)] {
        let wood = flora.config().species(species).wood_max;
        assert!(flora.apply(&w, FloraCommand::Seed { x, z, species, wood }), "fixture: a support face at ({x}, {z})");
    }
    (w, flora, Fauna::new(FaunaConfig::default()))
}

/// The share of pixels off their row's middle pixel by more than 24 in a channel: the sky
/// is drawn in rows of one colour, so a picture of sky alone scores about 0.
fn drawn(f: &[u8], width: u32) -> f64 {
    let rows: Vec<&[u8]> = f.chunks_exact(width as usize * 4).collect();
    let off = rows.iter().map(|r| {
        let mid = &r[(width as usize / 2) * 4..][..3];
        r.chunks_exact(4).filter(|p| (0..3).any(|i| p[i].abs_diff(mid[i]) > 24)).count()
    }).sum::<usize>();
    off as f64 / (f.len() / 4) as f64
}

/// The share of pixels whose largest channel difference passes `threshold`.
fn off(a: &[u8], b: &[u8], threshold: u8) -> f64 {
    let n = a.len() / 4;
    let bad = a.chunks_exact(4).zip(b.chunks_exact(4)).filter(|(p, q)| (0..3).any(|i| p[i].abs_diff(q[i]) > threshold)).count();
    bad as f64 / n as f64
}

#[test]
fn the_capture_tools_settled_frame_is_the_apps_picture_at_the_camera_asked() {
    /// Pixels allowed to differ by more than 24 per channel between two settled frames of one
    /// camera: the plants' wind and the water's motion on a small world.
    const SAME_OFF: f64 = 0.05;
    let _device = cubarium::sink::gpu::GpuShutdownGuard;
    if let Err(e) = cubarium_gpu::Gpu::open_with_cache_dir(None) {
        eprintln!("skipped: no GPU device: {e:#}");
        return;
    }
    let dir = std::env::temp_dir().join(format!("cubarium-hosted-capture-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let config = dir.join("capture.toml");
    std::fs::write(&config, "tilt_degrees = 30.0\npx_per_voxel = 4\nlighting = \"lit\"\ntextures = false\nvine_tiles = false\n[light]\nsky_fade_s = 0.2\n").unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let (w, f, a) = world();
    let mut live = Live::open(&config, &root, SIZE, w, f, a, false).expect("the app's renderer and a session");
    let tick = live.pause_at(None, Duration::from_secs(60)).expect("paused at the installed tick");
    // The first free frame waits for the render core's pipelines. RENDER-FAST: on a cold driver
    // cache that build took 135 s on wardian's 3070 beside the render check's other tests
    // (RENDER-PAR-b), past the 120 s this waited, so the test failed with nothing wrong; the
    // capture tool itself waits 600 s (`hosted_capture` main).
    live.first_frame(Duration::from_secs(600)).expect("a free frame of the installed world");
    live.run_for(1.0).expect("frames");
    let settle = |l: &mut Live| l.settled(Duration::from_millis(400), Duration::from_millis(400), Duration::from_secs(30));
    let framed = settle(&mut live).expect("the framed view");
    let home = live.host.free_camera().expect("the framed camera");
    for (name, shot) in [
        ("east", Shot { focus: [23.0, 4.0, 12.0], yaw_deg: 60.0, pitch_deg: 30.0, across: 40.0, perspective: false }),
        ("north", Shot { focus: [20.0, 3.0, 10.0], yaw_deg: 200.0, pitch_deg: 50.0, across: 28.0, perspective: false }),
    ] {
        let want = shot.camera(SIZE);
        live.aim(&want).expect("the free camera takes the shot");
        let tool = settle(&mut live).expect("the tool's settled frame");
        let shown = live.host.free_shown_camera().expect("a drawn camera");
        assert!(live::close(&shown, &want, 0.02), "{name}: drawn at {shown:?}, asked {want:?}");
        let world = drawn(&tool.rgba, tool.width);
        assert!(world > 0.05, "{name}: the frame draws the world ({:.1} % of pixels off the sky's rows)", world * 100.0);
        assert!(tool.free && (tool.width, tool.height) == SIZE && tool.tick == tick, "{name}: a free frame of the paused tick ({}, {}x{}, tick {})", tool.free, tool.width, tool.height, tool.tick);
        // The app shows that camera with the same picture however it got there: away to the
        // framed view and back.
        live.aim(&home).expect("back to the framed view");
        settle(&mut live).expect("the framed view again");
        live.aim(&want).expect("the shot again");
        let app = settle(&mut live).expect("the app's frame");
        let same = off(&tool.rgba, &app.rgba, 24);
        assert!(same < SAME_OFF, "{name}: the tool's frame differs from the app's in {:.1} % of its pixels", same * 100.0);
        // And the shot moved the picture (the aim is not a no-op).
        let moved = off(&framed.rgba, &tool.rgba, 24);
        assert!(moved > 0.2, "{name}: the shot's picture differs from the framed view in only {:.1} %", moved * 100.0);
    }
    live.close();
    let _ = std::fs::remove_dir_all(&dir);
}

/// The real session save/load and install commands reach the live pack thread
/// and presenter. A known raised slab changes every floor pick in a top-down
/// crop. Reloading restores the low floor, including its material.
#[test]
fn one_light_live_session_reloads_the_saved_floor_after_replacement() {
    use cubarium_gpu::wgpu_backend::mesh_core::ShadeCap;
    use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, Primary};
    use cubarium_session::{Prepared, SimParams};

    let _device = cubarium::sink::gpu::GpuShutdownGuard;
    let dir = std::env::temp_dir().join(format!("one-light-session-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let config = dir.join("scene.toml");
    std::fs::write(&config, "px_per_voxel = 4\nlighting = \"lit\"\ntextures = false\nvine_tiles = false\n[light]\nshade_cap_texels = 1\none_light_full_px = 0.8\nsky_fade_s = 0.0\n").unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let floor = |height, material| {
        let c = Config { width: 48, height: 16, depth: 24, topology: Topology::Ring, ..Default::default() };
        let mut w = World::empty(c.clone());
        for x in 0..i64::from(c.width) {
            for z in 0..c.depth {
                for y in 0..=height {
                    w.apply(Command::SetMaterial { x, y, z, material: if y == 0 { Material::Bedrock } else { material } });
                }
            }
        }
        (w, Flora::new(FloraConfig::default()), Fauna::new(FaunaConfig::default()))
    };
    let (w, f, a) = floor(2, Material::Soil);
    let size = (47, 31);
    let mut live = Live::open(&config, &root, size, w, f, a, false).unwrap();
    let limit = Duration::from_secs(30);
    // The first frame also waits for the render core's pipelines, which compile for over a
    // minute on a cold cache with the host busy (63 s seen); later frames reuse them.
    let first = Duration::from_secs(240);
    let saved = dir.join("saved");
    let mut initial = None;
    let mut smooth_initial: [Option<Vec<[u32; 4]>>; 2] = [None, None];
    for (index, height) in [2, 6, 2].into_iter().enumerate() {
        if index > 0 {
            live.latest = None;
            live.generation += 1; // Reject any old generation already in the mailbox.
            if index == 1 {
                let (world, flora, fauna) = floor(height, Material::Rock);
                live.session.install(Prepared { world, flora, fauna, label: "raised slab".into(), exec: SimParams::default() });
            } else {
                live.session.load_blocking(&saved, limit).expect("session loaded the saved floor");
            }
            live.session.console("p on");
        }
        let frame = live.settled(Duration::ZERO, Duration::ZERO, if index == 0 { first } else { limit }).expect("free frame of this generation");
        assert_eq!(frame.generation, (index+1) as u64);
        live.pause_at(None, limit).unwrap();
        if index == 0 { live.session.save_blocking(&saved, limit).expect("session saved the low floor"); }
        // The frozen frame hands over the look the last frame drew (Smooth, the default): the
        // one- to eight-sample rows ask for single centred frames by name, with no resolve.
        live.host.with_frozen_free_frame(|gpu, renderer, core, mut look| {
            look.water = false;
            look.life = false;
            look.haze = false;
            let smooth = look.temporal.expect("the app's default draws through the resolve");
            look.temporal = None;
            let s = renderer.params().s as f32;
            let view = CoreCamera::orthographic([24.03125, 4.0, 12.046875], 0.0, 90.0, size.1 as f32 / (s * 0.5)).view(size);
            for samples in [1, 4, 8] {
                look.primary = Primary::Mesh { samples };
                core.use_configured_shade_cap();
                let (rgba, _) = core.render(gpu, renderer, &view, look, size)?;
                let surface = core.read_surface(gpu)?;
                core.set_shade_cap(ShadeCap::OFF);
                let (exact, _) = core.render(gpu, renderer, &view, look, size)?;
                assert!(surface == core.read_surface(gpu)?, "session generation {index}, {samples}x: picks changed");
                for hit in &surface {
                    assert_eq!((hit[1] & 7, (hit[0] >> 12) & 511), (1, height), "expected slab top");
                }
                // The hosted sky and weather also contribute to lighting on
                // an untextured floor. Compare the far frame with unused exchange
                // storage on the same frozen world, pose and presentation clock.
                core.release_targets();
                core.use_configured_shade_cap();
                let (cold, _) = core.render(gpu, renderer, &view, look, size)?;
                let different = |a: &[u8], b: &[u8]| a.chunks_exact(4).zip(b.chunks_exact(4)).filter(|(p,q)| p != q).count();
                eprintln!("generation {index}, {samples}x: {} far pixels differ from exact; {} from cold",
                    different(&rgba, &exact), different(&rgba, &cold));
                assert!(rgba == cold, "generation {index}, {samples}x: stale colour after session install");
                assert!(surface == core.read_surface(gpu)?);
                if samples == 4 {
                    match index {
                        0 => initial = Some(surface),
                        1 => assert!(initial.as_ref() != Some(&surface)),
                        _ => assert!(initial.as_ref() == Some(&surface), "load did not restore the original picks"),
                    }
                }
            }
            // RESOLVE-DEFAULT: Smooth at 67 % and 50 %. A resolve started afresh draws its
            // first frame centred: its picks are the same on a second start and with the
            // shade cap off, every one names the slab's top, the generation reloaded names
            // what the first did, and a frame drawn after the targets are dropped (the
            // history with them) equals the first: nothing of an earlier frame, session or
            // world reaches it.
            for ratio in [1.5f32, 2.0] {
                let look = cubarium_gpu::wgpu_backend::render_core::CoreLook {
                    primary: Primary::Mesh { samples: 1 },
                    temporal: Some(cubarium_gpu::wgpu_backend::render_core::temporal::Settings { render_ratio: ratio, ..smooth }),
                    ..look
                };
                core.reset_history();
                core.use_configured_shade_cap();
                let (rgba, _) = core.render(gpu, renderer, &view, look, size)?;
                let surface = core.read_surface(gpu)?;
                assert_eq!(surface.len(), (size.0 * size.1) as usize, "ratio {ratio}: one pick an output pixel");
                for hit in &surface {
                    assert_eq!((hit[1] & 7, (hit[0] >> 12) & 511), (1, height), "ratio {ratio}: expected slab top");
                }
                core.reset_history();
                core.set_shade_cap(ShadeCap::OFF);
                core.render(gpu, renderer, &view, look, size)?;
                assert!(surface == core.read_surface(gpu)?, "session generation {index}, Smooth at ratio {ratio}: picks changed");
                core.release_targets();
                core.use_configured_shade_cap();
                let (cold, _) = core.render(gpu, renderer, &view, look, size)?;
                assert!(rgba == cold, "generation {index}, Smooth at ratio {ratio}: stale colour after session install");
                assert!(surface == core.read_surface(gpu)?);
                let slot = if ratio == 1.5 { &mut smooth_initial[0] } else { &mut smooth_initial[1] };
                match index {
                    0 => *slot = Some(surface),
                    1 => assert!(slot.as_ref() != Some(&surface)),
                    _ => assert!(slot.as_ref() == Some(&surface), "Smooth at ratio {ratio}: load did not restore the original picks"),
                }
            }
            Ok(())
        }).unwrap();
    }
    live.close();
    std::fs::remove_dir_all(dir).unwrap();
}
