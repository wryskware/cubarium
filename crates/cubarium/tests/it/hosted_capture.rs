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
    live.first_frame(Duration::from_secs(120)).expect("a free frame of the installed world");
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
