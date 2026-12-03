//! WATER-FADE-2 capture-only shallow pond. No simulation, save writes or window.
//! `water_fade_capture OUT calm|storm|today W H [motion]`
//! Identical fixture and camera source is compiled against both renderer commits.
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use anyhow::{Context, Result, ensure};
use cubarium::sink::GpuTargetKind;
use cubarium::sink::gpu::voxel::{VoxelGpuSink, VoxelGpuSinkOptions};
use cubarium::voxel::VoxelConfig;
use cubarium::voxel::project::Projection;
use cubarium_gpu::voxel::{PART_NONE, SLOW_PLANES, VoxelStaging, VoxelTexel, write_upload};
use cubarium_gpu::wgpu_backend::mesh_core::rtx::RtxPipelines;
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreLook, RenderCore, SkyLook};

// These dimensions and depths describe a capture fixture, never ecological defaults.
const VOXEL_M: f32 = 0.125;

fn cells(p: &cubarium_gpu::VoxelParams, maximum_mm: f32) -> Vec<VoxelTexel> {
    let mut cells = vec![VoxelTexel::default(); p.voxel_count()];
    let at = |x, y, z| VoxelStaging::index(p.width, p.height, x, y, z);
    for z in 0..p.depth {
        for x in 0..p.width {
            // A shallow ellipse on textured ground, surrounded by dry shore. Its left
            // edge crosses wet film -> surface ramp -> full water within one view.
            let dx = (x as f32 + 0.5 - 32.0) / 25.0;
            let dz = (z as f32 + 0.5 - 18.0) / 14.0;
            let weight = (1.0 - dx * dx - dz * dz).max(0.0);
            cells[at(x, 0, z)] = VoxelTexel::pack(
                if (x / 5 + z / 4) % 5 == 0 { 2 } else { 3 },
                PART_NONE,
                0.0,
                true,
                0.0,
                0,
            );
            if weight > 0.0 && maximum_mm > 0.0 {
                let free = maximum_mm * weight / (1000.0 * VOXEL_M);
                cells[at(x, 1, z)] = VoxelTexel::pack(0, PART_NONE, free, false, 0.0, 0);
            }
            if (x == 4 || x == 59) && (9..27).contains(&z) {
                cells[at(x, 1, z)] = VoxelTexel::pack(2, PART_NONE, 0.0, true, 0.0, 0);
            }
        }
    }
    cells
}

fn stage(sink: &mut VoxelGpuSink, cells: &[VoxelTexel], serial: u64) -> Result<()> {
    let p = sink.params();
    ensure!(
        sink.renderer_mut().stage([serial; SLOW_PLANES], |st| {
            st.owed.mark_full();
            write_upload(
                cells, p.width, p.height, p.depth, st.owed, st.voxels, st.carried,
            );
            st.roof.fill(0);
            st.glyphs.fill(0);
            st.sky.fill(255);
            st.canopy.fill(0);
            st.glow.fill(0);
        }),
        "fixture upload slot unavailable"
    );
    sink.render()
}

