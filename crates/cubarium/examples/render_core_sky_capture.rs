//! RC-SKY captures (2026-10-20): the render core with its sky passes (sky, haze, weather,
//! bloom; `cubarium_gpu::wgpu_backend::render_core::sky`) at the FREE-CAM study's angles at
//! noon, dusk, night, in a downpour and in dawn fog, beside today's renderer at the same
//! weather; the study choices side by side; each pass's GPU time. Headless, never a window.
//!
//! `render_core_sky_capture OUT CONFIG SAVE`
//!
//! Writes `OUT/panels/<condition>-<panel>.png` (1920x1080), `OUT/sky.txt` and `OUT/DONE`.

use std::path::PathBuf;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use cubarium::sink::GpuTargetKind;
use cubarium::sink::gpu::voxel::{VoxelGpuSink, VoxelGpuSinkOptions};
use cubarium::sink::gpu::weather::WeatherPreview;
use cubarium::voxel::VoxelConfig;
use cubarium::voxel::project::Projection;
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreLook, CoreTimes, HazeRule, RenderCore, SkyLook, SkyMap};
use cubarium_voxel_sim::{Sim, SimConfig};

const OUT_W: u32 = 1920;
const OUT_H: u32 = 1080;
const SIZE: (u32, u32) = (OUT_W, OUT_H);
const FOV: f32 = 35.0;

const CONDITIONS: [(&str, &str); 5] = [
    ("noon", "fixed:0.5,0.3"),
    ("dusk", "fixed:0.82,0.35"),
    ("night", "fixed:0.0,0.3"),
    ("rain", "fixed:0.45,0.95,downpour,0"),
    ("fog", "fixed:0.2,0.25,clear,0.8"),
];

