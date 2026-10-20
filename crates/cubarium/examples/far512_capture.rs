//! FAR-512 captures (2026-10-20): the free camera's far views on the app's whole look
//! (`free_cam::app_look()`: Mesh{4}, the hardware sun where the device has ray queries, stamped
//! cells, life, water and the sky passes), headless (never a window). Built only with
//! `--features rtx`.
//!
//! `far512_capture OUT CONFIG SAVE wide|w512 [W H]`
//!
//! Views: `wide` (640x128x96): d-overview (the control), e-far (the strip across), c-close-up
//! (a near control, at an animal among plants);
//! `w512` (512x128x512): w512-far (the world across). Per view:
//! - GPU times (median of 5 after 2), every pass, the terrain alone and the whole look;
//! - one counted frame of the whole look (`RenderCore::set_counting`): texels shaded, reused,
//!   borrowed and fallen back, sun queries, plant fragments, samples and texels, laps drawn;
//! - parity: the whole look on Mesh{4} against the ray primary (adaptive 3x3, the march's sun):
//!   mean and p99 of |a - b| per channel, of 255 (`FAR_REF=0` skips it).
//!
//! Writes `OUT/panels/<view>-{mesh,ray}.png`, `OUT/labels.tsv`, `OUT/far.txt`, `OUT/DONE`.

use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result, bail};
use cubarium::sink::GpuTargetKind;
use cubarium::sink::gpu::voxel::hosted::free_cam;
use cubarium::sink::gpu::voxel::{VoxelGpuSink, VoxelGpuSinkOptions};
use cubarium::voxel::VoxelConfig;
use cubarium::voxel::project::Projection;
use cubarium_gpu::wgpu_backend::mesh_core::rtx::RtxPipelines;
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreLook, CoreTimes, CoreView, Primary, RenderCore, SkyLook, SunPath, WorkCounts};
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

/// Pixels whose largest channel differs at all.
fn differing(a: &[u8], b: &[u8]) -> usize {
    a.chunks_exact(4).zip(b.chunks_exact(4)).filter(|(p, q)| p[..3] != q[..3]).count()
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
        std::fs::write(self.out.join("far.txt"), &self.log)?;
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
        extra_plan: med(&|t| t.extra_plan),
        extra_jobs: med(&|t| t.extra_jobs),
        water: med(&|t| t.water),
        flag: med(&|t| t.flag),
        refine: med(&|t| t.refine),
        water_raster: med(&|t| t.water_raster),
        water_extra: med(&|t| t.water_extra),
        plants: med(&|t| t.plants),
        plant_vis: med(&|t| t.plant_vis),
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
        "frame {:.2} ms = primary {:.2} [raster {:.2}, shade {:.2}, extra {:.2} (plan {:.2}, jobs {:.2}), motion {:.2}] + water {:.2} + plants {:.2} [vis {:.2}, shade {:.2}] + animals {:.2} + sky {:.2} + bloom {:.2}",
        t.frame(),
        t.primary,
        t.raster,
        t.shade,
        t.extra,
        t.extra_plan,
        t.extra_jobs,
        t.primary - t.raster - t.shade - t.extra,
        t.water,
        t.plants,
        t.plant_vis,
        t.plants - t.plant_vis,
        t.figures,
        t.atmos,
        t.bloom
    )
}

fn counts(c: &WorkCounts) -> Vec<String> {
    let sun = if c.hardware_sun { "hardware" } else { "march" };
    let l = &c.life;
    vec![
        format!(
            "    shade: {} main texels ({} stamped), {} sun queries ({sun}), {} pixels listed",
            c.main, c.main_stamped, c.shade_suns, c.listed
        ),
        format!(
            "    extra: {} other texels ({} stamped): {} reused from a neighbour, {} shaded in full ({} past the cap with no texel of their class), {} borrowed under the cap ({} capped pixels)",
            c.other, c.other_stamped, c.reused, c.shaded, c.fallback, c.borrowed, c.capped_px
        ),
        format!(
            "    extra suns ({sun}): {} in full shades, {} cap probes ({} of them for a texel then shaded in full); {} of the full shades in the split's job pass",
            c.extra_suns, c.probes, c.probes_lost, c.jobs
        ),
        format!(
            "    plants: {} cells x {} laps = {} instances; visibility {} fragments run, {} written; shade {} pixels with samples ({} shown), {} samples ({} behind the terrain), {} texels shaded, {} sun queries ({sun})",
            l.plant_cells, l.plant_laps, l.plant_instances, c.plant_frags, c.plant_written, c.plant_pixels, c.plant_shown, c.plant_samples, c.plant_hidden, c.plant_texels, c.plant_suns
        ),
        format!(
            "    laps: mesh {} (stamped {}), plants {}, animals {} ({} draws, {} part instances)",
            c.mesh_laps, c.glyph_laps, l.plant_laps, l.figure_laps, l.figure_draws, l.figure_instances
        ),
    ]
}

