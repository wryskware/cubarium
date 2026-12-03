//! RENDER-CORE captures (2026-10-19): a saved world drawn headless (never a window) by the
//! render core (`cubarium_gpu::wgpu_backend::render_core`) at the FREE-CAM study's four
//! angles, beside today's renderer, with each pass's GPU time; then an 8 s 60 fps orbit.
//!
//! `render_core_capture OUT CONFIG SAVE [stills|orbit|both] [ORBIT_FRAMES]`
//!
//! SAVE is a `cubarium_voxel_sim::saved` world (the study's `quick/world-save`). Writes
//! `OUT/panels/<angle>-<look>.png` (1920x1080), `OUT/core.txt`, `OUT/orbit.mp4` (Fixed |
//! Facing side by side, 3840x1080, x264 yuv444p crf 12) and `OUT/DONE`.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result, bail};
use cubarium::sink::GpuTargetKind;
use cubarium::sink::gpu::voxel::{VoxelGpuSink, VoxelGpuSinkOptions};
use cubarium::voxel::VoxelConfig;
use cubarium::voxel::project::Projection;
use cubarium_gpu::wgpu_backend::render_core::{Antialias, CoreCamera, CoreLook, CoreTimes, CoreView, EdgeRules, RenderCore, TileBox};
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

/// Mean and 99th-percentile |a - b| per channel (of 255), and the share of pixels whose
/// largest channel differs at all.
fn compare(a: &[u8], b: &[u8]) -> (f64, u8, f64) {
    let mut hist = [0u64; 256];
    let (mut sum, mut n, mut px_diff, mut px) = (0u64, 0u64, 0u64, 0u64);
    for (p, q) in a.chunks_exact(4).zip(b.chunks_exact(4)) {
        let mut m = 0u8;
        for i in 0..3 {
            let d = p[i].abs_diff(q[i]);
            sum += u64::from(d);
            n += 1;
            hist[d as usize] += 1;
            m = m.max(d);
        }
        px += 1;
        px_diff += u64::from(m > 0);
    }
    let mut acc = 0u64;
    let p99 = (0..256).find(|&i| {
        acc += hist[i];
        acc * 100 >= n * 99
    });
    (sum as f64 / n as f64, p99.unwrap_or(255) as u8, px_diff as f64 / px as f64)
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

/// White where `a` and `b` differ (the refined pixels), over `a` dimmed.
fn mask(a: &[u8], b: &[u8]) -> Vec<u8> {
    a.chunks_exact(4)
        .zip(b.chunks_exact(4))
        .flat_map(|(p, q)| {
            if p[..3] != q[..3] { [255, 255, 255, 255] } else { [p[0] / 4, p[1] / 4, p[2] / 4, 255] }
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

const FIXED: CoreLook = CoreLook {
    plan: cubarium_gpu::wgpu_backend::render_core::plan::PlanLook::NORMAL,
    primary: cubarium_gpu::wgpu_backend::render_core::Primary::Ray,
    edges: EdgeRules::Fixed,
    stamped: true,
    // The free-cam study's interim: the stamped animals in the cells, no plant or animal pass.
    life: false,
    haze: true,
    aa: Antialias::Adaptive {
        threshold: cubarium_gpu::wgpu_backend::render_core::DEFAULT_THRESHOLD,
    },
    skip: true,
    water: true,
    water_smooth: false,
    // RC-WATER's falling-water rule (RC-STREAM's default).
    stream: cubarium_gpu::wgpu_backend::render_core::StreamLook::Flat,
    water_screen: None,
    water_weather: None,
    // RTX-APP: the ray primary marches its sun on every device.
    sun: cubarium_gpu::wgpu_backend::render_core::SunPath::March,
    // The cached sun map's knobs at their defaults (these looks march the sun: unused here).
    shadow_growth_steps: 4,
    shadow_index_pages_per_frame: 512,
    shadow_tile_texels: 128,
    shadow_tiles_per_frame: 8,
    shadow_drift_texels: 4.,
    capture_day: None,
    shadow_ground_mask: 20,
    shadow_hold_tiles: true,
    shadow_swap_painted: false,
    figure_sun: cubarium_gpu::wgpu_backend::render_core::FigureSun::March,
    ..CoreLook::defaults()
};

fn times_line(t: &Option<CoreTimes>) -> String {
    match t {
        Some(t) => format!(
            "core {:.2} ms (primary {:.2}, flag {:.2}, refine {:.2} for {} px = {:.1}%), resolve {:.2}",
            t.core(), t.primary, t.flag, t.refine, t.refined, 100.0 * f64::from(t.refined) / f64::from(OUT_W * OUT_H), t.resolve
        ),
        None => "no timestamps".to_owned(),
    }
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
        raster: 0.0,
        shade: 0.0,
        primary: med(&|t| t.primary),
        water: med(&|t| t.water),
        water_raster: med(&|t| t.water_raster),
        flag: med(&|t| t.flag),
        refine: med(&|t| t.refine),
        plants: med(&|t| t.plants),
        figures: med(&|t| t.figures),
        atmos: med(&|t| t.atmos),
        bloom: med(&|t| t.bloom),
        resolve: med(&|t| t.resolve),
        refined: all.first().map_or(0, |t| t.refined),
        ..CoreTimes::default()
    })
}

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 3 {
        bail!("render_core_capture OUT CONFIG SAVE [stills|orbit|both] [ORBIT_FRAMES]");
    }
    let out = PathBuf::from(&a[0]);
    let config = PathBuf::from(&a[1]);
    let save = PathBuf::from(&a[2]);
    let mode = a.get(3).map_or("both", |s| s.as_str());
    let orbit_frames: u32 = a.get(4).map(|s| s.parse()).transpose()?.unwrap_or(480);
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
    let mut sim = Sim::new(s.world, s.flora, s.fauna, SimConfig::with_threads(8), None);

    let proj = || Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &cfg.sim.world);
    let mut today = VoxelGpuSink::new(
        &cfg,
        proj()?,
        VoxelGpuSinkOptions {
            target: GpuTargetKind::Headless,
            models: cubarium::voxel::load_models(&cfg),
            ..VoxelGpuSinkOptions::default()
        },
    )?;
    // The core's volume: the same renderer with its animals stamped into the cells.
    let mut vol_cfg = cfg.clone();
    vol_cfg.figures.animals = cubarium::voxel::figure::AnimalDraw::Stamped;
    let mut vol = VoxelGpuSink::new(
        &vol_cfg,
        proj()?,
        VoxelGpuSinkOptions {
            target: GpuTargetKind::Headless,
            models: cubarium::voxel::load_models(&cfg),
            ..VoxelGpuSinkOptions::default()
        },
    )?;
    stage(&mut today, &sim)?;
    stage(&mut vol, &sim)?;
    let p = vol.params();
    note(&mut log, format!(
        "world {}x{}x{}, s {} rise {} base {}, raster {}x{}, lit {}, device {}",
        p.width, p.height, p.depth, p.s, p.rise, p.base, p.raster_w, p.raster_h, p.lit, vol.renderer_parts().0.name
    ));
    let mut core = {
        let (gpu, renderer) = vol.renderer_parts();
        RenderCore::new(gpu, renderer)?
    };
    {
        let gpu = vol.renderer_parts().0;
        let mut full = Vec::new();
        let mut tiles = Vec::new();
        for _ in 0..3 {
            full.push(core.rebuild_bricks(gpu)?.unwrap_or(f64::NAN));
            let boxes: Vec<_> = (0..8u32)
                .map(|i| TileBox { x: i * 80..i * 80 + 16, z: 32..48 })
                .collect();
            tiles.push(core.update_tiles(gpu, &boxes)?.unwrap_or(f64::NAN));
        }
        full.sort_by(f64::total_cmp);
        tiles.sort_by(f64::total_cmp);
        note(&mut log, format!("bricks: full rebuild {:.3} ms, 8 dirty 16x16 tiles {:.3} ms (medians of 3)", full[1], tiles[1]));
    }

    // The study's focus: the animal deep in the strip, little open water round it, most
    // plants within 3 m.
    let vm = cfg.sim.world.voxel_m;
    let w = f64::from(p.width);
    let fauna = sim.fauna().view();
    let flora = sim.flora().view();
    let wv = sim.world().view();
    let deep = (f64::from(p.depth) * 0.3, f64::from(p.depth) * 0.75);
    let r = (3.0 / vm) as i64;
    let mut best: Option<(usize, [f32; 3])> = None;
    for an in fauna.animals {
        let (ax, az) = (an.pose.x / vm, an.pose.z / vm);
        if az < deep.0 || az > deep.1 {
            continue;
        }
        let (mut wet, mut cols) = (0usize, 0usize);
        for dz in -r..=r {
            for dx in -r..=r {
                let z = az as i64 + dz;
                if dx * dx + dz * dz > r * r || z < 0 || z >= i64::from(p.depth) {
                    continue;
                }
                cols += 1;
                if (0..p.height).any(|y| wv.free_at(ax as i64 + dx, y, z as u32) > 0.05) {
                    wet += 1;
                }
            }
        }
        if wet * 8 > cols {
            continue;
        }
        let near = flora
            .stands
            .iter()
            .filter(|s| {
                let dx = (f64::from(s.site.x) - ax).rem_euclid(w);
                let dx = dx.min(w - dx);
                let dz = f64::from(s.site.z) - az;
                dx * dx + dz * dz < (3.0 / vm) * (3.0 / vm)
            })
            .count();
        if best.as_ref().is_none_or(|b| near > b.0) {
            best = Some((near, [ax as f32, (an.pose.y_m / vm) as f32 + 2.0, az as f32]));
        }
    }
    let (_, focus) = best.context("no animals in the world")?;
    note(&mut log, format!("focus voxel ({:.0}, {:.0}, {:.0})", focus[0], focus[1], focus[2]));
    let fx = focus[0];
    let angles = [
        Angle { name: "b-three-quarter", yaw: 35.0, pitch: 35.0, across: 120.0, focus },
        Angle { name: "c-close-up", yaw: 25.0, pitch: 20.0, across: 40.0, focus },
        Angle { name: "d-overview", yaw: 20.0, pitch: 55.0, across: 240.0, focus: [fx, focus[1], p.depth as f32 * 0.5] },
    ];
    let write = |name: &str, rgba: &[u8]| -> Result<()> {
        cubarium_gpu::target::write_png(&out.join("panels").join(format!("{name}.png")), OUT_W, OUT_H, rgba)
    };
    let looks = |edges: EdgeRules, aa: Antialias| CoreLook { edges, aa, ..FIXED };

    if mode == "stills" || mode == "both" {
        // Today's picture, a 960x540 window round the focus blown up twice.
        let todays = today.read_raster()?;
        let (cw, ch) = (OUT_W / 2, OUT_H / 2);
        let fx_px = (focus[0] * p.s as f32) as i32;
        let fy_px = p.base - (focus[1] * p.s as f32) as i32 - (focus[2] * p.rise as f32) as i32;
        let x0 = fx_px - cw as i32 / 2;
        let y0 = (fy_px - ch as i32 / 2).clamp(0, (p.raster_h as i32 - ch as i32).max(0));
        let today_crop = crop(&todays, p.raster_w, p.raster_h, x0, y0, cw, ch);
        write("reference-today", &upscale(&today_crop, cw, ch, 2))?;

        let (gpu, renderer) = vol.renderer_parts();
        // (a) today's view: the window at twice the grid, and at today's grid for parity.
        let ob2 = CoreView::oblique(p.s, p.rise, p.base, x0 as f32, y0 as f32, 2.0, SIZE);
        let ob1 = CoreView::oblique(p.s, p.rise, p.base, x0 as f32, y0 as f32, 1.0, (cw, ch));
        let mut panels: Vec<(String, CoreView)> = vec![("a-today-view".to_owned(), ob2)];
        for (edges, tag) in [(EdgeRules::Fixed, "fixed"), (EdgeRules::Facing, "facing")] {
            let (rgba, _) = core.render(gpu, renderer, &ob1, looks(edges, Antialias::None), (cw, ch))?;
            let (mean, p99, share) = compare(&rgba, &today_crop);
            // Terrain alone: the core's terrain pixels whose column holds no water (vines, which
            // the core does not draw, are left in).
            let keep: Vec<bool> = core
                .read_surface(gpu)?
                .iter()
                .map(|s| {
                    let (x, z) = (s[0] & 0xFFF, s[0] >> 21);
                    (s[1] >> 11) & 3 == 1 && !(0..p.height).any(|y| wv.free_at(i64::from(x), y, z) > 0.0)
                })
                .collect();
            let pick = |img: &[u8]| -> Vec<u8> {
                img.chunks_exact(4).zip(&keep).filter(|(_, k)| **k).flat_map(|(p, _)| p.to_vec()).collect()
            };
            let (tm, tp, ts) = compare(&pick(&rgba), &pick(&today_crop));
            note(&mut log, format!(
                "a-today-view parity, terrain alone ({:.1}% of pixels), edges {tag}: mean {tm:.3}/255, p99 {tp}, {:.2}% differ",
                100.0 * keep.iter().filter(|k| **k).count() as f64 / keep.len() as f64, 100.0 * ts
            ));
            note(&mut log, format!(
                "a-today-view parity, 1 ray at today's grid, edges {tag}: mean |core - today| {mean:.2}/255, p99 {p99}, {:.1}% of pixels differ",
                100.0 * share
            ));
            write(&format!("a-today-view-diff-{tag}-x4"), &upscale(&diff_x4(&rgba, &today_crop), cw, ch, 2))?;
        }
        for angle in &angles {
            panels.push((angle.name.to_owned(), angle.camera().view(SIZE)));
        }
        for (name, view) in &panels {
            let (fixed, t) = core.render(gpu, renderer, view, FIXED, SIZE)?;
            note(&mut log, format!("{name} fixed adaptive: {}", times_line(&t)));
            write(&format!("{name}-core-fixed"), &fixed)?;
            let (facing, t) = core.render(gpu, renderer, view, looks(EdgeRules::Facing, FIXED.aa), SIZE)?;
            note(&mut log, format!("{name} facing adaptive: {}", times_line(&t)));
            write(&format!("{name}-core-facing"), &facing)?;
            let (one, t) = core.render(gpu, renderer, view, looks(EdgeRules::Fixed, Antialias::None), SIZE)?;
            note(&mut log, format!("{name} fixed 1 ray: {}", times_line(&t)));
            write(&format!("{name}-core-refined"), &mask(&fixed, &one))?;
            let (full, t) = core.render(gpu, renderer, view, looks(EdgeRules::Fixed, Antialias::Everywhere { samples: 3 }), SIZE)?;
            note(&mut log, format!("{name} fixed 3x3 everywhere: {}", times_line(&t)));
            write(&format!("{name}-core-3x3"), &full)?;
            let (mean, p99, share) = compare(&fixed, &full);
            let (mean1, p991, _) = compare(&one, &full);
            note(&mut log, format!(
                "{name} adaptive vs 3x3 everywhere: mean {mean:.3}/255, p99 {p99}, {:.1}% of pixels differ; 1 ray vs 3x3: mean {mean1:.3}, p99 {p991}",
                100.0 * share
            ));
            let noskip = CoreLook { skip: false, ..FIXED };
            let (walked, _) = core.render(gpu, renderer, view, noskip, SIZE)?;
            let (_, _, share) = compare(&fixed, &walked);
            note(&mut log, format!("{name} bricks skipped vs every cell walked: {:.4}% of pixels differ", 100.0 * share));
        }
        // The adaptive threshold against the 3x3 reference at (b) and (d).
        for angle in [angles[0], angles[2]] {
            let view = angle.camera().view(SIZE);
            let (full, _) = core.render(gpu, renderer, &view, looks(EdgeRules::Fixed, Antialias::Everywhere { samples: 3 }), SIZE)?;
            for steps in [4.0f32, 6.0, 8.0, 12.0, 16.0] {
                let look = looks(EdgeRules::Fixed, Antialias::Adaptive { threshold: steps / 255.0 });
                let (rgba, _) = core.render(gpu, renderer, &view, look, SIZE)?;
                let t = steady(&mut core, &vol, &view, look, 3)?;
                let (mean, p99, share) = compare(&rgba, &full);
                let worst = rgba.chunks_exact(4).zip(full.chunks_exact(4)).map(|(a, b)| (0..3).map(|i| a[i].abs_diff(b[i])).max().unwrap()).max().unwrap();
                note(&mut log, format!(
                    "threshold {} {steps}/255: {}; vs 3x3 mean {mean:.3}, p99 {p99}, max {worst}, {:.1}% differ",
                    angle.name, times_line(&Some(t)), 100.0 * share
                ));
            }
        }
        let (gpu, renderer) = vol.renderer_parts();
        // The slicer at (b): everything above two levels under the focus hidden.
        let b = angles[0];
        let level = focus[1] as i32 - 4;
        let mut cam = b.camera();
        cam.set_slice(Some(level));
        let (sliced, t) = core.render(gpu, renderer, &cam.view(SIZE), FIXED, SIZE)?;
        note(&mut log, format!("b slicer at level {level}: {}", times_line(&t)));
        write("b-three-quarter-core-slice", &sliced)?;

        // Steady GPU times: (b), (c), (d) and a far view of the whole strip, 5 runs each.
        let far = Angle { name: "e-far", yaw: 20.0, pitch: 45.0, across: 640.0, focus: [fx, 30.0, p.depth as f32 * 0.5] };
        let (gpu, renderer) = vol.renderer_parts();
        let (far_rgba, _) = core.render(gpu, renderer, &far.camera().view(SIZE), FIXED, SIZE)?;
        write("e-far-core-fixed", &far_rgba)?;
        for angle in angles.iter().chain([&far]) {
            let view = angle.camera().view(SIZE);
            for (tag, look) in [
                ("fixed adaptive", FIXED),
                ("fixed 1 ray", looks(EdgeRules::Fixed, Antialias::None)),
                ("plain 1 ray", looks(EdgeRules::Off, Antialias::None)),
                ("fixed adaptive, every cell walked", CoreLook { skip: false, ..FIXED }),
            ] {
                let t = steady(&mut core, &vol, &view, look, 5)?;
                note(&mut log, format!("timing {} {tag}: {}", angle.name, times_line(&Some(t))));
            }
        }
        let mut r = Vec::new();
        for _ in 0..5 {
            sim.step();
            stage(&mut today, &sim)?;
            let (g, rr) = today.renderer_parts();
            if rr.redrew_last() {
                r.push(rr.gpu_split(g).map_or(f64::NAN, |t| t.iter().sum()));
            }
        }
        r.sort_by(f64::total_cmp);
        note(&mut log, format!("timing today's renderer {}x{} frame: {:?} ms", p.raster_w, p.raster_h, r));
        std::fs::write(out.join("core.txt"), &log)?;
    }

    if mode == "orbit" || mode == "both" {
        orbit(&out, &mut vol, angles[0], orbit_frames, &mut log)?;
        std::fs::write(out.join("core.txt"), &log)?;
    }
    note(&mut log, format!("done in {:.1} s", t0.elapsed().as_secs_f64()));
    std::fs::write(out.join("core.txt"), &log)?;
    std::fs::write(out.join("DONE"), "render-core captures written\n")?;
    Ok(())
}

