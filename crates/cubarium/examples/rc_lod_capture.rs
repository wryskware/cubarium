//! RC-LOD captures (2026-10-20): the free camera's far views on the mesh primary (4x MSAA),
//! headless (never a window). Per view: the GPU times (median of 5) with the terrain alone and
//! with life, water and the sky passes on; then the far-zoom shading cap against the uncapped
//! picture (mean and p99 of |capped - uncapped| per channel, of 255).
//!
//! `rc_lod_capture OUT CONFIG SAVE wide|w512 [W H]`
//!
//! Views: `wide` (640x128x96): d-overview at the lake, e-far (the strip across, the core
//! captures' angle) and z-strip (the farthest zoom); `w512` (512x128x512): far (the world
//! across, RTX-MESH's scale-far). Writes `OUT/panels/<view>-{uncapped,capped,diff}.png`,
//! `OUT/labels.tsv`, `OUT/lod.txt`, `OUT/DONE`.

use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result, bail};
use cubarium::sink::GpuTargetKind;
use cubarium::sink::gpu::voxel::{VoxelGpuSink, VoxelGpuSinkOptions};
use cubarium::voxel::VoxelConfig;
use cubarium::voxel::project::Projection;
use cubarium_gpu::wgpu_backend::mesh_core::ShadeCap;
use cubarium_gpu::wgpu_backend::render_core::camera::ZOOM_MAX;
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreLook, CoreTimes, CoreView, MESH_4X, RenderCore, SkyLook};
use cubarium_voxel_sim::{Sim, SimConfig};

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

/// Mean and 99th-percentile |a - b| per channel (of 255), and the largest.
fn compare(a: &[u8], b: &[u8]) -> (f64, u8, u8) {
    let mut hist = [0u64; 256];
    let (mut sum, mut n) = (0u64, 0u64);
    for (p, q) in a.chunks_exact(4).zip(b.chunks_exact(4)) {
        for i in 0..3 {
            let d = p[i].abs_diff(q[i]);
            sum += u64::from(d);
            n += 1;
            hist[d as usize] += 1;
        }
    }
    let mut acc = 0u64;
    let p99 = (0..256).find(|&i| {
        acc += hist[i];
        acc * 100 >= n * 99
    });
    let max = (0..256).rev().find(|&i| hist[i] > 0).unwrap_or(0);
    (sum as f64 / n.max(1) as f64, p99.unwrap_or(255) as u8, max as u8)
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

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(f64::NAN)
}

struct Run {
    out: PathBuf,
    size: (u32, u32),
    log: String,
    labels: String,
}

impl Run {
    fn note(&mut self, s: String) {
        eprintln!("{s}");
        self.log.push_str(&s);
        self.log.push('\n');
    }
    fn png(&mut self, name: &str, label: &str, rgba: &[u8]) -> Result<()> {
        self.labels.push_str(&format!("{name}\t{label}\n"));
        cubarium_gpu::target::write_png(&self.out.join("panels").join(format!("{name}.png")), self.size.0, self.size.1, rgba)
    }
    fn flush(&self) -> Result<()> {
        std::fs::write(self.out.join("lod.txt"), &self.log)?;
        std::fs::write(self.out.join("labels.tsv"), &self.labels)?;
        Ok(())
    }
}

/// The picture and the median GPU times of 5 frames (after 2 to settle).
fn steady(core: &mut RenderCore, sink: &VoxelGpuSink, view: &CoreView, look: CoreLook, size: (u32, u32)) -> Result<(Vec<u8>, CoreTimes)> {
    let (gpu, renderer) = sink.renderer_parts();
    let mut all = Vec::new();
    let mut last = Vec::new();
    for i in 0..7 {
        core.reset_history();
        let (rgba, t) = core.render(gpu, renderer, view, look, size)?;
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
        flag: med(&|t| t.flag),
        refine: med(&|t| t.refine),
        water_raster: med(&|t| t.water_raster),
        plants: med(&|t| t.plants),
        figures: med(&|t| t.figures),
        atmos: med(&|t| t.atmos),
        bloom: med(&|t| t.bloom),
        resolve: med(&|t| t.resolve),
        refined: all.first().map_or(0, |t| t.refined),
        ..CoreTimes::default()
    };
    Ok((last, t))
}

