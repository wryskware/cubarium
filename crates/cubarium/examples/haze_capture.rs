//! HAZE visual choices and isolated lap-culling timings, headless through labd.
//! Art direction: design/art-direction/Cubarium_Art_Direction_v0.1.md.
//! haze_capture OUT CONFIG SAVE W H stills|timing|smoke|cull|laps|motion
//! Median of five GPU samples after two warmups; all simulation clocks remain frozen.

use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Result, bail};
use cubarium::sink::GpuTargetKind;
use cubarium::sink::gpu::voxel::hosted::free_cam;
use cubarium::sink::gpu::voxel::{VoxelGpuSink, VoxelGpuSinkOptions};
use cubarium::voxel::VoxelConfig;
use cubarium::voxel::project::Projection;
use cubarium_gpu::wgpu_backend::mesh_core::rtx::RtxPipelines;
use cubarium_gpu::wgpu_backend::render_core::camera::{PITCH_MIN, ZOOM_MAX};
use cubarium_gpu::wgpu_backend::render_core::{
    CoreCamera, CoreLook, CoreTimes, RenderCore, SkyLook, SunPath,
};
use cubarium_voxel::config::Topology;
use cubarium_voxel_sim::{Sim, SimConfig};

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
fn steady(
    core: &mut RenderCore,
    sink: &VoxelGpuSink,
    camera: &CoreCamera,
    look: CoreLook,
    size: (u32, u32),
) -> Result<(Vec<u8>, CoreTimes, f64)> {
    let (gpu, renderer) = sink.renderer_parts();
    let view = camera.view(size);
    let mut all = Vec::new();
    let mut cull = Vec::new();
    let mut last = Vec::new();
    for i in 0..7 {
        core.reset_history();
        let (rgba, t) = core.render(gpu, renderer, &view, look, size)?;
        if let (true, Some(t)) = (i >= 2, t) {
            all.push(t);
            cull.push(core.meshes().map_or(0.0, |mesh| mesh.last_cull_ms()));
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
    Ok((last, t, median(cull)))
}

fn times(t: &CoreTimes) -> String {
    format!(
        "frame {:.2} ms = primary {:.2} [raster {:.2}, shade {:.2}, extra {:.2}] + water {:.2} [raster {:.2}, extra {:.2}] + plants {:.2} [vis {:.2}] + animals {:.2} + sky {:.2} + bloom {:.2}",
        t.frame(),
        t.primary,
        t.raster,
        t.shade,
        t.extra,
        t.water,
        t.water_raster,
        t.water_extra,
        t.plants,
        t.plant_vis,
        t.figures,
        t.atmos,
        t.bloom
    )
}

struct Side {
    sink: VoxelGpuSink,
    core: RenderCore,
    look: CoreLook,
}

fn side(
    name: &'static str,
    cfg: &VoxelConfig,
    sim: &Sim,
    size: (u32, u32),
    log: &mut String,
) -> Result<Side> {
    let proj = Projection::new(
        cfg.tilt_degrees,
        cfg.px_per_voxel,
        cfg.raster_height,
        &cfg.sim.world,
    )?;
    let mut sink = VoxelGpuSink::new(
        cfg,
        proj,
        VoxelGpuSinkOptions {
            target: GpuTargetKind::Headless,
            models: cubarium::voxel::load_models(cfg),
            ..VoxelGpuSinkOptions::default()
        },
    )?;
    stage(&mut sink, sim)?;
    stage(&mut sink, sim)?;
    let p = sink.params();
    let mut core = {
        let (gpu, renderer) = sink.renderer_parts();
        RenderCore::new(gpu, renderer)?
    };
    let mut look = free_cam::traced_four_samples();
    {
        let (gpu, renderer) = sink.renderer_parts();
        core.sync_meshes(gpu, renderer, sink.cells())?;
        if gpu.ray_queries() {
            let pipes = RtxPipelines::build(gpu, core.mesh_pipelines())?;
            core.set_hardware_sun(gpu, pipes)?;
        } else {
            look.sun = SunPath::March;
        }
        let first = CoreCamera::framing(
            [p.width as f32 * 0.5, 40.0, p.depth as f32 * 0.5],
            30.0,
            35.0,
            free_cam::FOV_Y_DEG,
            160.0,
            (160, 90),
        )
        .view((160, 90));
        core.render(gpu, renderer, &first, look, (160, 90))?;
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
    }
    Ok(Side { sink, core, look })
}

fn views(cfg: &VoxelConfig, size: (u32, u32)) -> Result<[(&'static str, CoreCamera); 4]> {
    let (w, d) = (cfg.sim.world.width as f32, cfg.sim.world.depth as f32);
    let focus = [w * 0.5, 40.0, d * 0.5];
    let frame =
        |pitch, across| CoreCamera::framing(focus, 30.0, pitch, free_cam::FOV_Y_DEG, across, size);
    // Match Hosted::today_camera's initial zoom and quantized pitch; pan the
    // focus over the lake without changing the app's normal framing.
    let projection = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &cfg.sim.world)?;
    let aspect = size.0 as f32 / size.1 as f32;
    let across = (projection.raster_w as f32).max(projection.raster_h as f32 * aspect) / projection.s as f32;
    let pitch = (projection.rise as f32).atan2(projection.s as f32).to_degrees();
    let play = CoreCamera::framing(focus, 0.0, pitch, free_cam::FOV_Y_DEG, across, size);
    let mut full_down = CoreCamera::perspective(focus, 30.0, 90.0, free_cam::FOV_Y_DEG, ZOOM_MAX);
    full_down.zoom = full_down.torus_zoom_max(size, w.max(d), cfg.light.torus_haze_start_worlds,
        cfg.light.torus_zoom_low_pitch_deg, cfg.light.torus_zoom_steep_pitch_deg, cfg.light.torus_zoom_haze_fraction);
    Ok([
        ("normal-play", play),
        ("mid-far", frame(35.0, w.max(d) * 1.1)),
        (
            "full-down",
            full_down,
        ),
        (
            "far-horizon",
            CoreCamera::perspective(focus, 30.0, PITCH_MIN, free_cam::FOV_Y_DEG, ZOOM_MAX),
        ),
    ])
}

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() != 6 {
        bail!("haze_capture OUT CONFIG SAVE W H stills|timing|smoke|cull|laps|motion");
    }
    let out = PathBuf::from(&a[0]);
    let size = (a[3].parse::<u32>()?, a[4].parse::<u32>()?);
    let mode = a[5].as_str();
    let text = std::fs::read_to_string(&a[1])?;
    let mut cfg: VoxelConfig = toml::Value::Table(text.parse()?).try_into()?;
    cfg.figures.plants = cubarium::voxel::figure::PlantDraw::Models;
    if cfg.sim.world.topology != Topology::Torus {
        bail!("the haze study needs a torus preset");
    }
    if mode == "laps" {
        // CPU only: no save load, worker pool, device or renderer is created.
        let dims = [cfg.sim.world.width as f32, cfg.sim.world.height as f32, cfg.sim.world.depth as f32];
        let full = if cfg.light.torus_haze_enabled {
            cfg.light.torus_haze_start_worlds * dims[0].max(dims[2])
                + cfg.light.torus_haze_ramp_worlds * dims[0].max(dims[2])
        } else { 0.0 };
        let mut rows = String::from("view,laps_before,laps_after\n");
        for (name, camera) in views(&cfg, size)? {
            let bare = camera.view(size);
            let culled = cubarium_gpu::wgpu_backend::render_core::CoreView { haze_full: full, ..bare };
            let laps = cubarium_gpu::wgpu_backend::mesh_core::laps_2d(&bare, dims, true, 0.0);
            let before = laps.in_view(&bare, dims, 0.0).count();
            let after = laps.in_view(&culled, dims, 0.0).count();
            println!("{name}: {before} -> {after}");
            rows.push_str(&format!("{name},{before},{after}\n"));
        }
        std::fs::create_dir_all(&out)?;
        std::fs::write(out.join("laps.csv"), rows)?;
        return Ok(());
    }
    std::fs::create_dir_all(out.join("panels"))?;
    let started = Instant::now();
    let saved =
        cubarium_voxel_sim::saved::load(Path::new(&a[2]), &[]).map_err(anyhow::Error::msg)?;
    let sim = Sim::new(
        saved.world,
        saved.flora,
        saved.fauna,
        SimConfig::with_threads(4),
        None,
    );
    let mut log = format!(
        "save {} minute {}; frozen clock; mode {mode}\n",
        a[2], saved.minute
    );
    cubarium_gpu::wgpu_backend::allow_ray_queries(true);
    let mut s = side("torus", &cfg, &sim, size, &mut log)?;
    let views = views(&cfg, size)?;
    if mode == "motion" {
        s.core.set_torus_haze(cfg.light.torus_haze_enabled, cfg.light.torus_haze_start_worlds,
            cfg.light.torus_haze_ramp_worlds, cfg.light.torus_haze_curve);
        for (name, camera) in &views {
            let dir = out.join(name);
            std::fs::create_dir_all(&dir)?;
            for i in 0..24 {
                let mut moving = *camera;
                moving.yaw_deg += -6.0 + 12.0 * i as f32 / 23.0;
                moving.zoom = (moving.zoom * (0.9 + 0.2 * i as f32 / 23.0)).min(ZOOM_MAX);
                s.core.set_sky(SkyLook::for_camera(&moving));
                s.core.reset_history();
                let (gpu, renderer) = s.sink.renderer_parts();
                let (rgba, _) = s.core.render(gpu, renderer, &moving.view(size), s.look, size)?;
                cubarium_gpu::target::write_png(&dir.join(format!("{i:03}.png")), size.0, size.1, &rgba)?;
            }
        }
        return Ok(());
    }
    let mut rows = String::from(
        "view,arm,enabled,start_worlds,ramp_worlds,curve,cull,width,height,frame_ms,mesh_raster_ms,water_raster_ms,cpu_cull_ms,laps_before,laps_after,mesh_laps,plant_laps,figure_laps\n",
    );
    let mut labels = String::new();
    for (vname, camera) in &views {
        if mode == "timing" && *vname == "full-down" {
            continue;
        }
        if mode == "smoke" && *vname != "far-horizon" {
            continue;
        }
        log.push_str(&format!("{vname}: pitch={} zoom={} focus={:?}\n", camera.pitch_deg, camera.zoom, camera.focus));
        s.core.set_sky(SkyLook::for_camera(camera));
        let default_arm = [("default", cfg.light.torus_haze_enabled, cfg.light.torus_haze_start_worlds,
            cfg.light.torus_haze_ramp_worlds, cfg.light.torus_haze_curve, true)];
        let arms: &[(&str, bool, f32, f32, f32, bool)] = match mode {
            "stills" => &[
                ("off", false, 1.25, 1.0, 2.0, false),
                ("quadratic", true, 1.25, 1.0, 2.0, true),
                ("linear", true, 1.25, 1.0, 1.0, true),
                ("later", true, 1.5, 1.0, 2.0, true),
            ],
            "timing" => &[
                ("unculled", true, 1.25, 1.0, 2.0, false),
                ("culled", true, 1.25, 1.0, 2.0, true),
                ("unculled2", true, 1.25, 1.0, 2.0, false),
            ],
            "cull" => &default_arm,
            "smoke" => &[("smoke", true, 1.25, 1.0, 2.0, true)],
            _ => bail!("unknown mode {mode}"),
        };
        for &(name, enabled, start, ramp, curve, cull) in arms {
            s.core.set_torus_haze(enabled, start, ramp, curve);
            s.core.set_cull_haze_laps(cull);
            let (before, after) = s.core.haze_lap_counts(&camera.view(size), s.look, size);
            let (rgba, t, cull_ms) = steady(&mut s.core, &s.sink, camera, s.look, size)?;
            let (gpu, renderer) = s.sink.renderer_parts();
            s.core.set_counting(gpu, true);
            s.core.reset_history();
            s.core
                .render(gpu, renderer, &camera.view(size), s.look, size)?;
            let counts = s.core.work_counts(gpu)?;
            s.core.set_counting(gpu, false);
            let line = format!(
                "{vname} {name}: {}; CPU cull {cull_ms:.4} ms; laps {before} -> {after}; mesh {}, plants {}, figures {}",
                times(&t),
                counts.mesh_laps,
                counts.life.plant_laps,
                counts.life.figure_laps
            );
            eprintln!("{line}");
            log.push_str(&line);
            log.push('\n');
            rows.push_str(&format!(
                "{vname},{name},{enabled},{start},{ramp},{curve},{cull},{},{},{:.6},{:.6},{:.6},{cull_ms:.6},{before},{after},{},{},{}\n",
                size.0,
                size.1,
                t.frame(),
                t.raster,
                t.water_raster,
                counts.mesh_laps,
                counts.life.plant_laps,
                counts.life.figure_laps
            ));
            if mode != "timing" {
                let file = format!("{vname}-{name}");
                cubarium_gpu::target::write_png(
                    &out.join("panels").join(format!("{file}.png")),
                    size.0,
                    size.1,
                    &rgba,
                )?;
                labels.push_str(&format!("{file}\t{vname}: enabled={enabled}, start={start}, ramp={ramp} world-widths, curve={curve}\n"));
            }
            std::fs::write(out.join("haze.txt"), &log)?;
            std::fs::write(out.join("timing.csv"), &rows)?;
        }
    }
    log.push_str(&format!(
        "elapsed {:.1} s\n",
        started.elapsed().as_secs_f64()
    ));
    std::fs::write(out.join("haze.txt"), log)?;
    std::fs::write(out.join("labels.tsv"), labels)?;
    std::fs::write(out.join("DONE"), "captures and timings complete\n")?;
    Ok(())
}
