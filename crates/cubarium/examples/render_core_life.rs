//! RC-LIFE captures (2026-10-20): the render core with its animal and plant passes, a saved
//! world drawn headless (never a window) with animals as models and plants as models (the
//! plant pass: sway, grow-in), beside today's renderer; each pass's GPU time; then an 8 s
//! 60 fps orbit round a grazing animal, the sim stepping at its tick rate.
//!
//! `render_core_life OUT CONFIG SAVE [stills|orbit|both] [ORBIT_FRAMES]`
//!
//! Writes `OUT/panels/<angle>-<look>.png` (1920x1080), `OUT/life.txt`, `OUT/orbit.mp4` (the
//! core | today's renderer round the animal, 3840x1080, x264 yuv444p crf 12) and `OUT/DONE`.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result, bail};
use cubarium::sink::GpuTargetKind;
use cubarium::sink::gpu::voxel::{VoxelGpuSink, VoxelGpuSinkOptions};
use cubarium::voxel::VoxelConfig;
use cubarium::voxel::project::Projection;
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreLook, CoreTimes, RenderCore};
use cubarium_voxel_fauna::Founder;
use cubarium_voxel_sim::{Sim, SimConfig};

const OUT_W: u32 = 1920;
const OUT_H: u32 = 1080;
const SIZE: (u32, u32) = (OUT_W, OUT_H);
const FOV: f32 = 35.0;

