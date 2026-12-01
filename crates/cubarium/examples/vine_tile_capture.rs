//! `vine_tile_capture` (VINE-CHECK): does the app's picture show the latticevine? A saved
//! world runs through the hosted renderer the Godot app drives, headless, with a config's
//! `vine_tiles` as written or forced off, and one picture is written: the free camera (as the
//! app opens a world: `set_core_only`) aimed at the densest clear patch of covered faces, or
//! the fixed view (`--fixed`). No window is ever opened.
//!
//! ```text
//! cargo run --release -p cubarium --example vine_tile_capture -- --load DIR --out FILE.png \
//!     [--config config/desktop/terrarium.toml] [--tiles on|off|config] [--fixed] \
//!     [--no-vines] [--count-only | --count-frame] [--size 960x640] [--zoom 40] [--pitch 20]
//!     [--fixed-scale PX]
//! ```
//!
//! `--load` (left out: a small built ring, [`fixture`]) is a saved state: `world.voxel`/`flora.bin`/`fauna.bin`, or the app's
//! `world-<tick>.voxel`/`flora-<tick>.bin`/`fauna-<tick>.bin`. `--no-vines` clears every
//! vine first (the picture the vine is compared with). `--count-only` prints the covered
//! faces and the chosen view and opens no device. The simulation is paused at once.
//! `--fixed-scale` aims at a face visible in the fixed strip at PX pixels per voxel.
//! With `--fixed` it draws a centered crop through the headless strip renderer,
//! including on saves that the app can only show through the free camera.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};

use cubarium::sink::gpu::voxel::hosted::{Hosted, HostedOptions};
use cubarium::sink::gpu::voxel::{VoxelGpuSink, VoxelGpuSinkOptions};
use cubarium::voxel::{VoxelConfig, project::Projection, textures::Image};
use cubarium_session::{Prepared, Session, SessionOptions, SimParams};
use cubarium_voxel::World;
use cubarium_voxel_flora::{FaceDir, Flora};

fn read_state(dir: &Path) -> Result<(World, Flora, cubarium_voxel_fauna::Fauna)> {
    let named = |stem: &str, ext: &str| -> Result<PathBuf> {
        let plain = dir.join(format!("{stem}.{ext}"));
        if plain.is_file() {
            return Ok(plain);
        }
        for e in std::fs::read_dir(dir)? {
            let p = e?.path();
            let n = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if n.starts_with(&format!("{stem}-")) && n.ends_with(&format!(".{ext}")) {
                return Ok(p);
            }
        }
        bail!("no {stem}.{ext} in {}", dir.display())
    };
    let world = std::fs::read(named("world", "voxel")?)?;
    let flora = std::fs::read(named("flora", "bin")?)?;
    let fauna = std::fs::read(named("fauna", "bin")?)?;
    cubarium_voxel_sim::saved::decode(&world, &flora, &fauna, &[]).map_err(anyhow::Error::msg)
}

fn normal(d: FaceDir) -> Option<(i64, i64)> {
    match d {
        FaceDir::PosX => Some((1, 0)),
        FaceDir::NegX => Some((-1, 0)),
        FaceDir::PosZ => Some((0, 1)),
        FaceDir::NegZ => Some((0, -1)),
        _ => None,
    }
}

/// The free camera's yaw (degrees from +z toward +x) looking straight at a face of `d`.
fn yaw_for(d: FaceDir) -> f32 {
    match d {
        FaceDir::NegZ => 0.0,
        FaceDir::PosZ => 180.0,
        FaceDir::NegX => 90.0,
        _ => -90.0,
    }
}