fn view(run: &mut Run, sink: &VoxelGpuSink, core: &mut RenderCore, name: &str, camera: &CoreCamera, app: CoreLook) -> Result<()> {
    let size = run.size;
    let v = camera.view(size);
    run.note(format!("{name} (zoom {:.0}):", camera.zoom));
    core.set_sky(SkyLook { on: false, ..SkyLook::default() });
    let terrain = CoreLook { life: false, water: false, ..app };
    let (_, tt) = steady(core, sink, &v, terrain, size)?;
    run.note(format!("  terrain        {}", times(&tt)));
    core.set_sky(SkyLook::for_camera(camera));
    let (mesh, mt) = steady(core, sink, &v, app, size)?;
    run.note(format!("  whole look     {}", times(&mt)));
    {
        let (gpu, renderer) = sink.renderer_parts();
        core.set_counting(gpu, true);
        core.reset_history();
        let (counted, _) = core.render(gpu, renderer, &v, app, size)?;
        let c = core.work_counts(gpu)?;
        core.set_counting(gpu, false);
        let (mean, _, max) = compare(&counted, &mesh);
        run.note(format!("  counted frame (its picture against the timed one: mean {mean:.4}, max {max}):"));
        for line in counts(&c) {
            run.note(line);
        }
    }
    {
        // The extra pass in one, as before FAR-512's split.
        core.set_split_extra(false);
        let (one, ot) = steady(core, sink, &v, app, size)?;
        core.set_split_extra(true);
        let (mean, p99, max) = compare(&mesh, &one);
        run.note(format!(
            "  extra split vs one pass: {} px differ, mean {mean:.4}, p99 {p99}, max {max}; extra {:.2} vs {:.2} ms (frame {:.2} vs {:.2})",
            differing(&mesh, &one),
            mt.extra,
            ot.extra,
            mt.frame(),
            ot.frame()
        ));
    }
    {
        // The plant shade in one, as before FAR-512's split.
        core.set_split_plants(false);
        let (one, ot) = steady(core, sink, &v, app, size)?;
        core.set_split_plants(true);
        let (mean, p99, max) = compare(&mesh, &one);
        run.note(format!(
            "  plant shade split vs one pass: {} px differ, mean {mean:.4}, p99 {p99}, max {max}; plants {:.2} vs {:.2} ms (frame {:.2} vs {:.2})",
            differing(&mesh, &one),
            mt.plants,
            ot.plants,
            mt.frame(),
            ot.frame()
        ));
    }
    {
        // Every animal tile on every lap, as before FAR-512's culling.
        core.set_cull_figure_laps(false);
        let (all, at) = steady(core, sink, &v, app, size)?;
        core.set_cull_figure_laps(true);
        let (mean, p99, max) = compare(&mesh, &all);
        run.note(format!(
            "  animal laps culled vs all: {} px differ, mean {mean:.4}, p99 {p99}, max {max}; animals {:.2} vs {:.2} ms (frame {:.2} vs {:.2})",
            differing(&mesh, &all),
            mt.figures,
            at.figures,
            mt.frame(),
            at.frame()
        ));
    }
    if core.hardware_sun_drawn() {
        // The plants' sun marched, as before FAR-512 (the terrain's still in hardware).
        core.set_plant_hardware_sun(false);
        let (marched, pt) = steady(core, sink, &v, app, size)?;
        core.set_plant_hardware_sun(true);
        let (mean, p99, max) = compare(&mesh, &marched);
        run.note(format!(
            "  plants' sun hardware vs marched: {} px differ, mean {mean:.4}, p99 {p99}, max {max}; plants {:.2} vs {:.2} ms (frame {:.2} vs {:.2})",
            differing(&mesh, &marched),
            mt.plants,
            pt.plants,
            mt.frame(),
            pt.frame()
        ));
        if std::env::var_os("FAR_PANELS").is_some() {
            run.png(&format!("{name}-plants-marched"), &format!("{name}  plants' sun MARCHED"), &marched)?;
        }
    }
    run.png(&format!("{name}-mesh"), &format!("{name}  MESH 4x, the app's look: {:.1} ms", mt.frame()), &mesh)?;
    if std::env::var("FAR_REF").map_or(true, |v| v != "0") {
        let t = Instant::now();
        let reference = CoreLook { primary: Primary::Ray, sun: SunPath::March, ..app };
        let (ray, _) = steady(core, sink, &v, reference, size)?;
        let (mean, p99, max) = compare(&mesh, &ray);
        run.note(format!(
            "  parity: Mesh{{4}} vs Ray (adaptive 3x3, march) mean {mean:.3}/255, p99 {p99}, max {max} ({:.0} ms wall)",
            t.elapsed().as_secs_f64() * 1e3
        ));
        run.png(&format!("{name}-ray"), &format!("{name}  RAY reference (adaptive 3x3)"), &ray)?;
    }
    run.flush()
}

