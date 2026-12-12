//! `bloomcrown_fruit_capture`: the bloomcrown's fruit (BLOOMCROWN-FRUIT look) drawn through
//! its crop, headless, for Wrysk's eye and the frame cost.
//!
//! ```text
//! cargo run -p cubarium --release --example bloomcrown_fruit_capture -- MODE OUT [--px N] [--scale N]
//! ```
//!
//! - `cpu OUT.png`: the CPU presenter's picture of one bloomcrown per stage (a check of the
//!   stamp's cells; no GPU).
//! - `probe OUT_DIR`: one tiny GPU frame of the meadow (`probe.png`), the first GPU step.
//! - `stills OUT_DIR`: one bloomcrown close up, settled in each stage (`stage-<name>.png`),
//!   and a frame partway through the fruit's fall (`stage-falling.png`).
//! - `cycle OUT.mp4`: a meadow patch of 15 bloomcrowns through one crop, each a moment
//!   out of step with the next: rest, flower, the set, swelling, ripe, the fall, the rest,
//!   the next flowering (with the one bare tick between). x264 yuv444p crf 12.
//! - `timing OUT.txt`: a full meadow (576 adults), every crown bare and then every crown
//!   with a full ripe fruit: the walk's and the plant pass's GPU milliseconds a frame, the
//!   plant cells, and the CPU's restage of every stand.
//!
//! Nothing is simulated: the crop each frame draws is set on a copy of the stands the
//! renderer reads (a capture's script, not the sim's state). The sim clock runs at 20 ticks a
//! second of capture time and the presenter's clock with it, so every fade is the
//! renderer's own at its defaults (`[plants] grow_s`, `foliage_fade_s`, `[light]
//! colour_fade_s`, `emit_fade_s`). Lit tier, plants as models. No window is opened.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

use cubarium::sink::gpu::{VoxelGpuSink, VoxelGpuSinkOptions};
use cubarium::voxel::figure::PlantDraw;
use cubarium::voxel::model::ModelLibrary;
use cubarium::voxel::present::VoxelPresenter;
use cubarium::voxel::project::Projection;
use cubarium::voxel::{Lighting, OrganismLook, VoxelConfig};
use cubarium_render::Canvas;
use cubarium_surface::{Scale, Topology};
use cubarium_voxel::{Command as VoxelCommand, Config, Material, World};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{
    Command as FloraCommand, Crop, CropPhase, CrownCache, Flora, FloraConfig, FloraView, Species, Stand,
};

const VOXEL_M: f64 = 0.125;
const FPS: u32 = 60;
const HZ: f64 = cubarium_voxel::TICK_HZ as f64;

/// The stage a scripted stand is in, with its fruit as a share of the cap.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Look {
    Bare,
    Flower,
    /// Fruit hanging, and the set it is heading for.
    Swelling { fill: f64, set: f64 },
    Ripe { fill: f64 },
    /// Resting, with the rest still to go as a share of the species' mean rest.
    Spent { rest: f64 },
}

/// `s` (a copy of a live stand) set to draw `look`: full foliage, full moisture.
fn scripted(mut s: Stand, fc: &FloraConfig, look: Look) -> Stand {
    let sc = fc.species(s.species);
    s.moisture = 1.0;
    let want = sc.alpha * s.wood;
    let k = if s.foliage > 0.0 { want / s.foliage } else { 0.0 };
    for v in &mut s.layer_stock {
        *v *= k;
    }
    s.foliage = want;
    let cap = sc.fruit_cap;
    s.crop = Crop::default();
    s.fruit = 0.0;
    s.fruit_rest_s = 0.0;
    s.nectar = 0.0;
    match look {
        Look::Bare => {}
        Look::Flower => {
            s.crop = Crop { phase: CropPhase::Flower, flower_left_s: 60.0, visits: 0, to_make: 0.0 };
            s.nectar = sc.nectar_cap;
        }
        Look::Swelling { fill, set } => {
            s.fruit = fill * cap;
            s.crop = Crop { phase: CropPhase::Fruit, flower_left_s: 0.0, visits: 3, to_make: ((set - fill) * cap).max(1e-9) };
        }
        Look::Ripe { fill } => {
            s.fruit = fill * cap;
            s.crop = Crop { phase: CropPhase::Fruit, flower_left_s: 0.0, visits: 3, to_make: 0.0 };
        }
        Look::Spent { rest } => s.fruit_rest_s = (rest * sc.fruit_rest_s).max(1e-6),
    }
    s
}