/// `--load` left out: a small ring (48 x 16 x 16) with a rock wall across it, its front
/// (the face looking at the fixed view, -z) covered by a row of latticevines, one rooted at
/// every column of the wall.
fn fixture() -> (World, Flora, cubarium_voxel_fauna::Fauna) {
    use cubarium_voxel::{Command, Config, Material};
    use cubarium_voxel_flora::{Face, FloraConfig, Site, VineSeed};
    let c = Config { width: 48, height: 16, depth: 16, ..Config::default() };
    let mut world = World::empty(c.clone());
    let set = |world: &mut World, x: u32, y: u32, z: u32, material| world.apply(Command::SetMaterial { x: x.into(), y, z, material });
    for z in 0..c.depth {
        for x in 0..c.width {
            for (y, m) in [(0, Material::Bedrock), (1, Material::Rock), (2, Material::Soil)] {
                set(&mut world, x, y, z, m);
            }
        }
    }
    for x in 8..40 {
        for y in 3..10 {
            set(&mut world, x, y, 8, Material::Rock);
        }
    }
    let mut flora = Flora::new(FloraConfig::default());
    let mut seeded = 0;
    for x in 10..38 {
        let seed = VineSeed { root: Site { x, y: 2, z: 7 }, first: Face::new(x, 3, 8, FaceDir::NegZ), reserve: 20.0, lineage: None };
        seeded += usize::from(flora.seed_vine(&world, seed).is_some());
    }
    println!("vine_tile_capture: fixture with {seeded} vines seeded");
    (world, flora, cubarium_voxel_fauna::Fauna::new(Default::default()))
}

