//! RTX-APP captures (2026-10-20): the app's free-camera look (`CoreLook::four_samples()`: the mesh
//! primary at 4x) with its sun traced by the RTX cores (`SunPath::Hardware`) against the
//! march (`SunPath::March`), on a device opened the way the app opens its own
//! (`wgpu_backend::allow_ray_queries`), headless (never a window). Built only with
//! `--features rtx`.
//!
//! `rtx_app_capture OUT CONFIG SAVE [W H] [ticks=N]`
//!
//! - The device, the render core's pipelines and the hardware sun's, timed (the first frames
//!   march until the hardware sun's are handed in, as V does in the app).
//! - Per view (a-e, a glyph close-up, b-slice; then life on; then water, life and the sky
//!   passes at the lake): both suns' pictures, their difference (pixels whose largest channel
//!   differs at all, mean and max of 255) and GPU times (median of 5).
//! - A running world: `ticks` sim ticks (default 60), each staged, the meshes synced from the
//!   CPU-side cells and the acceleration structures brought up to them (waited on, timed):
//!   chunks remeshed, terrain and stop BLASes rebuilt, times.
//! - Digs: the structures synced after each, then a frame against one from structures built
//!   afresh (they must agree).
//! - The fallback, first, on the world as loaded: a second device opened with ray queries
//!   refused (as on an adapter without them): `CoreLook::four_samples()` there draws the march's
//!   picture; and today's walk on both devices (the walk must not change).
//!
//! Writes `OUT/panels/<view>-{hw,march,diff}.png`, `OUT/labels.tsv`, `OUT/rtx-app.txt`,
//! `OUT/DONE`.

use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result, bail, ensure};
use cubarium::sink::GpuTargetKind;
use cubarium::sink::gpu::voxel::{VoxelGpuSink, VoxelGpuSinkOptions};
use cubarium::voxel::VoxelConfig;
use cubarium::voxel::project::Projection;
use cubarium_gpu::wgpu_backend::mesh_core::rtx::RtxPipelines;
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreLook, CoreTimes, CoreView, RenderCore, SkyLook, SunPath, TileBox};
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

/// Pixels whose largest channel differs at all, the mean |a - b| per channel and the max.
fn compare(a: &[u8], b: &[u8]) -> (u64, f64, u8) {
    let (mut px, mut sum, mut n, mut max) = (0u64, 0u64, 0u64, 0u8);
    for (p, q) in a.chunks_exact(4).zip(b.chunks_exact(4)) {
        let mut m = 0u8;
        for i in 0..3 {
            let d = p[i].abs_diff(q[i]);
            sum += u64::from(d);
            n += 1;
            m = m.max(d);
        }
        max = max.max(m);
        px += u64::from(m > 0);
    }
    (px, sum as f64 / n.max(1) as f64, max)
}

fn diff_x16(a: &[u8], b: &[u8]) -> Vec<u8> {
    a.chunks_exact(4)
        .zip(b.chunks_exact(4))
        .flat_map(|(p, q)| {
            let d = |i: usize| p[i].abs_diff(q[i]).saturating_mul(16);
            [d(0), d(1), d(2), 255]
        })
        .collect()
}

fn median(mut v: Vec<f64>) -> f64 {
    v.retain(|x| !x.is_nan());
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(f64::NAN)
}

fn max_of(v: &[f64]) -> f64 {
    v.iter().copied().filter(|x| !x.is_nan()).fold(f64::NAN, f64::max)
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
        std::fs::write(self.out.join("rtx-app.txt"), &self.log)?;
        std::fs::write(self.out.join("labels.tsv"), &self.labels)?;
        Ok(())
    }
}

