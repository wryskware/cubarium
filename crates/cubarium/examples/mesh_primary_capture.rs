//! MESH-PRIMARY captures (2026-10-20): the render core drawn with its two primaries from one
//! world, headless (never a window): `Primary::Ray` (adaptive 3x3) and `Primary::Mesh` (4x
//! MSAA), every other pass the core's own. Per view: each arm's GPU times (median of 5), and
//! the picture difference (mean and p99 of |mesh - ray| per channel, of 255).
//!
//! `mesh_primary_capture OUT CONFIG SAVE [W H]`
//!
//! Views: the terrain alone at a-e and b-slice (stamped cells, life, water and sky off);
//! then at the world's biggest lake with the water on (b, c, d, f); then with the life passes
//! (b, c at the terrain focus); then everything on with the sky passes (b, c, d at the lake).
//! Writes `OUT/panels/<view>-{ray,mesh,diff}.png`, `OUT/labels.tsv`, `OUT/mesh.txt`,
//! `OUT/DONE`.

use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result, bail};
use cubarium::sink::GpuTargetKind;
use cubarium::sink::gpu::voxel::{VoxelGpuSink, VoxelGpuSinkOptions};
use cubarium::voxel::VoxelConfig;
use cubarium::voxel::project::Projection;
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreLook, CoreTimes, CoreView, MESH_4X, Primary, RenderCore, SkyLook};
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

/// Mean and 99th-percentile |a - b| per channel (of 255), and the share of pixels whose
/// largest channel differs by more than 2.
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
        px_diff += u64::from(m > 2);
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
        std::fs::write(self.out.join("mesh.txt"), &self.log)?;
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

fn times(t: &CoreTimes, px: f64) -> String {
    format!(
        "frame {:.2} ms (primary {:.2} [raster {:.2}, shade {:.2}], water {:.2}, flag {:.2}, refine {:.2} for {:.1}% px, water raster {:.2}, plants {:.2}, animals {:.2}, sky {:.2}, bloom {:.2})",
        t.frame(), t.primary, t.raster, t.shade, t.water, t.flag, t.refine, 100.0 * f64::from(t.refined) / px, t.water_raster, t.plants, t.figures, t.atmos, t.bloom
    )
}