fn times(t: &CoreTimes) -> String {
    format!(
        "frame {:.2} ms (primary {:.2} [raster {:.2}, shade {:.2}, extra {:.2}, extra+motion {:.2}], water {:.2} [build+raster {:.2}], plants {:.2}, animals {:.2}, sky {:.2}, bloom {:.2})",
        t.frame(),
        t.primary,
        t.raster,
        t.shade,
        t.extra,
        t.primary - t.raster - t.shade,
        t.water,
        t.water_raster,
        t.plants,
        t.figures,
        t.atmos,
        t.bloom
    )
}

/// One view: the terrain alone and everything on, each uncapped and capped; the parity of
/// the cap on the full look.
fn view(run: &mut Run, sink: &VoxelGpuSink, core: &mut RenderCore, name: &str, camera: &CoreCamera, cap: ShadeCap) -> Result<()> {
    let size = run.size;
    let v = camera.view(size);
    let terrain = CoreLook { primary: MESH_4X, stamped: false, life: false, water: false, ..CoreLook::default() };
    let all = CoreLook { primary: MESH_4X, stamped: false, ..CoreLook::default() };
    let base = ShadeCap::default();
    run.note(format!("{name} (zoom {:.0}):", camera.zoom));
    for (what, look, sky) in [("terrain", terrain, false), ("life+water+sky", all, true)] {
        core.set_sky(if sky { SkyLook::for_camera(camera) } else { SkyLook { on: false, ..SkyLook::default() } });
        core.set_shade_cap(ShadeCap::OFF);
        let (un, ut) = steady(core, sink, &v, look, size)?;
        let base_run = if cap != base {
            core.set_shade_cap(base);
            Some(steady(core, sink, &v, look, size)?)
        } else {
            None
        };
        core.set_shade_cap(cap);
        let (ca, ct) = steady(core, sink, &v, look, size)?;
        let (mean, p99, max) = compare(&ca, &un);
        run.note(format!("  {what} uncapped {}", times(&ut)));
        if let Some((ref ba, ref bt)) = base_run {
            let (b_mean, b_p99, b_max) = compare(ba, &un);
            let (d_mean, d_p99, d_max) = compare(&ca, ba);
            run.note(format!("  {what} base 1px {}", times(bt)));
            run.note(format!("  {what} base vs uncapped: mean {b_mean:.3}/255, p99 {b_p99}, max {b_max}"));
            run.note(format!("  {what} capped   {}", times(&ct)));
            run.note(format!("  {what} capped vs uncapped: mean {mean:.3}/255, p99 {p99}, max {max}"));
            run.note(format!(
                "  {what} capped vs base: extra {:.2} -> {:.2} ms ({:+.2} ms), frame {:.2} -> {:.2} ms ({:+.2} ms), mean {d_mean:.3}/255, p99 {d_p99}, max {d_max}",
                bt.extra,
                ct.extra,
                ct.extra - bt.extra,
                bt.frame(),
                ct.frame(),
                ct.frame() - bt.frame()
            ));
        } else {
            run.note(format!("  {what} capped   {}", times(&ct)));
            run.note(format!("  {what} capped vs uncapped: mean {mean:.3}/255, p99 {p99}, max {max}"));
        }
        if std::env::var_os("RC_LOD_ARMS").is_some() {
            let arms = if sky {
                vec![
                    ShadeCap { plants_under_px: 0.0, ..cap },
                    ShadeCap { texels: 0, ..cap },
                    ShadeCap { plants_under_px: 0.75, ..cap },
                    ShadeCap { plants_under_px: 0.5, ..cap },
                    ShadeCap { texels: 0, plants_under_px: 0.5, ..cap },
                ]
            } else {
                vec![
                    ShadeCap { texels: 2, any_face: false, ..cap },
                    ShadeCap { texels: 2, any_face: false, under_px: 0.75, ..cap },
                    ShadeCap { texels: 3, any_face: false, ..cap },
                    ShadeCap { texels: 1, any_face: true, ..cap },
                    ShadeCap { classes: false, ..cap },
                ]
            };
            for arm in arms {
                core.set_shade_cap(arm);
                let (img, t) = steady(core, sink, &v, look, size)?;
                let (mean, p99, max) = compare(&img, &un);
                run.note(format!("  {what} arm {arm:?}: {}; vs uncapped mean {mean:.3}, p99 {p99}, max {max}", times(&t)));
            }
        }
        if sky {
            run.png(&format!("{name}-uncapped"), &format!("{name}  UNCAPPED, mesh 4x: {:.1} ms", ut.frame()), &un)?;
            run.png(&format!("{name}-capped"), &format!("{name}  CAPPED, cap {} under {:.2} px: {:.1} ms", cap.texels, cap.under_px, ct.frame()), &ca)?;
            run.png(&format!("{name}-diff"), &format!("{name}  |capped - uncapped| x4: mean {mean:.2}, p99 {p99}"), &diff_x4(&ca, &un))?;
        }
    }
    run.flush()
}