/// The meadow cycle's script, capture seconds from the plant's own start: rest 2 s, flower
/// 3 s, the set and swelling 9 s, ripe 4 s, the fall, spent 4 s (the rest running down, so
/// the crown grows back), one bare tick, flower.
fn cycle_look(t: f64, set: f64) -> Look {
    let smooth = |x: f64| x * x * (3.0 - 2.0 * x);
    match t {
        t if t < 2.0 => Look::Bare,
        t if t < 5.0 => Look::Flower,
        t if t < 14.0 => Look::Swelling { fill: set * smooth(((t - 5.0) / 9.0).clamp(0.0, 1.0)), set },
        t if t < 18.0 => Look::Ripe { fill: set },
        t if t < 22.0 => Look::Spent { rest: (1.0 - (t - 18.0) / 4.0).clamp(0.0, 1.0) },
        t if t < 22.0 + 1.0 / HZ => Look::Bare,
        _ => Look::Flower,
    }
}
const CYCLE_S: f64 = 26.0;
/// The stage names over the leading plant's script, for the video's header.
const CYCLE_LABELS: [(f64, f64, &str); 6] = [
    (0.0, 2.0, "rest (bare)"),
    (2.0, 5.0, "flower"),
    (5.0, 14.0, "set, swelling"),
    (14.0, 18.0, "ripe"),
    (18.0, 22.0, "fall, spent (crown grows back)"),
    (22.0, CYCLE_S, "bare tick, flower"),
];

fn flat_world(width: u32, height: u32, depth: u32) -> World {
    let cfg = Config { width, height, depth, voxel_m: VOXEL_M, ..Config::default() };
    let mut w = World::empty(cfg.clone());
    for z in 0..depth {
        for x in 0..i64::from(width) {
            for y in 0..2 {
                let material = if y == 0 { Material::Bedrock } else { Material::Soil };
                w.apply(VoxelCommand::SetMaterial { x, y, z, material });
            }
        }
    }
    w
}

/// Adult bloomcrowns seeded at `sites`.
fn bloomcrowns(w: &World, fc: &FloraConfig, sites: &[(i64, u32)]) -> Result<Flora> {
    let mut flora = Flora::new(fc.clone());
    let wood = fc.species(Species::Bloomcrown).wood_max;
    for &(x, z) in sites {
        anyhow::ensure!(
            flora.apply(w, FloraCommand::Seed { x, z, species: Species::Bloomcrown, wood }),
            "could not seed a bloomcrown at ({x}, {z})"
        );
    }
    Ok(flora)
}

fn base_cfg(w: &World, px: u32) -> VoxelConfig {
    let mut cfg = VoxelConfig {
        sim: cubarium_session::SimParams { world: w.config().clone(), ..Default::default() },
        raster_height: 0,
        px_per_voxel: px,
        organisms: OrganismLook::Models,
        textures: false,
        lighting: Lighting::Lit,
        ..VoxelConfig::default()
    };
    cfg.figures.plants = PlantDraw::Models;
    cfg
}

struct Gpu {
    sink: VoxelGpuSink,
    fauna: Fauna,
    w: u32,
    h: u32,
    t0: Instant,
}