fn stage(sink: &mut VoxelGpuSink, sim: &Sim, fraction: f64) -> Result<()> {
    loop {
        if !sink.stage_world(sim.world(), sim.flora(), sim.fauna()) {
            bail!("the renderer refused a pack");
        }
        if !sink.light_pending() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    sink.set_clock(sim.world().tick(), fraction);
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

/// Today's picture round world point `focus`, 480x270 blown up four times.
fn today_window(sink: &VoxelGpuSink, focus: [f32; 3]) -> Result<Vec<u8>> {
    let p = sink.params();
    let todays = sink.read_raster()?;
    let (cw, ch) = (OUT_W / 4, OUT_H / 4);
    let fx = (focus[0] * p.s as f32) as i32 - sink.renderer_parts().1.view_x();
    let fy = p.base - (focus[1] * p.s as f32) as i32 - (focus[2] * p.rise as f32) as i32;
    let x0 = fx - cw as i32 / 2;
    let y0 = (fy - ch as i32 / 2).clamp(0, (p.raster_h as i32 - ch as i32).max(0));
    Ok(upscale(&crop(&todays, p.raster_w, p.raster_h, x0, y0, cw, ch), cw, ch, 4))
}

fn times_line(t: &Option<CoreTimes>) -> String {
    match t {
        Some(t) => format!(
            "frame {:.2} ms: primary {:.2}, flag {:.2}, refine {:.2} ({:.1}% px), plants {:.2}, animals {:.2}, sky {:.2}, bloom {:.2}; resolve {:.2}",
            t.frame(), t.primary, t.flag, t.refine, 100.0 * f64::from(t.refined) / f64::from(OUT_W * OUT_H), t.plants, t.figures, t.atmos, t.bloom, t.resolve
        ),
        None => "no timestamps".to_owned(),
    }
}

/// Median of `runs` frames' times per pass.
fn steady(core: &mut RenderCore, sink: &VoxelGpuSink, cam: &CoreCamera, look: CoreLook, runs: usize) -> Result<CoreTimes> {
    let (gpu, renderer) = sink.renderer_parts();
    let view = cam.view(SIZE);
    let mut all = Vec::new();
    for _ in 0..2 {
        core.render(gpu, renderer, &view, look, SIZE)?;
    }
    for _ in 0..runs {
        if let (_, Some(t)) = core.render(gpu, renderer, &view, look, SIZE)? {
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
        bail!("render_core_life OUT CONFIG SAVE [stills|orbit|both] [ORBIT_FRAMES]");
    }
    let out = PathBuf::from(&a[0]);
    let config = PathBuf::from(&a[1]);
    let save = PathBuf::from(&a[2]);
    let mode = a.get(3).map_or("both", |s| s.as_str());
    let orbit_frames: u32 = a.get(4).map(|s| s.parse()).transpose()?.unwrap_or(480);
    let text = std::fs::read_to_string(&config).with_context(|| format!("{}", config.display()))?;
    let table: toml::Table = text.parse()?;
    let mut cfg: VoxelConfig = toml::Value::Table(table).try_into()?;
    // Today's plant path: every plant cell a model voxel, swaying and growing in.
    cfg.figures.plants = cubarium::voxel::figure::PlantDraw::Models;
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
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &cfg.sim.world)?;
    let mut sink = VoxelGpuSink::new(
        &cfg,
        proj,
        VoxelGpuSinkOptions {
            target: GpuTargetKind::Headless,
            models: cubarium::voxel::load_models(&cfg),
            ..VoxelGpuSinkOptions::default()
        },
    )?;
    stage(&mut sink, &sim, 0.0)?;
    // A second frame: the plant list and the figures are the renderer's after one.
    stage(&mut sink, &sim, 0.0)?;
    let p = sink.params();
    note(&mut log, format!(
        "world {}x{}x{}, s {} rise {}, raster {}x{}, device {}; plants {:?}, figures {}",
        p.width, p.height, p.depth, p.s, p.rise, p.raster_w, p.raster_h, sink.renderer_parts().0.name,
        sink.plant_stats(), sink.figure_pick().figures.len()
    ));

    // The focus: a grazer (the frondgrazer) deep in the strip with the most plants within 3 m.
    let vm = cfg.sim.world.voxel_m;
    let w = f64::from(p.width);
    let (focus, id) = {
        let fauna = sim.fauna().view();
        let flora = sim.flora().view();
        let deep = (f64::from(p.depth) * 0.25, f64::from(p.depth) * 0.8);
        let mut best: Option<(usize, bool, [f32; 3], u64)> = None;
        for an in fauna.animals {
            let (ax, az) = (an.pose.x / vm, an.pose.z / vm);
            if az < deep.0 || az > deep.1 {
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
            let grazer = an.founder == Some(Founder::Browser);
            if best.as_ref().is_none_or(|b| (grazer, near) > (b.1, b.0)) {
                best = Some((near, grazer, [ax as f32, (an.pose.y_m / vm) as f32 + 2.0, az as f32], an.id));
            }
        }
        let (near, grazer, f, id) = best.context("no animals in the world")?;
        note(&mut log, format!("focus animal {id} (frondgrazer {grazer}), {near} stands within 3 m, voxel ({:.0}, {:.0}, {:.0})", f[0], f[1], f[2]));
        (f, id)
    };
    {
        let fauna = sim.fauna().view();
        for f in &sink.figure_pick().figures {
            let dx = (f.pos[0] - focus[0] + p.width as f32 * 0.5).rem_euclid(p.width as f32) - p.width as f32 * 0.5;
            if dx.abs() < 40.0 && (f.pos[2] - focus[2]).abs() < 40.0 {
                let an = fauna.animals.iter().find(|a| a.id == f.id);
                note(&mut log, format!(
                    "figure {} at ({:.1}, {:.1}, {:.1}), {} cells, founder {:?}",
                    f.id, f.pos[0], f.pos[1], f.pos[2], f.count, an.and_then(|a| a.founder)
                ));
            }
        }
    }
    let mut core = {
        let (gpu, renderer) = sink.renderer_parts();
        RenderCore::new(gpu, renderer)?
    };
    let life = CoreLook::default();
    let interim = CoreLook { life: false, ..life };
    let write = |name: &str, rgba: &[u8]| -> Result<()> {
        cubarium_gpu::target::write_png(&out.join("panels").join(format!("{name}.png")), OUT_W, OUT_H, rgba)
    };
    let mut angles = vec![
        ("c-close-up", CoreCamera::framing(focus, 25.0, 20.0, FOV, 40.0, SIZE)),
        ("c2-closer", CoreCamera::framing(focus, 140.0, 28.0, FOV, 20.0, SIZE)),
        ("b-three-quarter", CoreCamera::framing(focus, 35.0, 35.0, FOV, 120.0, SIZE)),
        ("d-overview", CoreCamera::framing([focus[0], focus[1], p.depth as f32 * 0.5], 20.0, 55.0, FOV, 240.0, SIZE)),
    ];
    if let Ok(at) = std::env::var("RC_LIFE_AT") {
        let v: Vec<f32> = at.split(',').filter_map(|x| x.parse().ok()).collect();
        if let [x, y, z, yaw, pitch, across] = v[..] {
            angles = vec![("probe", CoreCamera::framing([x, y, z], yaw, pitch, FOV, across, SIZE))];
        }
    }

    if mode == "stills" || mode == "both" {
        write("reference-today", &today_window(&sink, focus)?)?;
        for (name, cam) in &angles {
            let (gpu, renderer) = sink.renderer_parts();
            let view = cam.view(SIZE);
            let (rgba, t) = core.render(gpu, renderer, &view, life, SIZE)?;
            note(&mut log, format!("{name} life: {}", times_line(&t)));
            write(&format!("{name}-life"), &rgba)?;
            let (rgba, t) = core.render(gpu, renderer, &view, interim, SIZE)?;
            note(&mut log, format!("{name} interim (stamped cells, no passes): {}", times_line(&t)));
            write(&format!("{name}-interim"), &rgba)?;
            // Picking: what the surface names under the picture's centre.
            let surface = core.read_surface(gpu)?;
            let mid = surface[(OUT_H / 2 * OUT_W + OUT_W / 2) as usize];
            let (gpu, renderer) = sink.renderer_parts();
            core.render(gpu, renderer, &view, life, SIZE)?;
            let surface_life = core.read_surface(gpu)?;
            let kinds = |s: &[[u32; 4]]| {
                let mut k = [0usize; 4];
                for px in s {
                    k[((px[1] >> 11) & 3) as usize] += 1;
                }
                k
            };
            note(&mut log, format!(
                "{name} surface kinds (sky, terrain, plant, animal) interim {:?}, life {:?}; centre interim {:?} life {:?}",
                kinds(&surface), kinds(&surface_life), mid, surface_life[(OUT_H / 2 * OUT_W + OUT_W / 2) as usize]
            ));
        }
        for (name, cam) in &angles {
            for (tag, look) in [("life", life), ("interim", interim)] {
                let t = steady(&mut core, &sink, cam, look, 5)?;
                note(&mut log, format!("timing {name} {tag}: {}", times_line(&Some(t))));
            }
        }
        std::fs::write(out.join("life.txt"), &log)?;
    }

    if mode == "orbit" || mode == "both" {
        orbit(&out, &mut sink, &mut sim, &mut core, focus, id, orbit_frames, &mut log)?;
        std::fs::write(out.join("life.txt"), &log)?;
    }
    note(&mut log, format!("done in {:.1} s", t0.elapsed().as_secs_f64()));
    std::fs::write(out.join("life.txt"), &log)?;
    std::fs::write(out.join("DONE"), "render-core life captures written\n")?;
    Ok(())
}

/// A full turn round animal `id` in `frames` frames at 60 fps, the sim stepping a tick every
/// 60 / TICK_HZ frames and the camera's focus easing after the animal: core | today.
#[allow(clippy::too_many_arguments)]
fn orbit(out: &Path, sink: &mut VoxelGpuSink, sim: &mut Sim, core: &mut RenderCore, start: [f32; 3], id: u64, frames: u32, log: &mut String) -> Result<()> {
    let path = out.join("orbit.mp4");
    let mut ff = std::process::Command::new("ffmpeg")
        .args(["-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgba", "-s", "3840x1080", "-r", "60", "-i", "-"])
        .args(["-c:v", "libx264", "-preset", "fast", "-pix_fmt", "yuv444p", "-crf", "12"])
        .arg(&path)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .context("ffmpeg")?;
    let mut stdin = ff.stdin.take().unwrap();
    let mut frame = vec![0u8; 3840 * 1080 * 4];
    let started = Instant::now();
    let per_tick = (60 / cubarium_voxel::TICK_HZ).max(1);
    let mut focus = start;
    let mut dist = f32::MAX;
    let (mut worst, mut sum, mut plants, mut animals) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
    for i in 0..frames {
        // A tick's pack on the tick, the clock (sway, glides) every frame, as the app does.
        if i % per_tick == 0 {
            if i > 0 {
                sim.step();
            }
            stage(sink, sim, 0.0)?;
        } else {
            sink.set_clock(sim.world().tick(), f64::from(i % per_tick) / f64::from(per_tick));
            sink.render()?;
        }
        if let Some(f) = sink.figure_pick().figures.iter().find(|f| f.id == id) {
            let want = [f.pos[0], f.pos[1] + 2.0, f.pos[2]];
            let w = sink.params().width as f32;
            let dx = (want[0] - focus[0] + w * 0.5).rem_euclid(w) - w * 0.5;
            let k = if i == 0 { 1.0 } else { 0.08 };
            focus = [focus[0] + dx * k, focus[1] + (want[1] - focus[1]) * k, focus[2] + (want[2] - focus[2]) * k];
        }
        let yaw = 25.0 + 360.0 * i as f32 / frames as f32;
        let mut cam = CoreCamera::framing(focus, yaw, 40.0, FOV, 36.0, SIZE);
        // Keep the eye out of the rock: pulled in short of the first solid cell on the way
        // back from the focus, easing back out (the capture's camera, not the app's).
        let (f, _, _) = cam.basis();
        let (h, d) = (sink.params().height, sink.params().depth);
        let wv = sim.world().view();
        let mut room = cam.zoom;
        let mut t = 3.0f32;
        while t < cam.zoom {
            let q = [focus[0] - f[0] * t, focus[1] - f[1] * t, focus[2] - f[2] * t];
            if q[1] >= 0.0 && q[1] < h as f32 && q[2] >= 0.0 && q[2] < d as f32
                && wv.is_solid(q[0].floor() as i64, q[1] as u32, q[2] as u32)
            {
                room = (t - 2.0).max(3.0);
                break;
            }
            t += 0.5;
        }
        dist = if room < dist || i == 0 { room } else { dist + (room - dist) * 0.05 };
        cam.zoom = dist;
        let (gpu, renderer) = sink.renderer_parts();
        let (rgba, t) = core.render(gpu, renderer, &cam.view(SIZE), CoreLook::default(), SIZE)?;
        if let Some(t) = t {
            worst = worst.max(t.frame());
            sum += t.frame();
            plants += t.plants;
            animals += t.figures;
        }
        let today = today_window(sink, focus)?;
        for (k, img) in [&rgba, &today].into_iter().enumerate() {
            for y in 0..OUT_H as usize {
                let s = y * OUT_W as usize * 4;
                let d = (y * 3840 + k * OUT_W as usize) * 4;
                frame[d..d + OUT_W as usize * 4].copy_from_slice(&img[s..s + OUT_W as usize * 4]);
            }
        }
        stdin.write_all(&frame)?;
    }
    drop(stdin);
    let status = ff.wait()?;
    if !status.success() {
        bail!("ffmpeg failed: {status}");
    }
    let n = f64::from(frames);
    let line = format!(
        "orbit: {frames} frames in {:.1} s -> {}; core frame mean {:.2} ms (plants {:.2}, animals {:.2}), worst {:.2} ms",
        started.elapsed().as_secs_f64(), path.display(), sum / n, plants / n, animals / n, worst
    );
    eprintln!("{line}");
    log.push_str(&line);
    log.push('\n');
    Ok(())
}