fn sink(cfg: &VoxelConfig, stamped: bool, preview: WeatherPreview, sim: &Sim) -> Result<VoxelGpuSink> {
    let mut cfg = cfg.clone();
    if stamped {
        cfg.figures.animals = cubarium::voxel::figure::AnimalDraw::Stamped;
    }
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &cfg.sim.world)?;
    let mut s = VoxelGpuSink::new(
        &cfg,
        proj,
        VoxelGpuSinkOptions {
            target: GpuTargetKind::Headless,
            models: cubarium::voxel::load_models(&cfg),
            ..VoxelGpuSinkOptions::default()
        },
    )?;
    s.set_weather_preview(Some(preview));
    loop {
        if !s.stage_world(sim.world(), sim.flora(), sim.fauna()) {
            bail!("the renderer refused a pack");
        }
        if !s.light_pending() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    s.set_clock(sim.world().tick(), 0.0);
    s.render()?;
    Ok(s)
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

/// The study's focus: an animal deep in the strip with little open water round it and the
/// most plants within 3 m (`render_core_capture`'s).
fn study_focus(sim: &Sim, voxel_m: f64, width: u32, depth: u32, height: u32) -> Result<[f32; 3]> {
    let w = f64::from(width);
    let fauna = sim.fauna().view();
    let flora = sim.flora().view();
    let wv = sim.world().view();
    let deep = (f64::from(depth) * 0.3, f64::from(depth) * 0.75);
    let r = (3.0 / voxel_m) as i64;
    let mut best: Option<(usize, [f32; 3])> = None;
    for an in fauna.animals {
        let (ax, az) = (an.pose.x / voxel_m, an.pose.z / voxel_m);
        if az < deep.0 || az > deep.1 {
            continue;
        }
        let (mut wet, mut cols) = (0usize, 0usize);
        for dz in -r..=r {
            for dx in -r..=r {
                let z = az as i64 + dz;
                if dx * dx + dz * dz > r * r || z < 0 || z >= i64::from(depth) {
                    continue;
                }
                cols += 1;
                if (0..height).any(|y| wv.free_at(ax as i64 + dx, y, z as u32) > 0.05) {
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
                dx * dx + dz * dz < (3.0 / voxel_m) * (3.0 / voxel_m)
            })
            .count();
        if best.as_ref().is_none_or(|b| near > b.0) {
            best = Some((near, [ax as f32, (an.pose.y_m / voxel_m) as f32 + 2.0, az as f32]));
        }
    }
    Ok(best.context("no animals in the world")?.1)
}

fn times_line(t: &CoreTimes) -> String {
    format!(
        "frame {:.2} ms = core {:.2} (primary {:.2}, flag {:.2}, refine {:.2}) + sky {:.2} + bloom {:.2}; resolve {:.2}",
        t.frame(), t.core(), t.primary, t.flag, t.refine, t.atmos, t.bloom, t.resolve
    )
}

/// Median of 5 frames' times per pass.
fn steady(core: &mut RenderCore, sink: &VoxelGpuSink, cam: &CoreCamera, look: SkyLook) -> Result<CoreTimes> {
    let (gpu, renderer) = sink.renderer_parts();
    let view = cam.view(SIZE);
    core.set_sky(look);
    let mut all = Vec::new();
    for i in 0..7 {
        if let (_, Some(t)) = core.render(gpu, renderer, &view, CoreLook::default(), SIZE)? {
            if i >= 2 {
                all.push(t);
            }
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
        bail!("render_core_sky_capture OUT CONFIG SAVE");
    }
    let out = PathBuf::from(&a[0]);
    let config = PathBuf::from(&a[1]);
    let save = PathBuf::from(&a[2]);
    let only: Option<&str> = a.get(3).map(|s| s.as_str());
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
    let write = |name: &str, rgba: &[u8]| -> Result<()> {
        cubarium_gpu::target::write_png(&out.join("panels").join(format!("{name}.png")), OUT_W, OUT_H, rgba)
    };

    for (cond, preview) in CONDITIONS {
        if only.is_some_and(|o| o != cond) {
            continue;
        }
        let preview: WeatherPreview = preview.parse()?;
        let today = sink(&cfg, false, preview, &sim)?;
        let vol = sink(&cfg, true, preview, &sim)?;
        let p = vol.params();
        let focus = study_focus(&sim, cfg.sim.world.voxel_m, p.width, p.depth, p.height)?;
        if cond == "noon" {
            note(&mut log, format!(
                "world {}x{}x{}, s {} rise {}, raster {}x{}, bloom {} radius {}, focus voxel ({:.0}, {:.0}, {:.0}), device {}",
                p.width, p.height, p.depth, p.s, p.rise, p.raster_w, p.raster_h, p.bloom, p.bloom_radius,
                focus[0], focus[1], focus[2], vol.renderer_parts().0.name
            ));
        }
        // Today's picture, a 960x540 window round the focus blown up twice.
        let todays = today.read_raster()?;
        let (cw, ch) = (OUT_W / 2, OUT_H / 2);
        let fx_px = (focus[0] * p.s as f32) as i32;
        let fy_px = p.base - (focus[1] * p.s as f32) as i32 - (focus[2] * p.rise as f32) as i32;
        let x0 = fx_px - cw as i32 / 2;
        let y0 = (fy_px - ch as i32 / 2).clamp(0, (p.raster_h as i32 - ch as i32).max(0));
        write(&format!("{cond}-today"), &upscale(&crop(&todays, p.raster_w, p.raster_h, x0, y0, cw, ch), cw, ch, 2))?;

        let (gpu, renderer) = vol.renderer_parts();
        let mut core = RenderCore::new(gpu, renderer)?;
        let fx = focus[0];
        let angles = [
            ("b", CoreCamera::framing(focus, 35.0, 35.0, FOV, 120.0, SIZE)),
            ("c", CoreCamera::framing(focus, 25.0, 20.0, FOV, 40.0, SIZE)),
            ("d", CoreCamera::framing([fx, focus[1], p.depth as f32 * 0.5], 20.0, 55.0, FOV, 240.0, SIZE)),
            // Turned to look along the ring, low: the sky over the strip's far reach.
            ("e", CoreCamera::framing(focus, 80.0, 12.0, FOV, 90.0, SIZE)),
        ];
        for (name, cam) in &angles {
            core.set_sky(SkyLook::for_camera(cam));
            let (rgba, t) = core.render(gpu, renderer, &cam.view(SIZE), CoreLook::default(), SIZE)?;
            write(&format!("{cond}-{name}"), &rgba)?;
            if let Some(t) = t {
                note(&mut log, format!("{cond} {name}: {}", times_line(&t)));
            }
        }
        // The study choices at (b) and the low view (e), and the sky passes off.
        let (_, b) = angles[0];
        let (_, e) = angles[3];
        let studies: [(&str, &CoreCamera, SkyLook); 5] = [
            ("b-dome", &b, SkyLook { map: SkyMap::Dome, ..SkyLook::for_camera(&b) }),
            ("e-dome", &e, SkyLook { map: SkyMap::Dome, ..SkyLook::for_camera(&e) }),
            ("b-haze-world-z", &b, SkyLook { haze: HazeRule::WorldZ, ..SkyLook::for_camera(&b) }),
            ("b-no-bloom", &b, SkyLook { bloom: false, ..SkyLook::for_camera(&b) }),
            ("b-sky-off", &b, SkyLook { on: false, haze: HazeRule::WorldZ, ..SkyLook::for_camera(&b) }),
        ];
        for (name, cam, look) in studies {
            if cond != "noon" && cond != "night" && name != "b-sky-off" {
                continue;
            }
            core.set_sky(look);
            let (rgba, _) = core.render(gpu, renderer, &cam.view(SIZE), CoreLook::default(), SIZE)?;
            write(&format!("{cond}-{name}"), &rgba)?;
        }
        for (name, cam) in [&angles[0], &angles[2]] {
            let t = steady(&mut core, &vol, cam, SkyLook::for_camera(cam))?;
            note(&mut log, format!("timing {cond} {name}: {}", times_line(&t)));
        }
        if cond == "noon" {
            let (_, b) = &angles[0];
            let t = steady(&mut core, &vol, b, SkyLook { on: false, ..SkyLook::for_camera(b) })?;
            note(&mut log, format!("timing {cond} b, sky passes off: {}", times_line(&t)));
        }
        std::fs::write(out.join("sky.txt"), &log)?;
    }
    note(&mut log, format!("done in {:.1} s", t0.elapsed().as_secs_f64()));
    std::fs::write(out.join("sky.txt"), &log)?;
    std::fs::write(out.join("DONE"), "rc-sky captures written\n")?;
    Ok(())
}
