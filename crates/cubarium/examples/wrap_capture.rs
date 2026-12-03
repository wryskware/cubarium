//! WRAP-RENDER captures (2026-10-23): the free camera on a square world drawn as a torus (both
//! ways wrapping, `WRAP_Z` set) against the same world drawn as a ring (x only), on the app's
//! whole look (`free_cam::traced_four_samples()`), headless (never a window). Built only with
//! `--features rtx`.
//!
//! `wrap_capture OUT CONFIG SAVE [W H]` (CONFIG a torus preset, e.g.
//! `config/desktop/terrarium-512.toml`; SAVE a save of it; the picture 3840 x 2160 by default).
//!
//! The one world, loaded once, is staged into two renderers: one built for the config (the
//! torus) and one for the config with `topology = "ring"`. Views, for each:
//! - `normal`: the middle of the world, yaw 30, pitch 35, 160 voxels across at the focus;
//! - `whole`: the same focus, the world's larger side x 1.1 across (far512's w512-far);
//! - `seam`: the corner where the two seams meet, 160 across (the torus draws across both,
//!   the ring's z ends there).
//!
//! Per view and topology: GPU times (median of 5 after 2) of every pass, the laps drawn (one
//! counted frame), and the picture. Writes `OUT/panels/<view>-<torus|ring>.png`,
//! `OUT/labels.tsv`, `OUT/wrap.txt`, `OUT/DONE`.
//!
//! `WRAP_WATERS=today,calm,lake,lively` (WATER-V2): each view and topology for each water
//! (`today` today's traced water, the others the screen water's presets), the panels
//! `<view>-<torus|ring>-<water>.png`; unset, today's water alone under the old names.

use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result, bail};
use cubarium::sink::GpuTargetKind;
use cubarium::sink::gpu::voxel::hosted::free_cam;
use cubarium::sink::gpu::voxel::{VoxelGpuSink, VoxelGpuSinkOptions};
use cubarium::voxel::VoxelConfig;
use cubarium::voxel::project::Projection;
use cubarium_gpu::wgpu_backend::mesh_core::rtx::RtxPipelines;
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreLook, CoreTimes, RenderCore, SkyLook, SunPath};
use cubarium_voxel::config::Topology;
use cubarium_voxel_sim::{Sim, SimConfig};

#[path = "support/tlas_capture.rs"]
mod tlas_capture;
#[allow(dead_code)]
#[path = "support/water_motion.rs"]
mod water_motion;
#[path = "support/layer_a_study.rs"]
mod layer_a_study;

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

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(f64::NAN)
}

/// The picture and the median GPU times of 5 frames (after 2 to settle).
fn steady(core: &mut RenderCore, sink: &VoxelGpuSink, camera: &CoreCamera, look: CoreLook, size: (u32, u32)) -> Result<(Vec<u8>, CoreTimes)> {
    let (gpu, renderer) = sink.renderer_parts();
    let view = camera.view(size);
    let mut all = Vec::new();
    let mut last = Vec::new();
    for i in 0..layer_a_study::frames(7) {
        core.reset_history();
        let (rgba, t) = core.render(gpu, renderer, &view, look, size)?;
        if let (true, Some(t)) = (i >= 2, t) {
            all.push(t);
        }
        last = rgba;
    }
    let med = |f: &dyn Fn(&CoreTimes) -> f64| median(all.iter().map(f).collect());
    let t = CoreTimes {
        primary: med(&|t| t.primary),
        raster: med(&|t| t.raster),
        shade: med(&|t| t.shade),
        extra: med(&|t| t.extra),
        water: med(&|t| t.water),
        water_raster: med(&|t| t.water_raster),
        water_extra: med(&|t| t.water_extra),
        flag: med(&|t| t.flag),
        refine: med(&|t| t.refine),
        plants: med(&|t| t.plants),
        plant_vis: med(&|t| t.plant_vis),
        figures: med(&|t| t.figures),
        atmos: med(&|t| t.atmos),
        bloom: med(&|t| t.bloom),
        resolve: med(&|t| t.resolve),
        ..CoreTimes::default()
    };
    Ok((last, t))
}

fn times(t: &CoreTimes) -> String {
    format!(
        "frame {:.2} ms = primary {:.2} [raster {:.2}, shade {:.2}, extra {:.2}] + water {:.2} [raster {:.2}, shade {:.2}, extra {:.2}] + plants {:.2} [vis {:.2}] + animals {:.2} + sky {:.2} + bloom {:.2}",
        t.frame(),
        t.primary,
        t.raster,
        t.shade,
        t.extra,
        t.water,
        t.water_raster,
        t.water - t.water_raster - t.water_extra,
        t.water_extra,
        t.plants,
        t.plant_vis,
        t.figures,
        t.atmos,
        t.bloom
    )
}