fn main() -> Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 4 {
        bail!("rc_lod_capture OUT CONFIG SAVE wide|w512 [W H]");
    }
    let out = PathBuf::from(&a[0]);
    let config = PathBuf::from(&a[1]);
    let mode = a[3].as_str();
    let size = match (a.get(4), a.get(5)) {
        (Some(w), Some(h)) => (w.parse()?, h.parse()?),
        _ => (1920u32, 1080u32),
    };
    let text = std::fs::read_to_string(&config).with_context(|| format!("{}", config.display()))?;
    let table: toml::Table = text.parse()?;
    let mut cfg: VoxelConfig = toml::Value::Table(table).try_into()?;
    cfg.figures.plants = cubarium::voxel::figure::PlantDraw::Models;
    std::fs::create_dir_all(out.join("panels"))?;
    let mut run = Run { out: out.clone(), size, log: String::new(), labels: String::new() };
    let t0 = Instant::now();
    let s = cubarium_voxel_sim::saved::load(Path::new(&a[2]), &[]).map_err(anyhow::Error::msg)?;
    run.note(format!("loaded {} (sim minute {})", a[2], s.minute));
    if cfg.px_per_voxel == cubarium::voxel::PX_AUTO {
        cfg.px_per_voxel = cubarium::voxel::cover_px_per_voxel(cfg.tilt_degrees, cfg.raster_height, &cfg.sim.world, size);
    }
    let sim = Sim::new(s.world, s.flora, s.fauna, SimConfig::with_threads(8), None);
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &cfg.sim.world)?;
    #[cfg(feature = "rtx")]
    if std::env::var_os("RC_LOD_RTX").is_some() || mode == "terrarium" {
        cubarium_gpu::wgpu_backend::allow_ray_queries(true);
    }
    let mut sink = VoxelGpuSink::new(
        &cfg,
        proj,
        VoxelGpuSinkOptions {
            target: GpuTargetKind::Headless,
            models: cubarium::voxel::load_models(&cfg),
            ..VoxelGpuSinkOptions::default()
        },
    )?;
    stage(&mut sink, &sim)?;
    stage(&mut sink, &sim)?;
    let p = sink.params();
    run.note(format!(
        "world {}x{}x{} (s={}), picture {}x{}, device {}; {} animals, {} plant stands",
        p.width,
        p.height,
        p.depth,
        p.s,
        size.0,
        size.1,
        sink.renderer_parts().0.name,
        sim.fauna().view().animals.len(),
        sim.flora().view().stands.len()
    ));
    let mut core = {
        let cells = sink.cells();
        let (gpu, renderer) = sink.renderer_parts();
        // Mutated only with the hardware sun (the workspace check builds without it).
        #[cfg_attr(not(feature = "rtx"), allow(unused_mut))]
        let mut core = RenderCore::new(gpu, renderer)?;
        #[cfg(feature = "rtx")]
        if gpu.ray_queries() && (std::env::var_os("RC_LOD_RTX").is_some() || mode == "terrarium") {
            core.sync_meshes(gpu, renderer, cells)?;
            let pipes = cubarium_gpu::wgpu_backend::mesh_core::rtx::RtxPipelines::build(gpu, core.mesh_pipelines())?;
            core.set_hardware_sun(gpu, pipes)?;
        }
        let _ = cells;
        core
    };
    let cap = core.effective_shade_cap(size.1);
    let (wf, df) = (p.width as f32, p.depth as f32);
    let cam = |f: [f32; 3], yaw: f32, pitch: f32, across: f32| CoreCamera::framing(f, yaw, pitch, FOV, across, size);
    match mode {
        "terrarium" => {
            let wv = sim.world().view();
            let top = (0..p.height).rev().find(|&y| wv.material_at(i64::from(p.width / 2), y, p.depth / 2).is_solid()).map_or(0.0, |y| y as f32 + 1.0);
            let mid = [wf * 0.5, top, df * 0.5];
            let pitch = cfg.tilt_degrees as f32;
            view(&mut run, &sink, &mut core, "whole", &cam(mid, 0.0, pitch, wf), cap)?;
            view(&mut run, &sink, &mut core, "zoomed", &cam(mid, 0.0, pitch, wf * 0.5), cap)?;
        }
        "wide" => {
            let wv = sim.world().view();
            // The lake (RC-WATER's capture's): the most water within 8 columns.
            let (pw, pd) = (p.width as usize, p.depth as usize);
            let mut depth = vec![0f32; pw * pd];
            let mut surface = vec![0f32; pw * pd];
            for z in 0..p.depth {
                for x in 0..p.width {
                    for y in 0..p.height {
                        let f = wv.free_at(i64::from(x), y, z) as f32;
                        if f > 0.0 {
                            depth[z as usize * pw + x as usize] += f;
                            surface[z as usize * pw + x as usize] = y as f32 + f;
                        }
                    }
                }
            }
            let mut lake = (0f32, [0f32; 3]);
            for z in (0..pd as i64).step_by(2) {
                for x in (0..pw as i64).step_by(2) {
                    let mut s = 0.0;
                    for dz in -8i64..=8 {
                        for dx in -8i64..=8 {
                            let zz = z + dz;
                            if dx * dx + dz * dz <= 64 && zz >= 0 && zz < pd as i64 {
                                s += depth[zz as usize * pw + (x + dx).rem_euclid(pw as i64) as usize];
                            }
                        }
                    }
                    if s > lake.0 {
                        lake = (s, [x as f32 + 0.5, surface[z as usize * pw + x as usize], z as f32 + 0.5]);
                    }
                }
            }
            let lake = lake.1;
            run.note(format!("lake focus ({:.0}, {:.0}, {:.0})", lake[0], lake[1], lake[2]));
            view(&mut run, &sink, &mut core, "d-overview", &cam([lake[0], lake[1], df * 0.5], 20.0, 55.0, 240.0), cap)?;
            view(&mut run, &sink, &mut core, "e-far", &cam([116.0, 30.0, df * 0.5], 20.0, 45.0, 640.0), cap)?;
            let mut z = cam([wf * 0.5, 30.0, df * 0.5], 20.0, 45.0, 640.0);
            z.zoom = ZOOM_MAX;
            view(&mut run, &sink, &mut core, "z-strip", &z, cap)?;
        }
        "w512" => {
            let far = wf.max(df) * 1.1;
            view(&mut run, &sink, &mut core, "w512-far", &cam([wf * 0.5, 19.0, df * 0.5], 30.0, 40.0, far), cap)?;
        }
        _ => bail!("mode {mode}: wide or w512"),
    }
    run.note(format!("done in {:.1} s", t0.elapsed().as_secs_f64()));
    run.flush()?;
    std::fs::write(out.join("DONE"), "rc-lod captures written\n")?;
    Ok(())
}
