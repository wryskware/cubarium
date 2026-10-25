//! RC-STREAM captures (2026-10-20): softer falling-water candidates in the render core,
//! headless (never a window). At the stream (RC-WATER's view g), a low view of the falls
//! below it and the low lakeside (f): today's renderer, RC-WATER's flat rule and the three
//! candidates (`StreamLook`), each view's GPU time per look; then a 6 s 60 fps clip of the
//! stream with the water's clock running, the four free-camera looks in a 2x2.
//!
//! `rc_stream_capture OUT CONFIG SAVE [CLIP_FRAMES]` (`RCS_PROBE=1`: a 160x90 probe only)
//!
//! Writes `OUT/panels/<view>-<look>.png` (1920x1080), `OUT/stream.txt`, `OUT/stream-2x2.mp4`
//! (x264 yuv444p crf 12) and `OUT/DONE`.

use std::io::Write as _;
use std::path::PathBuf;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use cubarium::sink::GpuTargetKind;
use cubarium::sink::gpu::voxel::{VoxelGpuSink, VoxelGpuSinkOptions};
use cubarium::voxel::VoxelConfig;
use cubarium::voxel::project::Projection;
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreLook, CoreTimes, CoreView, RenderCore, StreamLook};
use cubarium_voxel_sim::{Sim, SimConfig};

const OUT_W: u32 = 1920;
const OUT_H: u32 = 1080;
const SIZE: (u32, u32) = (OUT_W, OUT_H);
const FOV: f32 = 35.0;