struct Side {
    name: &'static str,
    sink: VoxelGpuSink,
    core: RenderCore,
    look: CoreLook,
}

fn side(name: &'static str, cfg: &VoxelConfig, sim: &Sim, size: (u32, u32), log: &mut String) -> Result<Side> {
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &cfg.sim.world)?;
    let mut sink = VoxelGpuSink::new(
        cfg,
        proj,
        VoxelGpuSinkOptions { target: GpuTargetKind::Headless, models: cubarium::voxel::load_models(cfg), ..VoxelGpuSinkOptions::default() },
    )?;
    stage(&mut sink, sim)?;
    stage(&mut sink, sim)?;
    let p = sink.params();
    let mut core = {
        let (gpu, renderer) = sink.renderer_parts();
        RenderCore::new(gpu, renderer)?
    };
    let mut look = free_cam::traced_four_samples();
    // Every redraw belongs to the same still, regardless of render duration.
    core.set_presentation_seconds(Some(0.0));
    {
        let (gpu, renderer) = sink.renderer_parts();
        core.sync_meshes(gpu, renderer, sink.cells())?;
        if gpu.ray_queries() {
            let pipes = RtxPipelines::build(gpu, core.mesh_pipelines())?;
            core.set_hardware_sun(gpu, pipes)?;
        } else {
            look.sun = SunPath::March;
        }
        let first = CoreCamera::framing([p.width as f32 * 0.5, 40.0, p.depth as f32 * 0.5], 30.0, 35.0, free_cam::FOV_Y_DEG, 160.0, size).view(size);
        core.render(gpu, renderer, &first, look, size)?;
        let line = format!(
            "{name}: world {}x{}x{} wrap_z {} (core {}), picture {}x{}, device {} (hardware sun drawn {})",
            p.width,
            p.height,
            p.depth,
            p.wrap_z,
            core.wrap_z(),
            size.0,
            size.1,
            gpu.name,
            core.hardware_sun_drawn()
        );
        eprintln!("{line}");
        log.push_str(&line);
        log.push('\n');
        if let Some(r) = gpu.memory_report() {
            let mib = |b: u64| b as f64 / (1024.0 * 1024.0);
            let (mv, wv) = (r.bytes_of("mesh visibility"), r.bytes_of("water visibility"));
            let vline = format!(
                "{name} vram: allocated {:.1} MiB ({} B), mesh visibility {:.1} MiB ({} B), water visibility {:.1} MiB ({} B)",
                mib(r.allocated), r.allocated, mib(mv), mv, mib(wv), wv
            );
            eprintln!("{vline}");
            log.push_str(&vline);
            log.push('\n');
        }
    }
    Ok(Side { name, sink, core, look })
}

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 3 {
        bail!("wrap_capture OUT CONFIG SAVE [W H]");
    }
    let out = PathBuf::from(&a[0]);
    let size = match (a.get(3), a.get(4)) {
        (Some(w), Some(h)) => (w.parse()?, h.parse()?),
        _ => (3840u32, 2160u32),
    };
    let text = std::fs::read_to_string(&a[1]).with_context(|| a[1].clone())?;
    let mut cfg: VoxelConfig = toml::Value::Table(text.parse()?).try_into()?;
    cfg.figures.plants = cubarium::voxel::figure::PlantDraw::Models;
    if cfg.sim.world.topology != Topology::Torus {
        bail!("{}: not a torus preset", a[1]);
    }
    std::fs::create_dir_all(out.join("panels"))?;
    let t0 = Instant::now();
    let s = cubarium_voxel_sim::saved::load(Path::new(&a[2]), &[]).map_err(anyhow::Error::msg)?;
    let mut sim = Sim::new(s.world, s.flora, s.fauna, SimConfig::with_threads(8), None);
    let mut log = format!("loaded {} (sim minute {})\n", a[2], s.minute);
    // The app's device: ray queries allowed, as the Godot app allows them.
    cubarium_gpu::wgpu_backend::allow_ray_queries(true);
    let mut ring_cfg = cfg.clone();
    ring_cfg.sim.world.topology = Topology::Ring;
    let mut sides = vec![side("torus", &cfg, &sim, size, &mut log)?, side("ring", &ring_cfg, &sim, size, &mut log)?];
    let (w, d) = (cfg.sim.world.width as f32, cfg.sim.world.depth as f32);
    let cam = |f: [f32; 3], across: f32| CoreCamera::framing(f, 30.0, 35.0, free_cam::FOV_Y_DEG, across, size);
    let views = [
        ("normal", cam([w * 0.5, 30.0, d * 0.5], 160.0)),
        ("whole", cam([w * 0.5, 19.0, d * 0.5], w.max(d) * 1.1)),
        ("seam", cam([1.0, 30.0, 1.0], 160.0)),
        ("maximum", CoreCamera::perspective([w * 0.5, 40.0, d * 0.5], 30.0, 15.0, free_cam::FOV_Y_DEG,
            cubarium_gpu::wgpu_backend::render_core::camera::ZOOM_MAX)),
    ];
    let mut labels = String::new();
    let arms = water_motion::arms("WRAP_WATERS")?;
    let named = std::env::var_os("WRAP_WATERS").is_some();
    for (vname, camera) in &views {
        if std::env::var_os("WRAP_NORMAL_WHOLE").is_some() && !matches!(*vname, "normal" | "whole") { continue; }
        for (arm, water) in &arms {
            for s in &mut sides {
                let base = s.look;
                s.look = water_motion::look(s.look, *water, arm)?;
                water_motion::weather_arm(&mut s.sink, &mut s.core, arm, sim.world().tick())?;
                s.core.set_sky(SkyLook::for_camera(camera));
                let (rgba, t) = steady(&mut s.core, &s.sink, camera, s.look, size)?;
                let (gpu, renderer) = s.sink.renderer_parts();
                s.core.set_counting(gpu, true);
                s.core.reset_history();
                s.core.render(gpu, renderer, &camera.view(size), s.look, size)?;
                let c = s.core.work_counts(gpu)?;
                s.core.set_counting(gpu, false);
                for l in c.water.extra_report() {
                    log.push_str(&format!("{vname} {} {arm} water: {l}\n", s.name));
                }
                let laps = s.core.laps(&camera.view(size), 0.0);
                let line = format!(
                    "{vname} {} {arm} (zoom {:.0}): {}; laps {}x{} {:?}; drawn: mesh {} (stamped {}), plants {} ({} instances), animals {} ({} draws)",
                    s.name,
                    camera.zoom,
                    times(&t),
                    laps.x.len(),
                    laps.z.len(),
                    laps,
                    c.mesh_laps,
                    c.glyph_laps,
                    c.life.plant_laps,
                    c.life.plant_instances,
                    c.life.figure_laps,
                    c.life.figure_draws
                );
                eprintln!("{line}");
                log.push_str(&line);
                log.push('\n');
                let name = if named { format!("{vname}-{}-{arm}", s.name) } else { format!("{vname}-{}", s.name) };
                layer_a_study::report(gpu, &out, &name)?;
                labels.push_str(&format!("{name}\t{vname}, {} {arm}: {:.2} ms GPU at {}x{}\n", s.name, t.frame(), size.0, size.1));
                cubarium_gpu::target::write_png(&out.join("panels").join(format!("{name}.png")), size.0, size.1, &rgba)?;
                std::fs::write(out.join("wrap.txt"), &log)?;
                s.look = base;
            }
        }
    }
    if std::env::var_os("TLAS_CAPTURE").is_some() {
        let tile = tlas_capture::dig(&mut sim)?;
        let camera = &views[0].1;
        for s in &mut sides {
            stage(&mut s.sink, &sim)?;
            let (gpu, renderer) = s.sink.renderer_parts();
            s.core.update_tiles(gpu, std::slice::from_ref(&tile))?;
            s.core.sync_meshes(gpu, renderer, s.sink.cells())?;
            s.core.set_sky(SkyLook::for_camera(camera));
            s.core.reset_history();
            let (rgba, _) = s.core.render(gpu, renderer, &camera.view(size), s.look, size)?;
            let line = format!("{} {}", s.name, tlas_capture::report(&s.core, true)?);
            eprintln!("{line}");
            log.push_str(&line);
            log.push('\n');
            cubarium_gpu::target::write_png(&out.join("panels").join(format!("partial-{}.png", s.name)), size.0, size.1, &rgba)?;
        }
    }
    log.push_str(&format!("done in {:.1} s\n", t0.elapsed().as_secs_f64()));
    std::fs::write(out.join("wrap.txt"), &log)?;
    std::fs::write(out.join("labels.tsv"), &labels)?;
    std::fs::write(out.join("DONE"), "wrap captures written\n")?;
    Ok(())
}