fn fixed_crop(
    cfg: &VoxelConfig,
    mut proj: Projection,
    world: &World,
    flora: &Flora,
    fauna: &cubarium_voxel_fauna::Fauna,
    focus: [f32; 3],
    size: (u32, u32),
) -> Result<Image> {
    let full_height = u32::from(proj.raster_h);
    proj.raster_w = u16::try_from(size.0)?;
    proj.raster_h = u16::try_from(size.1)?;
    let x = (focus[0] * proj.s as f32 - size.0 as f32 / 2.0).round() as i32;
    let row = proj.base as f32 - focus[1] * proj.s as f32 - focus[2] * proj.rise as f32;
    let y = (row - size.1 as f32 / 2.0).round() as i32;
    let mut sink = VoxelGpuSink::new(cfg, proj, VoxelGpuSinkOptions {
        models: cubarium::voxel::load_models(cfg),
        ..Default::default()
    })?;
    ensure!(sink.stage_world(world, flora, fauna), "the strip renderer refused its first pack");
    sink.set_view_x(x);
    sink.renderer_mut().set_view_y(y, full_height);
    sink.set_clock(world.tick(), 0.0);
    sink.render()?;
    Ok(Image { w: size.0, h: size.1, rgba: sink.read_raster()? })
}

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let (mut load, mut out, mut config) = (None::<PathBuf>, None::<PathBuf>, PathBuf::from("config/desktop/terrarium.toml"));
    let (mut tiles, mut fixed, mut no_vines, mut count_only) = ("config".to_string(), false, false, false);
    let mut count_frame = false;
    let (mut size, mut zoom, mut pitch) = ((960u32, 640u32), 40.0f32, 20.0f32);
    let mut fixed_scale = None;
    let mut it = std::env::args().skip(1);
    while let Some(k) = it.next() {
        let mut v = || it.next().with_context(|| format!("{k} needs a value"));
        match k.as_str() {
            "--load" => load = Some(PathBuf::from(v()?)),
            "--out" => out = Some(PathBuf::from(v()?)),
            "--config" => config = PathBuf::from(v()?),
            "--tiles" => tiles = v()?,
            "--fixed" => fixed = true,
            "--no-vines" => no_vines = true,
            "--count-only" => count_only = true,
            "--count-frame" => count_frame = true,
            "--size" => {
                let s = v()?;
                let (w, h) = s.split_once('x').context("--size WxH")?;
                size = (w.parse()?, h.parse()?);
            }
            "--zoom" => zoom = v()?.parse()?,
            "--pitch" => pitch = v()?.parse()?,
            "--fixed-scale" => {
                let scale: u32 = v()?.parse()?;
                ensure!((1..=64).contains(&scale), "--fixed-scale must be in 1..=64");
                fixed_scale = Some(scale);
            }
            _ => bail!("unexpected argument {k}"),
        }
    }
    let root = std::env::current_dir()?;
    let (world, mut flora, fauna) = match &load {
        Some(dir) => read_state(dir)?,
        None => fixture(),
    };
    let load = load.unwrap_or_else(|| PathBuf::from("fixture"));

    // The covered faces, and the side face with the most covered side faces of its direction
    // within 3 voxels whose air runs clear for 24 voxels along its normal.
    let c = world.config().clone();
    let config = root.join(config);
    let config_text = std::fs::read_to_string(&config)?;
    let mut strip_cfg: VoxelConfig = toml::from_str(&config_text)?;
    strip_cfg.sim.world = c.clone();
    let strip = fixed_scale
        .map(|s| Projection::new(strip_cfg.tilt_degrees, s, 0, &c))
        .transpose()?;
    let draws = flora.view().cover.draw();
    let mut by_dir = std::collections::BTreeMap::<String, usize>::new();
    for d in &draws {
        *by_dir.entry(format!("{:?}", d.face.dir)).or_default() += 1;
    }
    println!(
        "vine_tile_capture: world {}x{}x{} {:?}, tick {}; {} vines, {} covered faces {:?}",
        c.width, c.height, c.depth, c.topology, world.tick(), flora.view().cover.vines().len(), draws.len(), by_dir
    );
    let wv = world.view();
    let clear = |x: i64, y: u32, z: i64, n: (i64, i64)| {
        (1..=24).all(|k| {
            let (xx, zz, d) = (x + n.0 * k, z + n.1 * k, i64::from(c.depth));
            // Past a ring's front or back the air is open; a torus wraps.
            let zz = match (zz < 0 || zz >= d, c.topology.wraps_z()) {
                (false, _) => zz,
                (true, true) => zz.rem_euclid(d),
                (true, false) => return true,
            };
            !wv.is_solid(xx, y, zz as u32) && !wv.is_solid(xx, y + 1, zz as u32)
        })
    };
    let side: Vec<_> = draws.iter().filter(|d| normal(d.face.dir).is_some()).collect();
    let mut best: Option<(usize, &cubarium_voxel_flora::FaceDraw)> = None;
    for d in &side {
        let f = d.face;
        let n = normal(f.dir).unwrap();
        if f.y + 1 >= c.height || !clear(i64::from(f.x), f.y, i64::from(f.z), n) {
            continue;
        }
        if let Some(proj) = strip {
            // The strip sees NegZ fronts. Along its center ray, avoid rock fronts
            // and caps in every slab before this face.
            let ray = |z| f.y as f32 + 0.5 + (f.z - z) as f32 * proj.rise as f32 / proj.s as f32;
            if f.dir != FaceDir::NegZ || f.z == 0 || (0..f.z).any(|z| {
                [ray(z), ray(z + 1)].into_iter().any(|y| {
                    let y = y.floor() as u32;
                    y < c.height && wv.is_solid(i64::from(f.x), y, z)
                })
            }) {
                continue;
            }
        }
        let near = side
            .iter()
            .filter(|e| e.face.dir == f.dir && e.face.x.abs_diff(f.x) <= 3 && e.face.y.abs_diff(f.y) <= 3 && e.face.z.abs_diff(f.z) <= 3)
            .count();
        if best.is_none_or(|(b, _)| near > b) {
            best = Some((near, d));
        }
    }
    let Some((near, target)) = best else { bail!("no covered side face with clear air in front") };
    let f = target.face;
    let n = normal(f.dir).unwrap();
    let focus = [f.x as f32 + 0.5 + 0.5 * n.0 as f32, f.y as f32 + 0.5, f.z as f32 + 0.5 + 0.5 * n.1 as f32];
    let yaw = yaw_for(f.dir);
    println!("vine_tile_capture: target face {f:?} ({near} covered faces of its side within 3), focus {focus:?}, yaw {yaw}");
    if count_only {
        return Ok(());
    }
    let out = out.context("--out FILE.png")?;
    ensure!(!count_frame || !fixed, "--count-frame needs the free camera");

    // The config as written, or with `vine_tiles` forced.
    let config = if tiles == "config" {
        config
    } else {
        let on = match tiles.as_str() {
            "on" => true,
            "off" => false,
            _ => bail!("--tiles on|off|config"),
        };
        strip_cfg.vine_tiles = on;
        let mut lines: Vec<String> = config_text.lines().filter(|l| !l.trim_start().starts_with("vine_tiles")).map(str::to_string).collect();
        let at = lines.iter().position(|l| l.trim_start().starts_with('[')).unwrap_or(lines.len());
        lines.insert(at, format!("vine_tiles = {on}"));
        let p = out.with_extension("toml");
        std::fs::write(&p, lines.join("\n") + "\n")?;
        p
    };
    if no_vines {
        let roots: Vec<_> = flora.view().cover.vines().iter().map(|v| v.root).collect();
        for r in roots {
            flora.clear_vines_at(r);
        }
        println!("vine_tile_capture: vines cleared, {} covered faces left", flora.view().cover.draw().len());
    }
    if fixed && let Some(proj) = strip {
        let img = fixed_crop(&strip_cfg, proj, &world, &flora, &fauna, focus, size)?;
        println!("vine_tile_capture: fixed strip crop {}x{}, tick {}, scale {} px/voxel", size.0, size.1, world.tick(), proj.s);
        cubarium::voxel::textures::write_png(&out, &img)?;
        return Ok(());
    }

    let session = Session::new(SessionOptions { feed: false, ..Default::default() });
    let hosted = Hosted::new(HostedOptions { config, root: root.clone(), screen: size, fps: 60.0, highlight_mix: 0.4 })?;
    session.set_hook(Some(hosted.hook()));
    if !fixed {
        // As the app's world view does before its world (APP-LOCKED-ORTHO).
        hosted.set_core_only(true);
        hosted.free_set_size(size);
        println!("vine_tile_capture: render-core-only sink, vine_tiles = {}", strip_cfg.vine_tiles);
    }
    session.install(Prepared { world, flora, fauna, label: format!("vine_tile_capture {}", load.display()), exec: SimParams::default() });
    session.command(cubarium_observatory::Command::Pause);

    let t0 = Instant::now();
    let deadline = t0 + Duration::from_secs(60);
    let (mut aimed, mut settled_at, mut last) = (false, None::<Instant>, None);
    let mut count_asked = false;
    while Instant::now() < deadline {
        if let Some(e) = hosted.error() {
            bail!("the renderer failed: {e}");
        }
        let Some(fr) = hosted.take_frame() else {
            // A still world stops being redrawn once its lighting is in.
            if settled_at.is_some_and(|s| s.elapsed() > Duration::from_secs(3)) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
            continue;
        };
        if fr.generation == 0 || fr.free == fixed {
            hosted.recycle(fr);
            continue;
        }
        if !fixed && !aimed {
            if let Some(cam) = hosted.free_camera() {
                hosted.free_orbit(yaw - cam.yaw_deg, pitch - cam.pitch_deg);
                hosted.free_set_focus(focus);
                let cam = hosted.free_camera().unwrap();
                hosted.free_zoom(zoom / cam.zoom);
                let cam = hosted.free_camera().unwrap();
                println!("vine_tile_capture: camera {cam:?}");
                if (cam.zoom - zoom).abs() > 1.0 {
                    hosted.free_zoom(cam.zoom / zoom);
                    println!("vine_tile_capture: zoom the other way: {:?}", hosted.free_camera().unwrap());
                }
                aimed = true;
            }
            hosted.recycle(fr);
            continue;
        }
        let now = Instant::now();
        if count_frame && !count_asked && fr.lighting_ready
            && hosted.free_shown_camera() == hosted.free_camera()
        {
            hosted.free_count_still();
            count_asked = true;
        }
        if fr.lighting_ready && settled_at.is_none() {
            settled_at = Some(now);
        }
        let done = settled_at.is_some_and(|s| now - s > Duration::from_secs(3));
        if let Some(old) = last.replace(fr) {
            hosted.recycle(old);
        }
        if done {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let fr = last.context("no frame")?;
    if count_frame {
        let c = hosted.free_take_counts().context("no counted free frame")?;
        println!(
            "vine_tile_capture: {} plant instances in {} laps, {} plant fragments, {} extra light jobs",
            c.life.plant_instances, c.life.plant_laps, c.plant_frags, c.jobs
        );
    }
    println!(
        "vine_tile_capture: frame {}x{} free {} tick {} lighting_ready {} after {:.1} s; shown camera {:?}",
        fr.width, fr.height, fr.free, fr.tick, fr.lighting_ready, t0.elapsed().as_secs_f64(), hosted.free_shown_camera()
    );
    if !fixed && let Some(p) = hosted.free_world_screen(focus) {
        println!("vine_tile_capture: focus at picture pixel {p:?}");
    }
    let img = cubarium::voxel::textures::Image { w: fr.width, h: fr.height, rgba: fr.rgba.clone() };
    cubarium::voxel::textures::write_png(&out, &img)?;
    hosted.recycle(fr);
    session.set_hook(None);
    session.close();
    drop(hosted);
    Ok(())
}