fn stage(sink: &mut VoxelGpuSink, sim: &Sim) -> Result<()> {
    loop {
        if !sink.stage_world(sim.world(), sim.flora(), sim.fauna()) {
            bail!("the renderer refused a pack");
        }
        if !sink.light_pending() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    sink.set_clock(sim.world().tick(), 0.0);
    sink.render()
}

fn upscale(rgba: &[u8], w: u32, h: u32, k: u32) -> Vec<u8> {
    let (ow, oh) = (w * k, h * k);
    let mut out = vec![0u8; (ow * oh * 4) as usize];
    for y in 0..oh {
        for x in 0..ow {
            let s = (((y / k) * w + x / k) * 4) as usize;
            let d = ((y * ow + x) * 4) as usize;
            out[d..d + 4].copy_from_slice(&rgba[s..s + 4]);
        }
    }
    out
}

fn crop(rgba: &[u8], w: u32, h: u32, x0: i32, y0: i32, cw: u32, ch: u32) -> Vec<u8> {
    let mut out = vec![0u8; (cw * ch * 4) as usize];
    for y in 0..ch {
        let sy = (y0 + y as i32).clamp(0, h as i32 - 1) as u32;
        for x in 0..cw {
            let sx = (x0 + x as i32).rem_euclid(w as i32) as u32;
            let s = ((sy * w + sx) * 4) as usize;
            let d = ((y * cw + x) * 4) as usize;
            out[d..d + 4].copy_from_slice(&rgba[s..s + 4]);
        }
    }
    out
}

/// Mean |a - b| per channel (of 255) and the share of pixels whose largest channel differs.
fn compare(a: &[u8], b: &[u8]) -> (f64, f64) {
    let (mut sum, mut n, mut px_diff, mut px) = (0u64, 0u64, 0u64, 0u64);
    for (p, q) in a.chunks_exact(4).zip(b.chunks_exact(4)) {
        let mut m = 0u8;
        for i in 0..3 {
            let d = p[i].abs_diff(q[i]);
            sum += u64::from(d);
            n += 1;
            m = m.max(d);
        }
        px += 1;
        px_diff += u64::from(m > 0);
    }
    (sum as f64 / n as f64, px_diff as f64 / px as f64)
}

/// Four w x h pictures into one 2w x 2h, row-major.
fn tile4(pics: &[Vec<u8>; 4], w: u32, h: u32) -> Vec<u8> {
    let mut out = vec![0u8; (4 * w * h * 4) as usize];
    for (i, p) in pics.iter().enumerate() {
        let (ox, oy) = ((i as u32 % 2) * w, (i as u32 / 2) * h);
        for y in 0..h {
            let s = (y * w * 4) as usize;
            let d = (((oy + y) * 2 * w + ox) * 4) as usize;
            out[d..d + (w * 4) as usize].copy_from_slice(&p[s..s + (w * 4) as usize]);
        }
    }
    out
}

fn times_line(t: &CoreTimes) -> String {
    format!(
        "frame {:.2} ms (primary {:.2}, water {:.2}, refine {:.2} for {:.1}% px, water raster {:.2})",
        t.frame(), t.primary, t.water, t.refine, 100.0 * f64::from(t.refined) / f64::from(OUT_W * OUT_H), t.water_raster
    )
}

/// Median of `runs` frames' times per pass.
fn steady(core: &mut RenderCore, sink: &VoxelGpuSink, view: &CoreView, look: CoreLook, runs: usize) -> Result<CoreTimes> {
    let (gpu, renderer) = sink.renderer_parts();
    let mut all = Vec::new();
    for _ in 0..2 {
        core.render(gpu, renderer, view, look, SIZE)?;
    }
    for _ in 0..runs {
        core.reset_history();
        if let (_, Some(t)) = core.render(gpu, renderer, view, look, SIZE)? {
            all.push(t);
        }
    }
    let med = |f: &dyn Fn(&CoreTimes) -> f64| {
        let mut v: Vec<f64> = all.iter().map(f).collect();
        v.sort_by(f64::total_cmp);
        v.get(v.len() / 2).copied().unwrap_or(f64::NAN)
    };
    Ok(CoreTimes {
        primary: med(&|t| t.primary),
        water: med(&|t| t.water),
        water_raster: med(&|t| t.water_raster),
        flag: med(&|t| t.flag),
        refine: med(&|t| t.refine),
        atmos: med(&|t| t.atmos),
        bloom: med(&|t| t.bloom),
        resolve: med(&|t| t.resolve),
        plants: med(&|t| t.plants),
        figures: med(&|t| t.figures),
        refined: all.first().map_or(0, |t| t.refined),
        ..CoreTimes::default()
    })
}

/// Each column's water surface and depth (cells), and its falling cells (wet, over a cell
/// neither solid nor full), from the world.
struct Wet {
    w: u32,
    d: u32,
    surface: Vec<f32>,
    depth: Vec<f32>,
    /// The column's falling cells: how many, and the lowest and highest.
    falls: Vec<(u32, u32, u32)>,
}

impl Wet {
    fn of(sim: &Sim, w: u32, h: u32, d: u32) -> Self {
        let wv = sim.world().view();
        let mut surface = vec![f32::NAN; (w * d) as usize];
        let mut depth = vec![0.0f32; (w * d) as usize];
        let mut falls = vec![(0, u32::MAX, 0); (w * d) as usize];
        for z in 0..d {
            for x in 0..w {
                let i = (z * w + x) as usize;
                for y in 0..h {
                    let f = wv.free_at(i64::from(x), y, z) as f32;
                    if f > 0.0 {
                        depth[i] += f;
                        surface[i] = y as f32 + f;
                        let below_open = y > 0
                            && !wv.material_at(i64::from(x), y - 1, z).is_solid()
                            && wv.free_at(i64::from(x), y - 1, z) < 0.999;
                        if below_open {
                            let e = &mut falls[i];
                            e.0 += 1;
                            e.1 = e.1.min(y);
                            e.2 = e.2.max(y);
                        }
                    }
                }
            }
        }
        Self { w, d, surface, depth, falls }
    }
    fn idx(&self, x: i64, z: i64) -> Option<usize> {
        (z >= 0 && z < i64::from(self.d)).then(|| (z as u32 * self.w + x.rem_euclid(i64::from(self.w)) as u32) as usize)
    }
    fn at(&self, x: i64, z: i64) -> Option<(f32, f32)> {
        let i = self.idx(x, z)?;
        (self.depth[i] > 0.0).then(|| (self.surface[i], self.depth[i]))
    }
    /// The column with the most of `score` within radius `r`, scored at every 2nd column.
    fn best(&self, r: i64, score: &dyn Fn(i64, i64) -> f32) -> Option<(i64, i64, f32)> {
        let mut best: Option<(i64, i64, f32)> = None;
        for z in (0..i64::from(self.d)).step_by(2) {
            for x in (0..i64::from(self.w)).step_by(2) {
                let mut s = 0.0;
                for dz in -r..=r {
                    for dx in -r..=r {
                        if dx * dx + dz * dz <= r * r {
                            s += score(x + dx, z + dz);
                        }
                    }
                }
                if s > 0.0 && best.is_none_or(|b| s > b.2) {
                    best = Some((x, z, s));
                }
            }
        }
        best
    }
}

#[derive(Clone, Copy)]
struct Angle {
    name: &'static str,
    yaw: f32,
    pitch: f32,
    across: f32,
    focus: [f32; 3],
    /// Today's renderer's crop is round this point.
    today_at: [f32; 3],
}

impl Angle {
    fn camera(&self, size: (u32, u32)) -> CoreCamera {
        CoreCamera::framing(self.focus, self.yaw, self.pitch, FOV, self.across, size)
    }
}

const LOOKS: [(StreamLook, &str); 4] = [
    (StreamLook::Flat, "flat"),
    (StreamLook::NoEdges, "a-no-edges"),
    (StreamLook::Smooth, "b-smooth"),
    (StreamLook::Sheet, "c-sheet"),
];

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 3 {
        bail!("rc_stream_capture OUT CONFIG SAVE [CLIP_FRAMES]");
    }
    let out = PathBuf::from(&a[0]);
    let config = PathBuf::from(&a[1]);
    let save = PathBuf::from(&a[2]);
    let clip_frames: u32 = a.get(3).map(|s| s.parse()).transpose()?.unwrap_or(360);
    let text = std::fs::read_to_string(&config).with_context(|| format!("{}", config.display()))?;
    let table: toml::Table = text.parse()?;
    let cfg: VoxelConfig = toml::Value::Table(table).try_into()?;
    std::fs::create_dir_all(out.join("panels"))?;
    let mut log = String::new();
    let note = |log: &mut String, s: String| {
        eprintln!("{s}");
        log.push_str(&s);
        log.push('\n');
    };
    let t0 = Instant::now();
    let s = cubarium_voxel_sim::saved::load(&save, &[]).map_err(anyhow::Error::msg)?;
    note(&mut log, format!("loaded {} (sim minute {})", save.display(), s.minute));
    let sim = Sim::new(s.world, s.flora, s.fauna, SimConfig::with_threads(8), None);

    let proj = || Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &cfg.sim.world);
    let mut today = VoxelGpuSink::new(&cfg, proj()?, VoxelGpuSinkOptions {
        target: GpuTargetKind::Headless,
        models: cubarium::voxel::load_models(&cfg),
        ..VoxelGpuSinkOptions::default()
    })?;
    let mut vol_cfg = cfg.clone();
    vol_cfg.figures.animals = cubarium::voxel::figure::AnimalDraw::Stamped;
    let mut vol = VoxelGpuSink::new(&vol_cfg, proj()?, VoxelGpuSinkOptions {
        target: GpuTargetKind::Headless,
        models: cubarium::voxel::load_models(&cfg),
        ..VoxelGpuSinkOptions::default()
    })?;
    stage(&mut today, &sim)?;
    stage(&mut vol, &sim)?;
    let p = vol.params();
    note(&mut log, format!("world {}x{}x{}, s {} rise {}, device {}", p.width, p.height, p.depth, p.s, p.rise, vol.renderer_parts().0.name));
    let mut core = {
        let (gpu, renderer) = vol.renderer_parts();
        let t1 = Instant::now();
        let c = RenderCore::new(gpu, renderer)?;
        eprintln!("render core built in {:.1} s", t1.elapsed().as_secs_f64());
        c
    };

    // RC-WATER's lake and stream foci (`rc_water_capture`), and the falls: the column within
    // 10 of the stream with the longest run of falling cells.
    let wet = Wet::of(&sim, p.width, p.height, p.depth);
    let (lx, lz, _) = wet.best(8, &|x, z| wet.at(x, z).map_or(0.0, |(_, d)| d)).context("no water in the world")?;
    let lake_y = wet.at(lx, lz).map_or(0.0, |(s, _)| s);
    let w = i64::from(p.width);
    let moving = |x: i64, z: i64| -> f32 {
        let Some((s, _)) = wet.at(x, z) else { return 0.0 };
        let off = [(1, 0), (-1, 0), (0, 1), (0, -1)]
            .iter()
            .filter_map(|(dx, dz)| wet.at(x + dx, z + dz))
            .any(|(sn, _)| (sn - s).abs() >= 0.5);
        if off { 1.0 } else { 0.0 }
    };
    let far_from_lake = |x: i64, z: i64| {
        let dx = (x - lx).rem_euclid(w);
        let dx = dx.min(w - dx);
        dx * dx + (z - lz) * (z - lz) >= 24 * 24
    };
    let (sx, sz, ss) = wet
        .best(4, &|x, z| if far_from_lake(x, z) { moving(x, z) } else { 0.0 })
        .context("no moving water away from the lake")?;
    let stream_y = wet.at(sx, sz).map_or_else(
        || (0..p.height).rev().find(|&y| sim.world().view().material_at(sx, y, sz as u32).is_solid()).map_or(0.0, |y| y as f32 + 1.0),
        |(s, _)| s,
    );
    let mut fall = (sx, sz, 0u32, 0u32, 0u32);
    let mut total_falling = 0u32;
    for dz in -10i64..=10 {
        for dx in -10i64..=10 {
            if let Some(i) = wet.idx(sx + dx, sz + dz) {
                let (n, lo, hi) = wet.falls[i];
                total_falling += n;
                if n > 0 && hi - lo > fall.4 - fall.3 {
                    fall = (sx + dx, sz + dz, n, lo, hi);
                }
            }
        }
    }
    note(&mut log, format!(
        "lake focus ({lx}, {lake_y:.1}, {lz}); stream focus ({sx}, {stream_y:.1}, {sz}), {ss} moving columns near; \
         {total_falling} falling cells within 10; tallest falls at ({}, {}) y {}..{} ({} cells)",
        fall.0, fall.1, fall.3, fall.4, fall.2
    ));

    let lake = [lx as f32 + 0.5, lake_y, lz as f32 + 0.5];
    let stream = [sx as f32 + 0.5, stream_y, sz as f32 + 0.5];
    let falls = [fall.0 as f32 + 0.5, 0.5 * (fall.3 + fall.4) as f32 + 0.5, fall.1 as f32 + 0.5];
    let angles = [
        Angle { name: "g-stream", yaw: 30.0, pitch: 30.0, across: 30.0, focus: stream, today_at: stream },
        Angle { name: "s-falls-low", yaw: 30.0, pitch: 8.0, across: 24.0, focus: falls, today_at: falls },
        Angle { name: "f-lakeside-low", yaw: 15.0, pitch: 8.0, across: 30.0, focus: [lake[0], lake[1] + 1.5, lake[2]], today_at: lake },
    ];
    let look = |stream: StreamLook| CoreLook { stream, ..CoreLook::default() };

    if std::env::var_os("RCS_PROBE").is_some() {
        let small = (160, 90);
        let (gpu, renderer) = vol.renderer_parts();
        for angle in &angles[..2] {
            let view = angle.camera(small).view(small);
            for (sl, name) in LOOKS {
                let t1 = Instant::now();
                let (_, t) = core.render(gpu, renderer, &view, look(sl), small)?;
                note(&mut log, format!("probe {} {name}: {:.1} ms wall, {:?}", angle.name, t1.elapsed().as_secs_f64() * 1e3, t.map(|t| t.frame())));
            }
        }
        std::fs::write(out.join("stream.txt"), &log)?;
        return Ok(());
    }
    let write = |name: &str, rgba: &[u8]| -> Result<()> {
        cubarium_gpu::target::write_png(&out.join("panels").join(format!("{name}.png")), OUT_W, OUT_H, rgba)
    };

    // Today's picture round each view's point: a 960x540 window blown up twice.
    let todays = today.read_raster()?;
    let (cw, ch) = (OUT_W / 2, OUT_H / 2);
    for angle in &angles {
        let at = angle.today_at;
        let fx_px = (at[0] * p.s as f32) as i32;
        let fy_px = p.base - (at[1] * p.s as f32) as i32 - (at[2] * p.rise as f32) as i32;
        let x0 = fx_px - cw as i32 / 2;
        let y0 = (fy_px - ch as i32 / 2).clamp(0, (p.raster_h as i32 - ch as i32).max(0));
        write(&format!("{}-today", angle.name), &upscale(&crop(&todays, p.raster_w, p.raster_h, x0, y0, cw, ch), cw, ch, 2))?;
    }
    let only = std::env::var("RCS_ONLY").ok();
    for angle in &angles {
        let view = angle.camera(SIZE).view(SIZE);
        let mut base = None;
        let mut flat_rgba: Option<Vec<u8>> = None;
        for (sl, name) in LOOKS {
            if only.as_deref().is_some_and(|o| o != name) {
                continue;
            }
            let (gpu, renderer) = vol.renderer_parts();
            let (rgba, _) = core.render(gpu, renderer, &view, look(sl), SIZE)?;
            write(&format!("{}-{name}", angle.name), &rgba)?;
            if let Some(f) = &flat_rgba {
                let (mean, share) = compare(&rgba, f);
                note(&mut log, format!("{} {name} vs flat: mean |diff| {mean:.3}/255, {:.2}% of pixels differ", angle.name, 100.0 * share));
            } else {
                flat_rgba = Some(rgba.clone());
            }
            let t = steady(&mut core, &vol, &view, look(sl), 5)?;
            let flat = *base.get_or_insert(t.frame());
            note(&mut log, format!("timing {} {name}: {} | vs flat {:+.2} ms", angle.name, times_line(&t), t.frame() - flat));
        }
    }
    std::fs::write(out.join("stream.txt"), &log)?;

    // The stream clip: the water's clock at real time, the camera still, the four looks 2x2
    // (each 960x540).
    if clip_frames > 0 {
        let half = (OUT_W / 2, OUT_H / 2);
        let view = angles[0].camera(half).view(half);
        let path = out.join("stream-2x2.mp4");
        let mut ff = std::process::Command::new("ffmpeg")
            .args(["-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgba", "-s", "1920x1080", "-r", "60", "-i", "-"])
            .args(["-c:v", "libx264", "-preset", "medium", "-pix_fmt", "yuv444p", "-crf", "12"])
            .arg(&path)
            .stdin(std::process::Stdio::piped())
            .spawn()
            .context("ffmpeg")?;
        let mut stdin = ff.stdin.take().unwrap();
        let hz = f64::from(cubarium_voxel::TICK_HZ);
        let tick = sim.world().tick();
        for i in 0..clip_frames {
            let at = f64::from(i) / 60.0 * hz;
            vol.set_clock(tick + at.floor() as u64, at.fract());
            vol.render()?;
            let mut pics: [Vec<u8>; 4] = Default::default();
            for (k, (sl, _)) in LOOKS.iter().enumerate() {
                pics[k] = vol.render_core(&view, look(*sl), half, None)?.0;
            }
            stdin.write_all(&tile4(&pics, half.0, half.1))?;
        }
        drop(stdin);
        if !ff.wait()?.success() {
            bail!("ffmpeg failed");
        }
        note(&mut log, format!("clip: {clip_frames} frames -> {}", path.display()));
    }
    note(&mut log, format!("done in {:.1} s", t0.elapsed().as_secs_f64()));
    std::fs::write(out.join("stream.txt"), &log)?;
    std::fs::write(out.join("DONE"), "rc-stream captures written\n")?;
    Ok(())
}
