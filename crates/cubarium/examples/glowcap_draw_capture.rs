//! GLOWCAP-3-DRAW captures (2026-10-27): one saved world's glowcaps drawn headless (never a
//! window) by the free camera's render core in the app's look (`free_cam::app_look()`,
//! Mesh{4}, stamped plant models; the march's sun, so no `rtx` build is needed), at noon and
//! at night (`--weather-preview fixed:…`, the world itself untouched). Built on two commits,
//! the same save, the same cameras: the two pictures differ only by how stands are drawn.
//!
//! `glowcap_draw_capture OUT CONFIG SAVE [W H]` (`GLOWCAP_FOCUS=x,y,z`: focus the glowcap nearest that site)
//!
//! The focus is the glowcap with the most glowcaps within 3 m, in the middle of the strip's
//! depth (picked from the sim's stands, so every build picks the same one). Writes
//! `OUT/panels/<cond>-<view>.png`, `OUT/glowcaps.txt` (the world's and the focus's glowcap
//! counts: capless by `foliage / alpha < alive_min`, mycelium above `wood_max`) and `OUT/DONE`.

use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result, bail};
use cubarium::sink::GpuTargetKind;
use cubarium::sink::gpu::voxel::hosted::free_cam;
use cubarium::sink::gpu::voxel::{VoxelGpuSink, VoxelGpuSinkOptions};
use cubarium::sink::gpu::weather::WeatherPreview;
use cubarium::voxel::VoxelConfig;
use cubarium::voxel::project::Projection;
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, RenderCore, SkyLook, SunPath};
use cubarium_voxel_flora::Species;
use cubarium_voxel_sim::{Sim, SimConfig};

const FOV: f32 = 35.0;