impl Gpu {
    fn new(w: &World, px: u32, models: &Arc<ModelLibrary>) -> Result<Gpu> {
        let cfg = base_cfg(w, px);
        let proj = Projection::new(cfg.tilt_degrees, px, 0, w.config())?;
        let sink = VoxelGpuSink::new(&cfg, proj, VoxelGpuSinkOptions { models: Some(models.clone()), ..Default::default() })?;
        Ok(Gpu { sink, fauna: Fauna::new(FaunaConfig::default()), w: u32::from(proj.raster_w), h: u32::from(proj.raster_h), t0: Instant::now() })
    }

    /// Stage `stands` at `tick` with the presenter's clock at `t` seconds and draw.
    fn frame(&mut self, w: &World, flora: &Flora, stands: &[Stand], tick: u64, t: f64, restage: bool) -> Result<()> {
        self.sink.set_presenter_clock(Some(self.t0 + Duration::from_secs_f64(t)));
        self.sink.set_clock(tick, (t * HZ).fract());
        if !restage {
            return self.sink.render();
        }
        let view = FloraView { stands: stands.into(), crowns: CrownCache::none(), ..flora.view() };
        let mut wv = w.view();
        wv.tick = tick;
        let started = Instant::now();
        loop {
            let staged = self.sink.stage_view(&wv, view, self.fauna.view());
            self.sink.render()?;
            if staged && !self.sink.light_pending() {
                return Ok(());
            }
            if started.elapsed().as_secs() > 60 {
                bail!("the sky plane never arrived");
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn rgb(&self) -> Result<Vec<u8>> {
        let rgba = self.sink.read_raster()?;
        Ok(rgba.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect())
    }
}

fn write_png(out: &Path, w: u32, h: u32, rgb: &[u8], scale: u32) -> Result<()> {
    let mut big = vec![0u8; (w * scale * h * scale * 3) as usize];
    for y in 0..h * scale {
        for x in 0..w * scale {
            let s = (((y / scale) * w + x / scale) * 3) as usize;
            let d = ((y * w * scale + x) * 3) as usize;
            big[d..d + 3].copy_from_slice(&rgb[s..s + 3]);
        }
    }
    let file = std::fs::File::create(out).with_context(|| format!("{}", out.display()))?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w * scale, h * scale);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(&big)?;
    Ok(())
}

/// The stills' stages, in order, each with its file name.
fn still_stages() -> Vec<(&'static str, Look)> {
    vec![
        ("bare", Look::Bare),
        ("flower", Look::Flower),
        ("set", Look::Swelling { fill: 0.0, set: 1.0 }),
        ("swelling", Look::Swelling { fill: 0.45, set: 1.0 }),
        ("ripe", Look::Ripe { fill: 1.0 }),
        ("ripe-small", Look::Ripe { fill: 0.2 }),
        ("spent", Look::Spent { rest: 0.5 }),
    ]
}

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let mut args = std::env::args().skip(1);
    let mode = args.next().context("usage: bloomcrown_fruit_capture MODE OUT [--px N] [--scale N]")?;
    let out = PathBuf::from(args.next().context("OUT")?);
    let (mut px, mut scale) = (None, None);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--px" => px = Some(args.next().context("--px N")?.parse::<u32>()?),
            "--scale" => scale = Some(args.next().context("--scale N")?.parse::<u32>()?),
            _ => bail!("unexpected argument {a}"),
        }
    }
    let fc = FloraConfig::default();
    let models = Arc::new(ModelLibrary::load(&VoxelConfig::default().models_dir, VOXEL_M).context("the baked models")?);
    match mode.as_str() {
        "cpu" => cpu(&out, &fc, models),
        "probe" => {
            std::fs::create_dir_all(&out)?;
            let (w, flora) = meadow(&fc)?;
            let mut g = Gpu::new(&w, px.unwrap_or(1), &models)?;
            let stands: Vec<Stand> =
                flora.view().stands.iter().map(|s| scripted(*s, &fc, Look::Ripe { fill: 1.0 })).collect();
            g.frame(&w, &flora, &stands, 1, 0.0, true)?;
            anyhow::ensure!(g.w <= 160 && g.h <= 120, "the probe is {}x{}, over 160x120", g.w, g.h);
            write_png(&out.join("probe.png"), g.w, g.h, &g.rgb()?, 4)?;
            println!("probe {}x{} -> {}", g.w, g.h, out.join("probe.png").display());
            Ok(())
        }
        "stills" => stills(&out, &fc, &models, px.unwrap_or(24)),
        "cycle" => cycle(&out, &fc, &models, px.unwrap_or(8), scale.unwrap_or(3)),
        "timing" => timing(&out, &fc, &models, px.unwrap_or(4)),
        _ => bail!("unknown mode {mode}: cpu, probe, stills, cycle, timing"),
    }
}