fn main() -> Result<()> {
    let _shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let args: Vec<String> = std::env::args().skip(1).collect();
    ensure!(
        args.len() >= 4,
        "water_fade_capture OUT calm|storm|today W H [motion]"
    );
    let out = PathBuf::from(&args[0]);
    let weather = &args[1];
    let size = (args[2].parse::<u32>()?, args[3].parse::<u32>()?);
    let motion = args.get(4).is_some_and(|s| s == "motion");
    std::fs::create_dir_all(&out)?;
    let mut cfg: VoxelConfig = toml::Value::Table(
        r#"
        tilt_degrees = 35.0
        px_per_voxel = 24
        raster_height = 1080
        lighting = "lit"
        haze = 0.0
        dither = 0.0
        [world]
        width = 64
        height = 12
        depth = 36
        voxel_m = 0.125
    "#
        .parse::<toml::Table>()?,
    )
    .try_into()?;
    // The same [water] defaults used by the app supply the film settings on tip.
    cfg.figures.plants = cubarium::voxel::figure::PlantDraw::Models;
    // The initial WGSL smoke stays within 160x90 for both free and fixed paths.
    if size.1 <= 90 {
        cfg.px_per_voxel = 1;
        cfg.raster_height = size.1 as u16;
    }
    let projection = Projection::new(
        cfg.tilt_degrees,
        cfg.px_per_voxel,
        cfg.raster_height,
        &cfg.sim.world,
    )?;
    cubarium_gpu::wgpu_backend::allow_ray_queries(true);
    let mut sink = VoxelGpuSink::new(
        &cfg,
        projection,
        VoxelGpuSinkOptions {
            target: GpuTargetKind::Headless,
            ..Default::default()
        },
    )?;
    let initial = cells(&sink.params(), 45.0);
    stage(&mut sink, &initial, 1)?;
    let mut core = {
        let (gpu, renderer) = sink.renderer_parts();
        let mut core = RenderCore::new(gpu, renderer)?;
        core.sync_meshes(gpu, renderer, &initial)?;
        if gpu.ray_queries() {
            let pipes = RtxPipelines::build(gpu, core.mesh_pipelines())?;
            core.set_hardware_sun(gpu, pipes)?;
        }
        core
    };
    let storm = weather == "storm";
    ensure!(
        storm || matches!(weather.as_str(), "calm" | "today"),
        "unknown weather"
    );
    sink.renderer_mut()
        .set_weather(cubarium_gpu::weather::Weather {
            rain: if storm {
                cubarium_gpu::weather::Rain::Downpour
            } else {
                cubarium_gpu::weather::Rain::Clear
            },
            rain_m_per_s: if storm { 0.0001 } else { 0.0 },
            cloud_cover: if storm { 1.0 } else { 0.0 },
            ..cubarium_gpu::weather::Weather::CLEAR_NOON
        });
    let mut look: CoreLook = cubarium::sink::gpu::voxel::hosted::free_cam::traced_four_samples();
    cfg.water.apply(&mut look)?;
    if weather == "today" {
        look.water_screen = None;
        look.water_weather = None;
    }
    core.set_water_weather_wind(Some(if storm { 1.75 } else { 0.0 }));
    core.reset_water_weather();
    // Let normal weather easing settle before comparing; no world advances.
    let tick0 = 6000;
    sink.set_clock(0, 0.0);
    sink.set_clock(tick0, 0.0);
    sink.render()?;
    let camera = CoreCamera::framing([28.0, 1.0, 18.0], 20.0, 35.0, 35.0, 42.0, size);
    core.set_sky(SkyLook::for_camera(&camera));
    let view = camera.view(size);
    for _ in 0..3 {
        let (gpu, renderer) = sink.renderer_parts();
        let rgba = core.render(gpu, renderer, &view, look, size)?.0;
        cubarium_gpu::target::write_png(&out.join("free.png"), size.0, size.1, &rgba)?;
    }
    let p = sink.params();
    cubarium_gpu::target::write_png(
        &out.join("fixed.png"),
        p.raster_w,
        p.raster_h,
        &sink.read_raster()?,
    )?;
    if motion {
        let mut enc = Command::new("ffmpeg")
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "rawvideo",
                "-pix_fmt",
                "rgba",
                "-s",
            ])
            .arg(format!("{}x{}", size.0, size.1))
            .args([
                "-r", "30", "-i", "pipe:0", "-an", "-c:v", "libx264", "-threads", "4", "-preset",
                "fast", "-crf", "0", "-pix_fmt", "yuv444p", "-fs", "200M",
            ])
            .arg(out.join("motion-scratch.mkv"))
            .stdin(Stdio::piped())
            .spawn()
            .context("start streaming encoder")?;
        let mut input = enc.stdin.take().context("encoder stdin")?;
        let result = (|| -> Result<()> {
            for frame in 0..600 {
                let t = frame as f32 / 599.0;
                // One filling and one drying interval, including a moment of dry ground.
                let depth_mm = 45.0 * (std::f32::consts::PI * t).sin().max(0.0);
                let fresh = cells(&sink.params(), depth_mm);
                stage(&mut sink, &fresh, 2 + frame)?;
                let ticks = frame as f64 * 20.0 / 30.0;
                sink.set_clock(tick0 + ticks.floor() as u64, ticks.fract());
                sink.render()?;
                let (gpu, renderer) = sink.renderer_parts();
                let rgba = core.render(gpu, renderer, &view, look, size)?.0;
                input.write_all(&rgba)?;
            }
            Ok(())
        })();
        drop(input);
        let status = enc.wait()?;
        result?;
        ensure!(status.success(), "streaming encoder failed");
    }
    std::fs::write(
        out.join("DONE"),
        "Shallow pond fixture captured; depth is a capture override.\n",
    )?;
    Ok(())
}