/// One view drawn with both primaries.
fn pair(run: &mut Run, sink: &VoxelGpuSink, core: &mut RenderCore, name: &str, view: &CoreView, look: CoreLook) -> Result<()> {
    let size = run.size;
    let px = f64::from(size.0 * size.1);
    let (ray, rt) = steady(core, sink, view, CoreLook { primary: Primary::Ray, ..look }, size)?;
    let (mesh, mt) = steady(core, sink, view, CoreLook { primary: MESH_4X, ..look }, size)?;
    let (mean, p99, share) = compare(&mesh, &ray);
    run.note(format!("{name}: mesh 4x vs ray mean {mean:.3}/255, p99 {p99}, {:.2}% px > 2", 100.0 * share));
    run.note(format!("  ray  {}", times(&rt, px)));
    run.note(format!("  mesh {}", times(&mt, px)));
    run.png(&format!("{name}-ray"), &format!("{name}  RAY primary, adaptive 3x3: {:.1} ms", rt.frame()), &ray)?;
    run.png(&format!("{name}-mesh"), &format!("{name}  MESH primary, 4x MSAA: {:.1} ms", mt.frame()), &mesh)?;
    run.png(&format!("{name}-diff"), &format!("{name}  |mesh - ray| x4: mean {mean:.2}, p99 {p99}"), &diff_x4(&mesh, &ray))?;
    run.flush()
}

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 3 {
        bail!("mesh_primary_capture OUT CONFIG SAVE [W H]");
    }
    let out = PathBuf::from(&a[0]);
    let config = PathBuf::from(&a[1]);
    let size = match (a.get(3), a.get(4)) {
        (Some(w), Some(h)) => (w.parse()?, h.parse()?),
        _ => (1920u32, 1080u32),
    };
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
    let sim = Sim::new(s.world, s.flora, s.fauna, SimConfig::with_threads(8), None);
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
    stage(&mut sink, &sim)?;
    stage(&mut sink, &sim)?;
    let p = sink.params();
    run.note(format!("world {}x{}x{}, picture {}x{}, device {}", p.width, p.height, p.depth, size.0, size.1, sink.renderer_parts().0.name));
    let mut core = {
        let (gpu, renderer) = sink.renderer_parts();
        RenderCore::new(gpu, renderer)?
    };
    // The first mesh frame builds the meshes.
    {
        let (gpu, renderer) = sink.renderer_parts();
        let view = CoreCamera::framing([p.width as f32 * 0.5, 40.0, p.depth as f32 * 0.5], 30.0, 35.0, FOV, 120.0, size).view(size);
        let t = Instant::now();
        core.render(gpu, renderer, &view, CoreLook { primary: MESH_4X, ..CoreLook::default() }, size)?;
        run.note(format!("first mesh frame (meshes built, read back once) {:.1} ms CPU", t.elapsed().as_secs_f64() * 1e3));
    }

    let (wv, fauna, flora) = (sim.world().view(), sim.fauna().view(), sim.flora().view());
    let vm = cfg.sim.world.voxel_m;
    let w = f64::from(p.width);
    let wet = |x: i64, z: u32| (0..p.height).any(|y| wv.free_at(x, y, z) > 0.05);
    // The terrain focus (the core captures'): the animal deep in the strip with little open
    // water round it and the most plants within 3 m.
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
    // The lake (RC-WATER's capture's): the most water within 8 columns, at its surface.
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
    run.note(format!("terrain focus ({:.0}, {:.0}, {:.0}); lake focus ({:.0}, {:.0}, {:.0})", focus[0], focus[1], focus[2], lake[0], lake[1], lake[2]));

    let cam = |f: [f32; 3], yaw: f32, pitch: f32, across: f32| CoreCamera::framing(f, yaw, pitch, FOV, across, size);
    let mid = |f: [f32; 3]| [f[0], f[1], p.depth as f32 * 0.5];
    let b = |f| cam(f, 35.0, 35.0, 120.0);
    let c = |f| cam(f, 25.0, 20.0, 40.0);
    let d = |f| cam(mid(f), 20.0, 55.0, 240.0);
    let e = cam([focus[0], 30.0, p.depth as f32 * 0.5], 20.0, 45.0, 640.0);
    let flake = cam([lake[0], lake[1] + 1.5, lake[2]], 15.0, 8.0, 30.0);

    let base = CoreLook { stamped: false, life: false, water: false, ..CoreLook::default() };
    // The terrain alone, no sky passes.
    core.set_sky(SkyLook { on: false, ..SkyLook::default() });
    run.note("-- terrain (stamped, life, water and sky off)".into());
    {
        let (cw, ch) = (size.0 / 2, size.1 / 2);
        let fx_px = (focus[0] * p.s as f32) as i32;
        let fy_px = p.base - (focus[1] * p.s as f32) as i32 - (focus[2] * p.rise as f32) as i32;
        let x0 = fx_px - cw as i32 / 2;
        let y0 = (fy_px - ch as i32 / 2).clamp(0, (p.raster_h as i32 - ch as i32).max(0));
        let today = CoreView::oblique(p.s, p.rise, p.base, x0 as f32, y0 as f32, 2.0, size);
        pair(&mut run, &sink, &mut core, "a-today-view", &today, base)?;
    }
    for (name, camera) in [("b-three-quarter", b(focus)), ("c-close-up", c(focus)), ("d-overview", d(focus)), ("e-far", e)] {
        pair(&mut run, &sink, &mut core, name, &camera.view(size), base)?;
    }
    {
        let mut slice = b(focus);
        let level = focus[1] as i32 - 4;
        slice.set_slice(Some(level));
        run.note(format!("slicer at level {level}:"));
        pair(&mut run, &sink, &mut core, "b-slice", &slice.view(size), base)?;
    }
    run.note("-- water on, at the lake (stamped, life and sky off)".into());
    let water = CoreLook { water: true, ..base };
    for (name, camera) in [("w-b-three-quarter", b(lake)), ("w-c-close-up", c(lake)), ("w-d-overview", d(lake)), ("w-f-lakeside-low", flake)] {
        pair(&mut run, &sink, &mut core, name, &camera.view(size), water)?;
    }
    run.note("-- life on (stamped, water and sky off)".into());
    let life = CoreLook { life: true, ..base };
    for (name, camera) in [("l-b-three-quarter", b(focus)), ("l-c-close-up", c(focus))] {
        pair(&mut run, &sink, &mut core, name, &camera.view(size), life)?;
    }
    run.note("-- sky passes on, with water and life (stamped off), at the lake".into());
    let all = CoreLook { water: true, life: true, ..base };
    for (name, camera) in [("s-b-three-quarter", b(lake)), ("s-c-close-up", c(lake)), ("s-d-overview", d(lake))] {
        core.set_sky(SkyLook::for_camera(&camera));
        pair(&mut run, &sink, &mut core, name, &camera.view(size), all)?;
    }
    // A full rebuild of the bricks (a world change with no dirty list): the meshes' refresh
    // at the next mesh frame (the volume read back, changed chunks remeshed).
    {
        let (gpu, renderer) = sink.renderer_parts();
        let view = b(focus).view(size);
        let mut ms = Vec::new();
        for _ in 0..5 {
            core.rebuild_bricks(gpu)?;
            let t = Instant::now();
            core.render(gpu, renderer, &view, CoreLook { primary: MESH_4X, ..base }, size)?;
            ms.push(t.elapsed().as_secs_f64() * 1e3);
        }
        run.note(format!("mesh frame after a full brick rebuild (volume read back, no chunk changed): {:.1} ms CPU wall (median of 5)", median(ms)));
    }
    run.note(format!("done in {:.1} s", t0.elapsed().as_secs_f64()));
    run.flush()?;
    std::fs::write(out.join("DONE"), "mesh primary captures written\n")?;
    Ok(())
}