/// The meadow patch: 15 adults in three rows of five, 6 voxels apart.
fn meadow(fc: &FloraConfig) -> Result<(World, Flora)> {
    let w = flat_world(34, 16, 15);
    let mut sites = Vec::new();
    for z in [3u32, 7, 11] {
        for i in 0..5 {
            sites.push((5 + 6 * i64::from(i) + i64::from(z % 2), z));
        }
    }
    let flora = bloomcrowns(&w, fc, &sites)?;
    Ok((w, flora))
}

fn cpu(out: &Path, fc: &FloraConfig, models: Arc<ModelLibrary>) -> Result<()> {
    let stages = still_stages();
    let w = flat_world(6 * stages.len() as u32 + 2, 16, 7);
    let sites: Vec<(i64, u32)> = (0..stages.len()).map(|i| (4 + 6 * i as i64, 3)).collect();
    let flora = bloomcrowns(&w, fc, &sites)?;
    let stands: Vec<Stand> = flora
        .view()
        .stands
        .iter()
        .map(|s| {
            let i = sites.iter().position(|&(x, _)| i64::from(s.site.x) == x).unwrap_or(0);
            scripted(*s, fc, stages[i].1)
        })
        .collect();
    let cfg = VoxelConfig { px_per_voxel: 6, ..base_cfg(&w, 6) };
    let proj = Projection::new(cfg.tilt_degrees, 6, 0, w.config())?;
    let mut canvas = Canvas::new(Topology::Ring { w: proj.raster_w, h: proj.raster_h }, Scale::ONE);
    let mut raster = cube_proto::Raster::black(proj.raster_w, proj.raster_h);
    let view = FloraView { stands: (&stands).into(), crowns: CrownCache::none(), ..flora.view() };
    VoxelPresenter::new(cfg, proj).with_models(Some(models)).draw_with_fauna(&w.view(), view, None, &mut canvas);
    canvas.encode_raster(&mut raster);
    write_png(out, u32::from(proj.raster_w), u32::from(proj.raster_h), raster.as_bytes(), 3)?;
    let names: Vec<&str> = stages.iter().map(|s| s.0).collect();
    println!("{} -> {} (left to right: {})", stages.len(), out.display(), names.join(", "));
    Ok(())
}