fn main() -> Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 4 {
        bail!("far512_capture OUT CONFIG SAVE wide|w512 [W H]");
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
    let sim = Sim::new(s.world, s.flora, s.fauna, SimConfig::with_threads(8), None);
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &cfg.sim.world)?;
    // The app's device: ray queries allowed, as the Godot app allows them.
    cubarium_gpu::wgpu_backend::allow_ray_queries(true);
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
    let mut core = {
        let (gpu, renderer) = sink.renderer_parts();
        RenderCore::new(gpu, renderer)?
    };
    let mut app = free_cam::app_look();
    {
        let (gpu, renderer) = sink.renderer_parts();
        core.sync_meshes(gpu, renderer, sink.cells())?;
        // `FAR_SUN=march`: the march's sun everywhere (a study of the hardware's share).
        if gpu.ray_queries() && std::env::var("FAR_SUN").map_or(true, |v| v != "march") {
            let pipes = RtxPipelines::build(gpu, core.mesh_pipelines())?;
            core.set_hardware_sun(gpu, pipes)?;
        } else {
            app.sun = SunPath::March;
        }
        let first = CoreCamera::framing([p.width as f32 * 0.5, 40.0, p.depth as f32 * 0.5], 30.0, 35.0, FOV, 120.0, size).view(size);
        core.render(gpu, renderer, &first, app, size)?;
        run.note(format!(
            "world {}x{}x{}, picture {}x{}, device {} (ray queries {}, hardware sun drawn {}); {} animals, {} plant stands",
            p.width,
            p.height,
            p.depth,
            size.0,
            size.1,
            gpu.name,
            gpu.ray_queries(),
            core.hardware_sun_drawn(),
            sim.fauna().view().animals.len(),
            sim.flora().view().stands.len()
        ));
    }
    let (wf, df) = (p.width as f32, p.depth as f32);
    let cam = |f: [f32; 3], yaw: f32, pitch: f32, across: f32| CoreCamera::framing(f, yaw, pitch, FOV, across, size);
    match mode {
        "wide" => {
            // RC-LOD's: d-overview over the lake's side of the strip, e-far the strip across.
            view(&mut run, &sink, &mut core, "d-overview", &cam([116.0, 30.0, df * 0.5], 20.0, 55.0, 240.0), app)?;
            view(&mut run, &sink, &mut core, "e-far", &cam([116.0, 30.0, df * 0.5], 20.0, 45.0, 640.0), app)?;
            // A near control: close up on the animal with the most plant stands within 3 m
            // (the middle of the strip's depth), where the splits list few pixels.
            let (fauna, flora) = (sim.fauna().view(), sim.flora().view());
            let vm = cfg.sim.world.voxel_m;
            let w = f64::from(p.width);
            let mut best: Option<(usize, [f32; 3])> = None;
            for an in fauna.animals {
                let (ax, az) = (an.pose.x / vm, an.pose.z / vm);
                if az < f64::from(p.depth) * 0.3 || az > f64::from(p.depth) * 0.75 {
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
            if let Some((_, focus)) = best {
                view(&mut run, &sink, &mut core, "c-close-up", &cam(focus, 25.0, 20.0, 40.0), app)?;
            }
        }
        "w512" => {
            let far = wf.max(df) * 1.1;
            view(&mut run, &sink, &mut core, "w512-far", &cam([wf * 0.5, 19.0, df * 0.5], 30.0, 40.0, far), app)?;
        }
        _ => bail!("mode {mode}: wide or w512"),
    }
    run.note(format!("done in {:.1} s", t0.elapsed().as_secs_f64()));
    run.flush()?;
    std::fs::write(out.join("DONE"), "far-512 captures written\n")?;
    Ok(())
}
