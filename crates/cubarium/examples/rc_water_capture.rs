//! RC-WATER captures (2026-10-20): the render core's water, headless (never a window), at
//! the FREE-CAM study's angles round the world's biggest lake, a low lakeside view and a
//! stream, each with the water on and off, beside today's renderer; each view's GPU time
//! with and without the water; then a 4 s 60 fps lakeside clip with the water's clock
//! running.
//!
//! `rc_water_capture OUT CONFIG SAVE [CLIP_FRAMES]`
//!
//! Writes `OUT/panels/<view>-<look>.png` (1920x1080), `OUT/water.txt`, `OUT/lakeside.mp4`
//! (x264 yuv444p crf 12) and `OUT/DONE`.

use std::io::Write as _;
use std::path::PathBuf;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use cubarium::sink::GpuTargetKind;
use cubarium::sink::gpu::voxel::{VoxelGpuSink, VoxelGpuSinkOptions};
use cubarium::voxel::VoxelConfig;
use cubarium::voxel::project::Projection;
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreLook, CoreTimes, CoreView, RenderCore};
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

fn diff_x4(a: &[u8], b: &[u8]) -> Vec<u8> {
    a.chunks_exact(4)
        .zip(b.chunks_exact(4))
        .flat_map(|(p, q)| {
            let d = |i: usize| p[i].abs_diff(q[i]).saturating_mul(4);
            [d(0), d(1), d(2), 255]
        })
        .collect()
}

#[derive(Clone, Copy)]
struct Angle {
    name: &'static str,
    yaw: f32,
    pitch: f32,
    across: f32,
    focus: [f32; 3],
}

impl Angle {
    fn camera(&self) -> CoreCamera {
        CoreCamera::framing(self.focus, self.yaw, self.pitch, FOV, self.across, SIZE)
    }
}

fn times_line(t: &CoreTimes) -> String {
    format!(
        "frame {:.2} ms, core {:.2} (primary {:.2}, water {:.2}, refine {:.2} for {:.1}% px, water raster {:.2})",
        t.frame(), t.core(), t.primary, t.water, t.refine, 100.0 * f64::from(t.refined) / f64::from(OUT_W * OUT_H), t.water_raster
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
        refined: all.first().map_or(0, |t| t.refined),
        ..CoreTimes::default()
    })
}

/// Each column's water surface (the top wet cell's level plus its fill) and depth (the
/// column's free water, cells), from the world.
struct Wet {
    w: u32,
    d: u32,
    surface: Vec<f32>,
    depth: Vec<f32>,
}