/// One bloomcrown settled in each stage: each stage is staged 1,000 ticks and seconds after
/// the last, a jump, so the renderer draws it as it stands. Then a ripe fruit's fall, a
/// frame halfway through the plant pass's fade.
fn stills(out: &Path, fc: &FloraConfig, models: &Arc<ModelLibrary>, px: u32) -> Result<()> {
    std::fs::create_dir_all(out)?;
    let w = flat_world(9, 14, 7);
    let flora = bloomcrowns(&w, fc, &[(4, 3)])?;
    let mut g = Gpu::new(&w, px, models)?;
    let live = flora.view().stands[0];
    let mut tick = 1u64;
    // Repack beyond the configured fade, even if a clock jump did not snap the swap.
    let settle_ticks = (f64::from(base_cfg(&w, px).light.colour_fade_s).max(0.0) * HZ).ceil() as u64 + 1;
    for (name, look) in still_stages() {
        tick += 20_000;
        let t = tick as f64 / HZ;
        let stands = [scripted(live, fc, look)];
        for k in 0..=settle_ticks {
            g.frame(&w, &flora, &stands, tick + k, t + k as f64 / HZ, true)?;
        }
        tick += settle_ticks;
        write_png(&out.join(format!("stage-{name}.png")), g.w, g.h, &g.rgb()?, 1)?;
    }
    // The fall: ripe settled, then spent from the next tick, drawn 1 s into the fade.
    tick += 20_000;
    let t = tick as f64 / HZ;
    let ripe = [scripted(live, fc, Look::Ripe { fill: 1.0 })];
    for k in 0..=settle_ticks {
        g.frame(&w, &flora, &ripe, tick + k, t + k as f64 / HZ, true)?;
    }
    tick += settle_ticks;
    let t = tick as f64 / HZ;
    let spent = [scripted(live, fc, Look::Spent { rest: 1.0 })];
    g.frame(&w, &flora, &spent, tick + 1, t + 1.0 / HZ, true)?;
    let mut s = t + 1.0 / HZ;
    while s < t + 1.0 {
        s += 1.0 / f64::from(FPS);
        g.frame(&w, &flora, &spent, tick + 1, s, false)?;
    }
    write_png(&out.join("stage-falling.png"), g.w, g.h, &g.rgb()?, 1)?;
    println!("stills {}x{} -> {}", g.w, g.h, out.display());
    Ok(())
}

fn cycle(out: &Path, fc: &FloraConfig, models: &Arc<ModelLibrary>, px: u32, scale: u32) -> Result<()> {
    let (w, flora) = meadow(fc)?;
    let mut g = Gpu::new(&w, px, models)?;
    let live: Vec<Stand> = flora.view().stands.to_vec();
    // Each plant's start, a little out of step, and its set: most fully pollinated, two at
    // the floor's fifth (no visits).
    let plan: Vec<(f64, f64)> = (0..live.len())
        .map(|i| {
            let offset = ((i * 7) % live.len()) as f64 / live.len() as f64 * 1.5;
            let set = if i % 7 == 3 { 0.2 } else { 1.0 };
            (offset, set)
        })
        .collect();
    let band = 48u32;
    let (ow, oh) = (g.w * scale, g.h * scale + band);
    let font = "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf";
    let mut labels = String::new();
    for (a, b, text) in CYCLE_LABELS {
        labels.push_str(&format!(
            ",drawtext=fontfile={font}:text='{text}':x=16:y=8:fontsize=30:fontcolor=white:enable='between(t,{a},{b})'"
        ));
    }
    let filter = format!(
        "scale=iw*{scale}:ih*{scale}:flags=neighbor,pad=iw:ih+{band}:0:{band}:color=0x12101E{labels},\
         drawtext=fontfile={font}:text='bloomcrown fruit, 15 crowns, 1x':x=w-tw-16:y=12:fontsize=22:fontcolor=0xC8C8DC,\
         drawtext=fontfile={font}:text='%{{eif\\:t\\:d}} s':x=w-tw-16:y=h-34:fontsize=22:fontcolor=white"
    );
    let mut ffmpeg = std::process::Command::new("ffmpeg")
        .args(["-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s"])
        .arg(format!("{}x{}", g.w, g.h))
        .args(["-r", &FPS.to_string(), "-i", "-", "-vf", &filter])
        .args(["-c:v", "libx264", "-pix_fmt", "yuv444p", "-crf", "12", "-preset", "slow"])
        .arg(out)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .context("ffmpeg")?;
    let mut pipe = ffmpeg.stdin.take().context("ffmpeg's stdin")?;
    let n = (CYCLE_S * f64::from(FPS)).round() as u32;
    let mut staged = None;
    for frame in 0..n {
        let t = f64::from(frame) / f64::from(FPS);
        let tick = (t * HZ).floor() as u64 + 1;
        let restage = staged != Some(tick);
        let stands: Vec<Stand> = if restage {
            live.iter()
                .zip(&plan)
                .map(|(s, &(offset, set))| scripted(*s, fc, cycle_look(t - offset, set)))
                .collect()
        } else {
            Vec::new()
        };
        g.frame(&w, &flora, &stands, tick, t, restage)?;
        staged = Some(tick);
        pipe.write_all(&g.rgb()?)?;
    }
    drop(pipe);
    anyhow::ensure!(ffmpeg.wait()?.success(), "ffmpeg failed");
    println!("{n} frames, {ow}x{oh} -> {}", out.display());
    Ok(())
}