/// The picture, the median GPU times of 5 frames (after 2 to settle), and whether the sun was
/// traced in hardware on every one of them.
fn steady(core: &mut RenderCore, sink: &VoxelGpuSink, view: &CoreView, look: CoreLook, size: (u32, u32)) -> Result<(Vec<u8>, CoreTimes, bool)> {
    let (gpu, renderer) = sink.renderer_parts();
    let (mut all, mut last, mut hw) = (Vec::new(), Vec::new(), true);
    for i in 0..7 {
        core.reset_history();
        core.sync_meshes(gpu, renderer, sink.cells())?;
        let (rgba, t) = core.render(gpu, renderer, view, look, size)?;
        hw &= core.hardware_sun_drawn();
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
        water: med(&|t| t.water),
        flag: med(&|t| t.flag),
        refine: med(&|t| t.refine),
        water_raster: med(&|t| t.water_raster),
        water_extra: med(&|t| t.water_extra),
        plants: med(&|t| t.plants),
        figures: med(&|t| t.figures),
        atmos: med(&|t| t.atmos),
        bloom: med(&|t| t.bloom),
        resolve: med(&|t| t.resolve),
        ..CoreTimes::default()
    };
    Ok((last, t, hw))
}

fn times(t: &CoreTimes) -> String {
    format!(
        "frame {:.2} ms (primary {:.2}: raster {:.2}, shade {:.2}, extra {:.2}; water {:.2}, water raster {:.2}, plants {:.2}, animals {:.2}, sky {:.2}, bloom {:.2})",
        t.frame(), t.primary, t.raster, t.shade, t.primary - t.raster - t.shade, t.water, t.water_raster, t.plants, t.figures, t.atmos, t.bloom
    )
}