impl Wet {
    fn of(sim: &Sim, w: u32, h: u32, d: u32) -> Self {
        let wv = sim.world().view();
        let mut surface = vec![f32::NAN; (w * d) as usize];
        let mut depth = vec![0.0f32; (w * d) as usize];
        for z in 0..d {
            for x in 0..w {
                let i = (z * w + x) as usize;
                for y in 0..h {
                    let f = wv.free_at(i64::from(x), y, z) as f32;
                    if f > 0.0 {
                        depth[i] += f;
                        surface[i] = y as f32 + f;
                    }
                }
            }
        }
        Self { w, d, surface, depth }
    }
    fn at(&self, x: i64, z: i64) -> Option<(f32, f32)> {
        if z < 0 || z >= i64::from(self.d) {
            return None;
        }
        let i = (z as u32 * self.w + x.rem_euclid(i64::from(self.w)) as u32) as usize;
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

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 3 {
        bail!("rc_water_capture OUT CONFIG SAVE [CLIP_FRAMES]");
    }
    let out = PathBuf::from(&a[0]);
    let config = PathBuf::from(&a[1]);
    let save = PathBuf::from(&a[2]);
    let clip_frames: u32 = a.get(3).map(|s| s.parse()).transpose()?.unwrap_or(240);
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
    note(&mut log, format!(
        "world {}x{}x{}, s {} rise {}, lit {}, device {}",
        p.width, p.height, p.depth, p.s, p.rise, p.lit, vol.renderer_parts().0.name
    ));
    let mut core = {
        let (gpu, renderer) = vol.renderer_parts();
        RenderCore::new(gpu, renderer)?
    };

    // The lake: the most water within 8 columns. The stream: the most moving water (a wet
    // column whose neighbour's surface stands half a cell or more off its own) within 4
    // columns, 24 or more from the lake.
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
    note(&mut log, format!("lake focus ({lx}, {lake_y:.1}, {lz}); stream focus ({sx}, {stream_y:.1}, {sz}), {ss} moving columns near"));

    let lake = [lx as f32 + 0.5, lake_y, lz as f32 + 0.5];
    let stream = [sx as f32 + 0.5, stream_y, sz as f32 + 0.5];
    let angles = [
        Angle { name: "b-three-quarter", yaw: 35.0, pitch: 35.0, across: 120.0, focus: lake },
        Angle { name: "c-close-up", yaw: 25.0, pitch: 20.0, across: 40.0, focus: lake },
        Angle { name: "d-overview", yaw: 20.0, pitch: 55.0, across: 240.0, focus: [lake[0], lake[1], p.depth as f32 * 0.5] },
        Angle { name: "f-lakeside-low", yaw: 15.0, pitch: 8.0, across: 30.0, focus: [lake[0], lake[1] + 1.5, lake[2]] },
        Angle { name: "g-stream", yaw: 30.0, pitch: 30.0, across: 30.0, focus: stream },
        Angle { name: "h-lake-back", yaw: 200.0, pitch: 30.0, across: 60.0, focus: lake },
    ];
    let on = CoreLook::default();
    let off = CoreLook { water: false, ..on };
    // A quick probe at a small size (a slow kernel stays short): RCW_PROBE=1.
    if std::env::var_os("RCW_PROBE").is_some() {
        let small = (160, 90);
        let view = CoreCamera::framing(angles[0].focus, angles[0].yaw, angles[0].pitch, FOV, angles[0].across, small).view(small);
        let (gpu, renderer) = vol.renderer_parts();
        for look in [off, on] {
            for _ in 0..3 {
                let (_, t) = core.render(gpu, renderer, &view, look, small)?;
                if let Some(t) = t {
                    note(&mut log, format!("probe water {}: {t:?}", look.water));
                }
            }
        }
        return Ok(());
    }
    let write = |name: &str, rgba: &[u8]| -> Result<()> {
        cubarium_gpu::target::write_png(&out.join("panels").join(format!("{name}.png")), OUT_W, OUT_H, rgba)
    };

    // Today's picture round the lake, a 960x540 window blown up twice, and (a) today's view
    // drawn by the core over the same window.
    let todays = today.read_raster()?;
    let (cw, ch) = (OUT_W / 2, OUT_H / 2);
    let fx_px = (lake[0] * p.s as f32) as i32;
    let fy_px = p.base - (lake[1] * p.s as f32) as i32 - (lake[2] * p.rise as f32) as i32;
    let x0 = fx_px - cw as i32 / 2;
    let y0 = (fy_px - ch as i32 / 2).clamp(0, (p.raster_h as i32 - ch as i32).max(0));
    let today_crop = crop(&todays, p.raster_w, p.raster_h, x0, y0, cw, ch);
    write("reference-today", &upscale(&today_crop, cw, ch, 2))?;
    {
        let (gpu, renderer) = vol.renderer_parts();
        let ob1 = CoreView::oblique(p.s, p.rise, p.base, x0 as f32, y0 as f32, 1.0, (cw, ch));
        let (rgba, _) = core.render(gpu, renderer, &ob1, CoreLook { aa: cubarium_gpu::wgpu_backend::render_core::Antialias::None, ..on }, (cw, ch))?;
        let (mean, share) = compare(&rgba, &today_crop);
        note(&mut log, format!("a-today-view at the lake, 1 ray at today's grid: mean |core - today| {mean:.2}/255, {:.1}% of pixels differ", 100.0 * share));
        // The water's own share: the same against the core with the water off.
        let (dry, _) = core.render(gpu, renderer, &ob1, CoreLook { aa: cubarium_gpu::wgpu_backend::render_core::Antialias::None, ..off }, (cw, ch))?;
        let (mean_dry, _) = compare(&dry, &today_crop);
        note(&mut log, format!("a-today-view at the lake, water off: mean |core - today| {mean_dry:.2}/255"));
        write("a-today-view-diff-x4", &upscale(&diff_x4(&rgba, &today_crop), cw, ch, 2))?;
        let ob2 = CoreView::oblique(p.s, p.rise, p.base, x0 as f32, y0 as f32, 2.0, SIZE);
        let (rgba, t) = core.render(gpu, renderer, &ob2, on, SIZE)?;
        write("a-today-view-water", &rgba)?;
        if let Some(t) = t {
            note(&mut log, format!("a-today-view water: {}", times_line(&t)));
        }
        let (rgba, _) = core.render(gpu, renderer, &ob2, off, SIZE)?;
        write("a-today-view-dry", &rgba)?;
    }
    for angle in &angles {
        let view = angle.camera().view(SIZE);
        let (gpu, renderer) = vol.renderer_parts();
        let (rgba, _) = core.render(gpu, renderer, &view, on, SIZE)?;
        write(&format!("{}-water", angle.name), &rgba)?;
        let (rgba, _) = core.render(gpu, renderer, &view, off, SIZE)?;
        write(&format!("{}-dry", angle.name), &rgba)?;
        let tw = steady(&mut core, &vol, &view, on, 5)?;
        let td = steady(&mut core, &vol, &view, off, 5)?;
        note(&mut log, format!(
            "timing {}: water {} | dry {} | water adds {:.2} ms",
            angle.name, times_line(&tw), times_line(&td), tw.frame() - td.frame()
        ));
    }
    std::fs::write(out.join("water.txt"), &log)?;

    // The lakeside clip: the water's clock running at real time, the camera still.
    if clip_frames > 0 {
        let view = angles[3].camera().view(SIZE);
        let path = out.join("lakeside.mp4");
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
            let (rgba, _) = vol.render_core(&view, on, SIZE, None)?;
            stdin.write_all(&rgba)?;
        }
        drop(stdin);
        if !ff.wait()?.success() {
            bail!("ffmpeg failed");
        }
        note(&mut log, format!("clip: {clip_frames} frames -> {}", path.display()));
    }
    note(&mut log, format!("done in {:.1} s", t0.elapsed().as_secs_f64()));
    std::fs::write(out.join("water.txt"), &log)?;
    std::fs::write(out.join("DONE"), "rc-water captures written\n")?;
    Ok(())
}