/// A full meadow, bare and then every crown ripe and full: GPU milliseconds a frame (walk
/// and plant pass), the plant cells, and the CPU restage.
fn timing(out: &Path, fc: &FloraConfig, models: &Arc<ModelLibrary>, px: u32) -> Result<()> {
    let w = flat_world(320, 16, 48);
    let mut sites = Vec::new();
    for zi in 0..9u32 {
        for xi in 0..64i64 {
            sites.push((2 + 5 * xi + i64::from(zi % 2) * 2, 3 + 5 * zi));
        }
    }
    let flora = bloomcrowns(&w, fc, &sites)?;
    let mut g = Gpu::new(&w, px, models)?;
    let mut log = String::new();
    log.push_str(&format!(
        "bloomcrown fruit timing: {} adult bloomcrowns on a {}x{}x{} meadow, {}x{} raster at {px} px a voxel, lit, plants as models\n",
        flora.view().stands.len(),
        320,
        16,
        48,
        g.w,
        g.h
    ));
    let mut tick = 1u64;
    for (arm, look) in [("bare", Look::Bare), ("ripe, full fruit", Look::Ripe { fill: 1.0 }), ("bare again", Look::Bare)] {
        let stands: Vec<Stand> = flora.view().stands.iter().map(|s| scripted(*s, fc, look)).collect();
        tick += 20_000;
        let t = tick as f64 / HZ;
        let t_stage = Instant::now();
        g.frame(&w, &flora, &stands, tick, t, true)?;
        let first = t_stage.elapsed().as_secs_f64() * 1e3;
        // Restage at the next ticks with nothing changed: the change-only pack's steady cost.
        let mut restage = Vec::new();
        for k in 1..=20u64 {
            let s = Instant::now();
            g.frame(&w, &flora, &stands, tick + k, t + k as f64 / HZ, true)?;
            restage.push(s.elapsed().as_secs_f64() * 1e3);
        }
        for k in 0..30 {
            g.frame(&w, &flora, &stands, tick + 20, t + 1.0 + f64::from(k) / f64::from(FPS), false)?;
        }
        let (w0, p0, n0) = g.sink.walk_plant_gpu();
        let mut wall = Vec::new();
        for k in 0..240 {
            let s = Instant::now();
            g.frame(&w, &flora, &stands, tick + 20, t + 2.0 + f64::from(k) / f64::from(FPS), false)?;
            let _ = g.sink.read_raster()?;
            wall.push(s.elapsed().as_secs_f64() * 1e3);
        }
        let (w1, p1, n1) = g.sink.walk_plant_gpu();
        let frames = (n1 - n0).max(1) as f64;
        let cells = g.sink.plant_stats().map_or(0, |s| s.cells);
        restage.sort_by(f64::total_cmp);
        wall.sort_by(f64::total_cmp);
        log.push_str(&format!(
            "{arm}: walk GPU {:.3} ms, plant pass GPU {:.3} ms a frame ({} frames); plant cells {cells}; \
             frame wall median {:.2} ms; stage+draw first {:.1} ms, restage median {:.2} ms\n",
            (w1 - w0) / frames,
            (p1 - p0) / frames,
            n1 - n0,
            wall[wall.len() / 2],
            first,
            restage[restage.len() / 2]
        ));
    }
    std::fs::write(out, &log)?;
    print!("{log}");
    Ok(())
}