/// One view drawn with both suns.
fn pair(run: &mut Run, sink: &VoxelGpuSink, core: &mut RenderCore, name: &str, view: &CoreView, look: CoreLook) -> Result<(u64, f64, f64)> {
    let size = run.size;
    let (march, mt, _) = steady(core, sink, view, CoreLook { sun: SunPath::March, ..look }, size)?;
    let (hw, ht, traced) = steady(core, sink, view, CoreLook { sun: SunPath::Hardware, ..look }, size)?;
    ensure!(traced, "{name}: the hardware sun was not drawn");
    let (px, mean, max) = compare(&hw, &march);
    run.note(format!("{name}: |hw - march| {px} px differ, mean {mean:.4}/255, max {max}"));
    run.note(format!("  march {}", times(&mt)));
    run.note(format!("  hw    {}", times(&ht)));
    run.png(&format!("{name}-march"), &format!("{name}  MESH 4x, sun MARCHED: {:.1} ms", mt.frame()), &march)?;
    run.png(&format!("{name}-hw"), &format!("{name}  MESH 4x, sun traced by the RTX cores: {:.1} ms", ht.frame()), &hw)?;
    run.png(&format!("{name}-diff"), &format!("{name}  |hw - march| x16: {px} px differ, max {max}"), &diff_x16(&hw, &march))?;
    run.flush()?;
    Ok((px, mt.frame(), ht.frame()))
}

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 3 {
        bail!("rtx_app_capture OUT CONFIG SAVE [W H] [ticks=N]");
    }
    let out = PathBuf::from(&a[0]);
    let config = PathBuf::from(&a[1]);
    let size = match (a.get(3), a.get(4)) {
        (Some(w), Some(h)) if !w.contains('=') => (w.parse()?, h.parse()?),
        _ => (1920u32, 1080u32),
    };
    let ticks: u32 = a.iter().find_map(|s| s.strip_prefix("ticks=")).map_or(Ok(60), str::parse)?;
    let text = std::fs::read_to_string(&config).with_context(|| format!("{}", config.display()))?;
    let table: toml::Table = text.parse()?;
    let mut cfg: VoxelConfig = toml::Value::Table(table).try_into()?;
    // Plants as models (the plant pass), animals as models (the figure pass): the life views.
    cfg.figures.plants = cubarium::voxel::figure::PlantDraw::Models;
    std::fs::create_dir_all(out.join("panels"))?;
    let mut run = Run { out: out.clone(), size, log: String::new(), labels: String::new() };
    let t0 = Instant::now();
    let s = cubarium_voxel_sim::saved::load(Path::new(&a[2]), &[]).map_err(anyhow::Error::msg)?;
    run.note(format!("loaded {} (sim minute {})", a[2], s.minute));
    let mut sim = Sim::new(s.world, s.flora, s.fauna, SimConfig::with_threads(8), None);
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &cfg.sim.world)?;
    let options = || VoxelGpuSinkOptions {
        target: GpuTargetKind::Headless,
        models: cubarium::voxel::load_models(&cfg),
        ..VoxelGpuSinkOptions::default()
    };
    // The app's device: ray queries allowed, as the Godot app allows them.
    cubarium_gpu::wgpu_backend::allow_ray_queries(true);
    let t = Instant::now();
    let mut sink = VoxelGpuSink::new(&cfg, proj, options())?;
    let open_ms = t.elapsed().as_secs_f64() * 1e3;
    stage(&mut sink, &sim)?;
    stage(&mut sink, &sim)?;
    let p = sink.params();
    {
        let gpu = sink.renderer_parts().0;
        run.note(format!(
            "world {}x{}x{}, picture {}x{}, device {} (ray queries: {}); sink opened in {open_ms:.0} ms",
            p.width, p.height, p.depth, size.0, size.1, gpu.name, gpu.ray_queries()
        ));
        ensure!(gpu.ray_queries(), "this adapter gave no ray queries: nothing to compare");
    }
    let mut core = {
        let (gpu, renderer) = sink.renderer_parts();
        let t = Instant::now();
        let core = RenderCore::new(gpu, renderer)?;
        run.note(format!("render core pipelines compiled in {:.1} s", t.elapsed().as_secs_f64()));
        core
    };
    let app = CoreLook { sun: SunPath::HardwarePlantMarch, ..CoreLook::four_samples() };
    ensure!(app.sun.hardware(), "the app's look traces the sun in hardware");
    // V before the hardware sun's pipelines: the march draws.
    let first = CoreCamera::framing([p.width as f32 * 0.5, 40.0, p.depth as f32 * 0.5], 30.0, 35.0, FOV, 120.0, size).view(size);
    {
        let (gpu, renderer) = sink.renderer_parts();
        core.sync_meshes(gpu, renderer, sink.cells())?;
        let t = Instant::now();
        core.render(gpu, renderer, &first, app, size)?;
        run.note(format!(
            "first app frame before the hardware sun's pipelines: {:.1} ms wall, traced in hardware: {}",
            t.elapsed().as_secs_f64() * 1e3,
            core.hardware_sun_drawn()
        ));
        let t = Instant::now();
        let pipes = RtxPipelines::build(gpu, core.mesh_pipelines())?;
        run.note(format!("hardware sun pipelines (shade + extra, 1x and multisampled) compiled in {:.1} s", t.elapsed().as_secs_f64()));
        core.set_hardware_sun(gpu, pipes)?;
        let t = Instant::now();
        core.render(gpu, renderer, &first, app, size)?;
        let b = core.hardware_sun_build().context("the first hardware frame built no structures")?;
        run.note(format!(
            "first hardware frame: {:.1} ms wall (with the first build: {} terrain BLASes, {} triangles; {} stop BLASes, {} triangles over {} stop cells, faces {:.1} ms CPU; TLAS {} instances; build wall {:.1} ms), traced in hardware: {}",
            t.elapsed().as_secs_f64() * 1e3, b.blas, b.triangles, b.stop_blas, b.stop_triangles, b.stop_cells, b.stop_ms, b.instances, b.wall_ms, core.hardware_sun_drawn()
        ));
    }

    // The fallback, and today's walk on both devices, on the world as loaded: a second
    // device opened with ray queries refused (as on an adapter without them).
    {
        cubarium_gpu::wgpu_backend::allow_ray_queries(false);
        let mut plain = VoxelGpuSink::new(&cfg, proj, options())?;
        cubarium_gpu::wgpu_backend::allow_ray_queries(true);
        stage(&mut plain, &sim)?;
        stage(&mut plain, &sim)?;
        let (walk_here, walk_plain) = (sink.read_headless_output()?, plain.read_headless_output()?);
        let (px, _, max) = compare(&walk_here, &walk_plain);
        run.note(format!(
            "today's walk on the device with ray queries against one without: {px} px differ (max {max}); bytes equal: {}",
            walk_here == walk_plain
        ));
        let (gpu, renderer) = plain.renderer_parts();
        ensure!(!gpu.ray_queries(), "the refused device has ray queries");
        let t = Instant::now();
        let mut other = RenderCore::new(gpu, renderer)?;
        run.note(format!("fallback device: render core pipelines in {:.1} s", t.elapsed().as_secs_f64()));
        other.sync_meshes(gpu, renderer, plain.cells())?;
        let look = CoreLook { life: false, water: false, ..app };
        other.set_sky(SkyLook { on: false, ..SkyLook::default() });
        core.set_sky(SkyLook { on: false, ..SkyLook::default() });
        let (fallback, _) = other.render(gpu, renderer, &first, look, size)?;
        let traced = other.hardware_sun_drawn();
        let (gpu, renderer) = sink.renderer_parts();
        core.reset_history();
        let (march, _) = core.render(gpu, renderer, &first, CoreLook { sun: SunPath::March, ..look }, size)?;
        let (px, _, max) = compare(&fallback, &march);
        run.note(format!(
            "fallback: the app's look (sun: Hardware) on the device without ray queries traced in hardware: {traced}; against the march on the RTX device: {px} px differ (max {max})"
        ));
    }

    // The captures' foci (mesh_glyphs_capture's).
    let (wv, fauna, flora) = (sim.world().view(), sim.fauna().view(), sim.flora().view());
    let vm = cfg.sim.world.voxel_m;
    let w = f64::from(p.width);
    let wet = |x: i64, z: u32| (0..p.height).any(|y| wv.free_at(x, y, z) > 0.05);
    let deep = (f64::from(p.depth) * 0.3, f64::from(p.depth) * 0.75);
    let r = (3.0 / vm) as i64;
    let mut best: Option<(usize, [f32; 3])> = None;
    for an in fauna.animals {
        let (ax, az) = (an.pose.x / vm, an.pose.z / vm);
        if az < deep.0 || az > deep.1 {
            continue;
        }
        let (mut n_wet, mut cols) = (0usize, 0usize);
        for dz in -r..=r {
            for dx in -r..=r {
                let z = az as i64 + dz;
                if dx * dx + dz * dz > r * r || z < 0 || z >= i64::from(p.depth) {
                    continue;
                }
                cols += 1;
                n_wet += usize::from(wet(ax as i64 + dx, z as u32));
            }
        }
        if n_wet * 8 > cols {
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
    let mut gcount = vec![0u32; (p.width.div_ceil(8) * p.depth.div_ceil(8)) as usize];
    let mut gtop = vec![0u32; gcount.len()];
    for (i, t) in sink.cells().iter().enumerate() {
        let [r, g, ..] = t.0;
        let part = (r >> 2) & 7;
        let stays = r & 3 == 0 && (matches!(part, 4..=6) || ((1..=3).contains(&part) && g != 0));
        if stays {
            let i = i as u32;
            let (x, y, z) = (i % p.width, (i / p.width) % p.height, i / (p.width * p.height));
            if f64::from(z) < deep.0 || f64::from(z) > deep.1 {
                continue;
            }
            let k = ((z / 8) * p.width.div_ceil(8) + x / 8) as usize;
            gcount[k] += 1;
            gtop[k] = gtop[k].max(y);
        }
    }
    let (gk, _) = gcount.iter().enumerate().max_by_key(|(_, c)| **c).context("no columns")?;
    let gw = p.width.div_ceil(8) as usize;
    let gfocus = [(gk % gw) as f32 * 8.0 + 4.0, gtop[gk] as f32, (gk / gw) as f32 * 8.0 + 4.0];
    run.note(format!(
        "terrain focus ({:.0}, {:.0}, {:.0}); lake focus ({:.0}, {:.0}, {:.0}); glyph focus ({:.0}, {:.0}, {:.0})",
        focus[0], focus[1], focus[2], lake[0], lake[1], lake[2], gfocus[0], gfocus[1], gfocus[2]
    ));

    let cam = |f: [f32; 3], yaw: f32, pitch: f32, across: f32| CoreCamera::framing(f, yaw, pitch, FOV, across, size);
    let mid = |f: [f32; 3]| [f[0], f[1], p.depth as f32 * 0.5];
    let b = |f| cam(f, 35.0, 35.0, 120.0);
    let c = |f| cam(f, 25.0, 20.0, 40.0);
    let d = |f| cam(mid(f), 20.0, 55.0, 240.0);
    let e = cam([focus[0], 30.0, p.depth as f32 * 0.5], 20.0, 45.0, 640.0);
    let g = cam(gfocus, 30.0, 30.0, 24.0);

    let base = CoreLook { stamped: true, life: false, water: false, ..app };
    core.set_sky(SkyLook { on: false, ..SkyLook::default() });
    let mut worst = 0u64;
    run.note("-- the app's look, stamped on (life, water and sky off)".into());
    {
        let (cw, ch) = (size.0 / 2, size.1 / 2);
        let fx_px = (focus[0] * p.s as f32) as i32;
        let fy_px = p.base - (focus[1] * p.s as f32) as i32 - (focus[2] * p.rise as f32) as i32;
        let x0 = fx_px - cw as i32 / 2;
        let y0 = (fy_px - ch as i32 / 2).clamp(0, (p.raster_h as i32 - ch as i32).max(0));
        let today = CoreView::oblique(p.s, p.rise, p.base, x0 as f32, y0 as f32, 2.0, size);
        worst = worst.max(pair(&mut run, &sink, &mut core, "a-today-view", &today, base)?.0);
    }
    for (name, camera) in [("b-three-quarter", b(focus)), ("c-close-up", c(focus)), ("d-overview", d(focus)), ("e-far", e), ("g-glyph-close", g)] {
        worst = worst.max(pair(&mut run, &sink, &mut core, name, &camera.view(size), base)?.0);
    }
    {
        let mut slice = b(focus);
        let level = focus[1] as i32 - 4;
        slice.set_slice(Some(level));
        run.note(format!("slicer at level {level} (SKY-CUT not merged here: the fan is per pixel):"));
        let (px, march, hw) = pair(&mut run, &sink, &mut core, "b-slice", &slice.view(size), base)?;
        worst = worst.max(px);
        run.note(format!("b-slice frame: hardware {hw:.2} ms against the march's {march:.2} ms ({:+.2} ms)", hw - march));
    }
    run.note("-- life on (water and sky off)".into());
    let life = CoreLook { life: true, ..base };
    for (name, camera) in [("l-b-three-quarter", b(focus)), ("l-c-close-up", c(focus)), ("l-g-glyph-close", g)] {
        worst = worst.max(pair(&mut run, &sink, &mut core, name, &camera.view(size), life)?.0);
    }
    run.note("-- the whole app look (water, life, sky) at the lake".into());
    for (name, camera) in [("s-b-three-quarter", b(lake)), ("s-c-close-up", c(lake)), ("s-d-overview", d(lake))] {
        core.set_sky(SkyLook::for_camera(&camera));
        worst = worst.max(pair(&mut run, &sink, &mut core, name, &camera.view(size), app)?.0);
    }
    run.note(format!("worst view: {worst} px differ between the hardware sun and the march"));
    core.set_sky(SkyLook { on: false, ..SkyLook::default() });

    // A running world: what each tick costs the acceleration structures.
    {
        let view = b(focus).view(size);
        let (mut remeshed, mut terrain, mut stops, mut stop_ms, mut gpu_ms, mut wall, mut mesh_ms) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let mut idle = 0u32;
        for _ in 0..ticks {
            sim.step();
            stage(&mut sink, &sim)?;
            let (gpu, renderer) = sink.renderer_parts();
            core.rebuild_bricks(gpu)?;
            let t = Instant::now();
            let r = core.sync_meshes(gpu, renderer, sink.cells())?.context("meshes built")?;
            mesh_ms.push(t.elapsed().as_secs_f64() * 1e3);
            let s = core.hardware_sun_sync(gpu)?.context("the hardware sun's structures")?;
            remeshed.push(r.chunks as f64);
            if s.built {
                terrain.push(s.blas as f64);
                stops.push(s.stop_blas as f64);
                stop_ms.push(s.stop_ms);
                gpu_ms.push(s.gpu_ms);
                wall.push(s.wall_ms);
            } else {
                idle += 1;
            }
            core.render(gpu, renderer, &view, base, size)?;
        }
        run.note(format!(
            "running world, {ticks} ticks (whole-world sync a tick, no dirty list): chunks remeshed median {:.0} (max {:.0}), meshes {:.2} ms CPU median; \
             ticks that rebuilt structures {} ({idle} rebuilt nothing): terrain BLASes median {:.0} (max {:.0}), stop BLASes median {:.0} (max {:.0}), \
             stop faces {:.2} ms CPU median (max {:.2}), BLAS+TLAS GPU {:.3} ms median (max {:.3}), structures' wall {:.2} ms median (max {:.2})",
            median(remeshed.clone()), max_of(&remeshed), median(mesh_ms),
            terrain.len(), median(terrain.clone()), max_of(&terrain), median(stops.clone()), max_of(&stops),
            median(stop_ms.clone()), max_of(&stop_ms), median(gpu_ms.clone()), max_of(&gpu_ms), median(wall.clone()), max_of(&wall)
        ));
    }

    // Digs: the structures synced after each, against ones built afresh.
    {
        let (gpu, renderer) = sink.renderer_parts();
        let mut cells = sink.cells().to_vec();
        let (w, h) = (p.width as usize, p.height as usize);
        let idx = |x: u32, y: u32, z: u32| (z as usize * h + y as usize) * w + x as usize;
        let (fx, fz) = (focus[0] as u32 % p.width, focus[2] as u32);
        let top = (0..p.height).rev().find(|&y| cells[idx(fx, y, fz)].0[0] & 3 != 0).context("no terrain under the focus")?;
        let log = sink.cells().iter().find(|t| t.0[0] & 3 == 0 && (t.0[0] >> 2) & 7 == 6).copied();
        let view = c(focus).view(size);
        let mut digs = Vec::new();
        for (k, (x, y, z)) in [(fx, top, fz), (fx + 1, top, fz), (fx, top, fz + 1), (fx + 1, top, fz + 1), (fx, top - 1, fz)].into_iter().enumerate() {
            let x = x % p.width;
            cells[idx(x, y, z)] = cubarium_gpu::voxel::VoxelTexel::default();
            if let (Some(t), 1) = (log, k) {
                // A log cell laid on the dug ground beside: a stop cell appears.
                cells[idx(fx, top + 1, fz)] = t;
            }
            let tile = TileBox { x: x.saturating_sub(1)..x + 2, z: z.saturating_sub(1)..z + 2 };
            core.update_tiles(gpu, std::slice::from_ref(&tile))?;
            let r = core.sync_meshes(gpu, renderer, &cells)?.context("meshes built")?;
            let s = core.hardware_sun_sync(gpu)?.context("structures")?;
            digs.push(format!(
                "{} chunks remeshed, {} terrain + {} stop BLASes rebuilt, GPU {:.3} ms, wall {:.2} ms",
                r.chunks, s.blas, s.stop_blas, s.gpu_ms, s.wall_ms
            ));
        }
        for d in &digs {
            run.note(format!("dig: {d}"));
        }
        let look = CoreLook { sun: SunPath::Hardware, ..base };
        core.reset_history();
        let (synced, _) = core.render(gpu, renderer, &view, look, size)?;
        core.reset_hardware_sun();
        core.reset_history();
        let (fresh, _) = core.render(gpu, renderer, &view, look, size)?;
        let (px, _, max) = compare(&synced, &fresh);
        run.note(format!("after the digs: structures synced dig by dig against built afresh: {px} px differ (max {max})"));
        core.rebuild_bricks(gpu)?;
        core.sync_meshes(gpu, renderer, sink.cells())?;
    }

    run.note(format!("done in {:.1} s", t0.elapsed().as_secs_f64()));
    run.flush()?;
    std::fs::write(out.join("DONE"), "rtx app captures written\n")?;
    Ok(())
}