const CONDITIONS: [(&str, &str); 2] = [("noon", "fixed:0.5,0.3"), ("night", "fixed:0.0,0.3")];

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 3 {
        bail!("glowcap_draw_capture OUT CONFIG SAVE [W H]");
    }
    let out = PathBuf::from(&a[0]);
    let config = PathBuf::from(&a[1]);
    let size: (u32, u32) = match (a.get(3), a.get(4)) {
        (Some(w), Some(h)) => (w.parse()?, h.parse()?),
        _ => (1600, 900),
    };
    let text = std::fs::read_to_string(&config).with_context(|| format!("{}", config.display()))?;
    let table: toml::Table = text.parse()?;
    let mut cfg: VoxelConfig = toml::Value::Table(table).try_into()?;
    cfg.figures.plants = cubarium::voxel::figure::PlantDraw::Models;
    std::fs::create_dir_all(out.join("panels"))?;
    let t0 = Instant::now();
    let mut log = String::new();
    let mut note = |s: String| {
        eprintln!("{s}");
        log.push_str(&s);
        log.push('\n');
    };
    let s = cubarium_voxel_sim::saved::load(Path::new(&a[2]), &[]).map_err(anyhow::Error::msg)?;
    note(format!("loaded {} (sim minute {})", a[2], s.minute));
    let sim = Sim::new(s.world, s.flora, s.fauna, SimConfig::with_threads(4), None);
    cfg.sim.world = sim.world().config().clone();
    let vm = cfg.sim.world.voxel_m;

    // The world's glowcaps, and the focus.
    let fv = sim.flora().view();
    let sc = fv.config.species(Species::Glowcap);
    let caps: Vec<_> = fv.stands.iter().filter(|s| s.species == Species::Glowcap).collect();
    let capless = |s: &cubarium_voxel_flora::Stand| sc.alpha <= 0.0 || s.foliage / sc.alpha < sc.alive_min;
    let (w, d) = (f64::from(cfg.sim.world.width), f64::from(cfg.sim.world.depth));
    let r = 3.0 / vm;
    let near = |a: &cubarium_voxel_flora::Stand, b: &cubarium_voxel_flora::Stand| {
        let dx = (f64::from(a.site.x) - f64::from(b.site.x)).rem_euclid(w);
        let dx = dx.min(w - dx);
        let dz = f64::from(a.site.z) - f64::from(b.site.z);
        dx * dx + dz * dz < r * r
    };
    let mut best: Option<(usize, &cubarium_voxel_flora::Stand)> = None;
    for g in &caps {
        let z = f64::from(g.site.z);
        if z < d * 0.3 || z > d * 0.75 {
            continue;
        }
        let n = caps.iter().filter(|o| near(g, o)).count();
        if best.is_none_or(|b| n > b.0) {
            best = Some((n, g));
        }
    }
    let (_, mut focus_stand) = best.context("no glowcap in the middle of the strip")?;
    // `GLOWCAP_FOCUS=x,y,z` (a site): use the glowcap nearest it, so two saves (an A/B's arms)
    // are drawn by the same cameras.
    if let Ok(v) = std::env::var("GLOWCAP_FOCUS") {
        let xyz: Vec<f64> = v.split(',').map(str::parse).collect::<Result<_, _>>().context("GLOWCAP_FOCUS=x,y,z")?;
        anyhow::ensure!(xyz.len() == 3, "GLOWCAP_FOCUS=x,y,z");
        let dist = |s: &cubarium_voxel_flora::Stand| {
            let dx = (f64::from(s.site.x) - xyz[0]).rem_euclid(w);
            let dx = dx.min(w - dx);
            dx * dx + (f64::from(s.site.y) - xyz[1]).powi(2) + (f64::from(s.site.z) - xyz[2]).powi(2)
        };
        focus_stand = caps.iter().copied().min_by(|a, b| dist(a).total_cmp(&dist(b))).context("no glowcap")?;
        note(format!("focus from GLOWCAP_FOCUS {v}"));
    }
    let focus = [focus_stand.site.x as f32 + 0.5, focus_stand.site.y as f32 + 1.0, focus_stand.site.z as f32 + 0.5];
    let summary = |label: &str, set: &[&&cubarium_voxel_flora::Stand]| {
        let n = set.len().max(1) as f64;
        format!(
            "{label}: {} glowcaps, {} capless (foliage / alpha < alive_min {}), {} with mycelium above wood_max {}; mean wood {:.3}, mean caps {:.4}, mean moisture {:.2}",
            set.len(),
            set.iter().filter(|s| capless(s)).count(),
            sc.alive_min,
            set.iter().filter(|s| s.wood > sc.wood_max).count(),
            sc.wood_max,
            set.iter().map(|s| s.wood).sum::<f64>() / n,
            set.iter().map(|s| s.foliage).sum::<f64>() / n,
            set.iter().map(|s| s.moisture).sum::<f64>() / n,
        )
    };
    let all: Vec<_> = caps.iter().collect();
    let local: Vec<_> = caps.iter().filter(|o| near(focus_stand, o)).collect();
    note(format!("glowcap alpha {}, world {}x{}x{} at {} m", sc.alpha, cfg.sim.world.width, cfg.sim.world.height, cfg.sim.world.depth, vm));
    note(summary("world", &all));
    note(summary(&format!("within 3 m of the focus ({}, {}, {})", focus_stand.site.x, focus_stand.site.y, focus_stand.site.z), &local));

    let views = [
        ("close", CoreCamera::framing(focus, 25.0, 30.0, FOV, 32.0, size)),
        ("mid", CoreCamera::framing(focus, 30.0, 40.0, FOV, 120.0, size)),
    ];
    for (cond, preview) in CONDITIONS {
        let preview: WeatherPreview = preview.parse()?;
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
        sink.set_weather_preview(Some(preview));
        for _ in 0..2 {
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
            sink.render()?;
        }
        let (gpu, renderer) = sink.renderer_parts();
        let mut core = RenderCore::new(gpu, renderer)?;
        core.sync_meshes(gpu, renderer, sink.cells())?;
        let mut look = free_cam::app_look();
        look.sun = SunPath::March;
        for (name, cam) in &views {
            core.set_sky(SkyLook::for_camera(cam));
            let v = cam.view(size);
            for _ in 0..4 {
                core.render(gpu, renderer, &v, look, size)?;
            }
            core.reset_history();
            let (rgba, _) = core.render(gpu, renderer, &v, look, size)?;
            cubarium_gpu::target::write_png(&out.join("panels").join(format!("{cond}-{name}.png")), size.0, size.1, &rgba)?;
        }
        note(format!("{cond}: drawn"));
    }
    note(format!("done in {:.1} s", t0.elapsed().as_secs_f64()));
    std::fs::write(out.join("glowcaps.txt"), &log)?;
    std::fs::write(out.join("DONE"), "glowcap draw captures written\n")?;
    Ok(())
}