/// A full turn round (b)'s focus in `frames` frames at 60 fps: Fixed | Facing.
/// Drawn through the sink's render path switch ([`VoxelGpuSink::render_core`]).
fn orbit(out: &Path, vol: &mut VoxelGpuSink, b: Angle, frames: u32, log: &mut String) -> Result<()> {
    let path = out.join("orbit.mp4");
    let mut ff = std::process::Command::new("ffmpeg")
        .args(["-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgba", "-s", "3840x1080", "-r", "60", "-i", "-"])
        .args(["-c:v", "libx264", "-preset", "medium", "-pix_fmt", "yuv444p", "-crf", "12"])
        .arg(&path)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .context("ffmpeg")?;
    let mut stdin = ff.stdin.take().unwrap();
    let mut frame = vec![0u8; 3840 * 1080 * 4];
    let started = Instant::now();
    let mut worst = 0.0f64;
    let mut sum = 0.0f64;
    for i in 0..frames {
        let a = Angle { yaw: b.yaw + 360.0 * i as f32 / frames as f32, ..b };
        let view = a.camera().view(SIZE);
        for (k, edges) in [EdgeRules::Fixed, EdgeRules::Facing].into_iter().enumerate() {
            let (rgba, t) = vol.render_core(&view, CoreLook { edges, ..FIXED }, SIZE, None)?;
            if k == 0 {
                let ms = t.map_or(f64::NAN, |t| t.core());
                worst = worst.max(ms);
                sum += ms;
            }
            for y in 0..OUT_H as usize {
                let s = y * OUT_W as usize * 4;
                let d = (y * 3840 + k * OUT_W as usize) * 4;
                frame[d..d + OUT_W as usize * 4].copy_from_slice(&rgba[s..s + OUT_W as usize * 4]);
            }
        }
        stdin.write_all(&frame)?;
    }
    drop(stdin);
    let status = ff.wait()?;
    if !status.success() {
        bail!("ffmpeg failed: {status}");
    }
    let line = format!(
        "orbit: {frames} frames in {:.1} s -> {}; core (fixed) mean {:.2} ms, worst {:.2} ms",
        started.elapsed().as_secs_f64(), path.display(), sum / f64::from(frames), worst
    );
    eprintln!("{line}");
    log.push_str(&line);
    log.push('\n');
    Ok(())
}
