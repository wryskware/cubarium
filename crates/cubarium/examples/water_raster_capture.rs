//! WATER-RASTER captures (2026-10-20): the render core's water from its rastered surfaces,
//! headless (never a window), against the 3x3 supersample with the water: the ray primary at
//! three times the size, one ray a pixel (each big pixel one of a small pixel's 3x3 samples,
//! its water walked from the camera as RC-WATER did), drawn in 3x3 tiles and box-filtered in
//! linear light. That is `Antialias::Everywhere { samples: 3 }` with the water, which the
//! core's own reference does not draw.
//!
//! `water_raster_capture OUT CONFIG SAVE [W H]` (`WRC_PROBE=1`: every view at 160x90 once,
//! no reference, to check nothing hangs; `WRC_TIME=1`: the water's GPU time alone at the
//! close-up and the stream; `WRC_HW=1`, with `--features rtx`: the device opened with ray
//! queries as the app opens it and the mesh arms drawn with the hardware sun, whose water
//! traces its mirror rays in hardware too, WATER-SPEED; the reference stays the march)
//!
//! Views (RC-WATER's): c close-up, d overview, f lakeside low, g stream, h lake back, and the
//! falls low (RC-STREAM's). Per view: Mesh{4} and Ray (adaptive) against the reference, with
//! the water on and off (the terrain's own share of the difference), stamped, life and sky
//! off; GPU times with the water on and off (median of 5). Then the falling-water looks at
//! the stream and the falls (the sheet, Wrysk's pick, the flat rule on the toggle, the smooth
//! ribbon), and the whole look (sky, life) at the lake. Writes `OUT/panels/*.png`,
//! `OUT/labels.tsv`, `OUT/water.txt`, `OUT/DONE`.

use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result, bail};
use cubarium::sink::GpuTargetKind;
use cubarium::sink::gpu::voxel::{VoxelGpuSink, VoxelGpuSinkOptions};
use cubarium::voxel::VoxelConfig;
use cubarium::voxel::project::Projection;
use cubarium_gpu::wgpu_backend::render_core::{Antialias, CoreCamera, CoreLook, CoreTimes, CoreView, MESH_4X, Mat4, Primary, RenderCore, SkyLook, StreamLook, SunPath, sky};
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

fn linear(c: u8) -> f32 {
    let c = f32::from(c) / 255.0;
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn srgb8(c: f32) -> u8 {
    let c = c.clamp(0.0, 1.0);
    let s = if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
    (s * 255.0).round() as u8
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
        std::fs::write(self.out.join("water.txt"), &self.log)?;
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
        water_raster: med(&|t| t.water_raster),
        water_extra: med(&|t| t.water_extra),
        water_listed: all.first().map_or(0, |t| t.water_listed),
        flag: med(&|t| t.flag),
        refine: med(&|t| t.refine),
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

/// `vp` for tile (tx, ty) of a picture three tiles a side: the big picture's NDC remapped.
fn tile_vp(vp: Mat4, tx: u32, ty: u32) -> Mat4 {
    let mut m = vp;
    for col in &mut m {
        let w = col[3];
        col[0] = 3.0 * col[0] + (2.0 - 2.0 * tx as f32) * w;
        col[1] = 3.0 * col[1] + (2.0 * ty as f32 - 2.0) * w;
    }
    m
}

/// The 3x3 supersample of `camera` at `size` with the water (the ray primary at three times
/// the size, one ray a pixel, in tiles of `size`), box-filtered in linear light.
fn reference(core: &mut RenderCore, sink: &VoxelGpuSink, camera: &CoreCamera, look: CoreLook, size: (u32, u32)) -> Result<Vec<u8>> {
    let (gpu, renderer) = sink.renderer_parts();
    let big = camera.view((size.0 * 3, size.1 * 3));
    let mut acc = vec![0f32; (size.0 * size.1 * 3) as usize];
    let look = CoreLook { primary: Primary::Ray, aa: Antialias::None, ..look };
    for ty in 0..3 {
        for tx in 0..3 {
            let mut v = big;
            let (ox, oy) = ((tx * size.0) as f32, (ty * size.1) as f32);
            let r = &mut v.rays;
            for i in 0..3 {
                r.origin[i] += ox * r.origin_x[i] + oy * r.origin_y[i];
                r.dir[i] += ox * r.dir_x[i] + oy * r.dir_y[i];
            }
            v.view_proj = tile_vp(big.view_proj, tx, ty);
            core.reset_history();
            let (rgba, _) = core.render(gpu, renderer, &v, look, size)?;
            for y in 0..size.1 {
                for x in 0..size.0 {
                    let (bx, by) = (tx * size.0 + x, ty * size.1 + y);
                    let s = ((by / 3) * size.0 + bx / 3) as usize * 3;
                    let p = ((y * size.0 + x) * 4) as usize;
                    for c in 0..3 {
                        acc[s + c] += linear(rgba[p + c]) / 9.0;
                    }
                }
            }
        }
    }
    Ok(acc.chunks_exact(3).flat_map(|c| [srgb8(c[0]), srgb8(c[1]), srgb8(c[2]), 255]).collect())
}

fn times(t: &CoreTimes) -> String {
    format!(
        "frame {:.2} ms (primary {:.2}, flag {:.2}, refine {:.2}, water {:.2} [build+raster {:.2}], plants {:.2}, animals {:.2}, sky {:.2}, bloom {:.2})",
        t.frame(), t.primary, t.flag, t.refine, t.water, t.water_raster, t.plants, t.figures, t.atmos, t.bloom
    )
}

/// Each column's water surface and depth (cells), and its falling cells (wet, over a cell
/// neither solid nor full), from the world (RC-STREAM's capture's).
struct Wet {
    w: u32,
    d: u32,
    surface: Vec<f32>,
    depth: Vec<f32>,
    falls: Vec<(u32, u32, u32)>,
}

impl Wet {
    fn of(sim: &Sim, w: u32, h: u32, d: u32) -> Self {
        let wv = sim.world().view();
        let mut surface = vec![f32::NAN; (w * d) as usize];
        let mut depth = vec![0.0f32; (w * d) as usize];
        let mut falls = vec![(0, u32::MAX, 0); (w * d) as usize];
        for z in 0..d {
            for x in 0..w {
                let i = (z * w + x) as usize;
                for y in 0..h {
                    let f = wv.free_at(i64::from(x), y, z) as f32;
                    if f > 0.0 {
                        depth[i] += f;
                        surface[i] = y as f32 + f;
                        let below_open = y > 0
                            && !wv.material_at(i64::from(x), y - 1, z).is_solid()
                            && wv.free_at(i64::from(x), y - 1, z) < 0.999;
                        if below_open {
                            let e = &mut falls[i];
                            e.0 += 1;
                            e.1 = e.1.min(y);
                            e.2 = e.2.max(y);
                        }
                    }
                }
            }
        }
        Self { w, d, surface, depth, falls }
    }
    fn idx(&self, x: i64, z: i64) -> Option<usize> {
        (z >= 0 && z < i64::from(self.d)).then(|| (z as u32 * self.w + x.rem_euclid(i64::from(self.w)) as u32) as usize)
    }
    fn at(&self, x: i64, z: i64) -> Option<(f32, f32)> {
        let i = self.idx(x, z)?;
        (self.depth[i] > 0.0).then(|| (self.surface[i], self.depth[i]))
    }
    fn best(&self, r: i64, score: &dyn Fn(i64, i64) -> f32) -> Option<(i64, i64, f32)> {
        let mut best: Option<(i64, i64, f32)> = None;
        for z in (0..i64::from(self.d)).step_by(2) {
            for x in (0..i64::from(self.w)).step_by(2) {
                let mut s = 0.0;
                for dz in -r..=r {
                    for dx in -r..=r {
                        if dx * dx + dz * dz <= r * r {
                            s += score(x + dx, z + dz);
                        }
                    }
                }
                if s > 0.0 && best.is_none_or(|b| s > b.2) {
                    best = Some((x, z, s));
                }
            }
        }
        best
    }
}

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 3 {
        bail!("water_raster_capture OUT CONFIG SAVE [W H]");
    }
    let probe = std::env::var_os("WRC_PROBE").is_some();
    let hw = std::env::var_os("WRC_HW").is_some();
    #[cfg(feature = "rtx")]
    cubarium_gpu::wgpu_backend::allow_ray_queries(hw);
    #[cfg(not(feature = "rtx"))]
    if hw {
        bail!("WRC_HW needs --features rtx");
    }
    let out = PathBuf::from(&a[0]);
    let config = PathBuf::from(&a[1]);
    let size = match (a.get(3), a.get(4)) {
        (Some(w), Some(h)) => (w.parse()?, h.parse()?),
        _ if probe => (160u32, 90u32),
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
    let mut sink = VoxelGpuSink::new(&cfg, proj, VoxelGpuSinkOptions {
        target: GpuTargetKind::Headless,
        models: cubarium::voxel::load_models(&cfg),
        ..VoxelGpuSinkOptions::default()
    })?;
    stage(&mut sink, &sim)?;
    stage(&mut sink, &sim)?;
    let p = sink.params();
    run.note(format!("world {}x{}x{}, s {}, picture {}x{}, device {}", p.width, p.height, p.depth, p.s, size.0, size.1, sink.renderer_parts().0.name));
    let mut core = {
        let (gpu, renderer) = sink.renderer_parts();
        let t = Instant::now();
        let c = RenderCore::new(gpu, renderer)?;
        run.note(format!("render core built in {:.1} s", t.elapsed().as_secs_f64()));
        c
    };
    #[cfg(feature = "rtx")]
    if hw {
        let (gpu, renderer) = sink.renderer_parts();
        anyhow::ensure!(gpu.ray_queries(), "WRC_HW: this adapter gave no ray queries");
        core.sync_meshes(gpu, renderer, sink.cells())?;
        let t = Instant::now();
        let pipes = cubarium_gpu::wgpu_backend::mesh_core::rtx::RtxPipelines::build(gpu, core.mesh_pipelines())?;
        core.set_hardware_sun(gpu, pipes)?;
        run.note(format!("hardware sun and water pipelines compiled in {:.1} s", t.elapsed().as_secs_f64()));
    }
    let sun = if hw { SunPath::Hardware } else { SunPath::March };

    // RC-WATER's lake and stream foci and RC-STREAM's falls.
    let wet = Wet::of(&sim, p.width, p.height, p.depth);
    let (lx, lz, _) = wet.best(8, &|x, z| wet.at(x, z).map_or(0.0, |(_, d)| d)).context("no water in the world")?;
    let lake_y = wet.at(lx, lz).map_or(0.0, |(s, _)| s);
    let w = i64::from(p.width);
    let moving = |x: i64, z: i64| -> f32 {
        let Some((s, _)) = wet.at(x, z) else { return 0.0 };
        let off = [(1, 0), (-1, 0), (0, 1), (0, -1)]
            .iter()
            .filter_map(|(dx, dz)| wet.at(x + dx, z + dz))
            .any(|(sn, _)| (sn - s).abs() >= 0.5);
        if off { 1.0 } else { 0.0 }
    };
    let far_from_lake = |x: i64, z: i64| {
        let dx = (x - lx).rem_euclid(w);
        let dx = dx.min(w - dx);
        dx * dx + (z - lz) * (z - lz) >= 24 * 24
    };
    let (sx, sz, _) = wet
        .best(4, &|x, z| if far_from_lake(x, z) { moving(x, z) } else { 0.0 })
        .context("no moving water away from the lake")?;
    let stream_y = wet.at(sx, sz).map_or_else(
        || (0..p.height).rev().find(|&y| sim.world().view().material_at(sx, y, sz as u32).is_solid()).map_or(0.0, |y| y as f32 + 1.0),
        |(s, _)| s,
    );
    let mut fall = (sx, sz, 0u32, 0u32, 0u32);
    for dz in -10i64..=10 {
        for dx in -10i64..=10 {
            if let Some(i) = wet.idx(sx + dx, sz + dz) {
                let (n, lo, hi) = wet.falls[i];
                if n > 0 && hi - lo > fall.4 - fall.3 {
                    fall = (sx + dx, sz + dz, n, lo, hi);
                }
            }
        }
    }
    run.note(format!("lake ({lx}, {lake_y:.1}, {lz}); stream ({sx}, {stream_y:.1}, {sz}); falls ({}, {}) y {}..{}", fall.0, fall.1, fall.3, fall.4));
    let lake = [lx as f32 + 0.5, lake_y, lz as f32 + 0.5];
    let stream = [sx as f32 + 0.5, stream_y, sz as f32 + 0.5];
    let falls = [fall.0 as f32 + 0.5, 0.5 * (fall.3 + fall.4) as f32 + 0.5, fall.1 as f32 + 0.5];
    let cam = |f: [f32; 3], yaw: f32, pitch: f32, across: f32| CoreCamera::framing(f, yaw, pitch, FOV, across, size);
    let views = [
        ("c-close-up", cam(lake, 25.0, 20.0, 40.0)),
        ("d-overview", cam([lake[0], lake[1], p.depth as f32 * 0.5], 20.0, 55.0, 240.0)),
        ("f-lakeside-low", cam([lake[0], lake[1] + 1.5, lake[2]], 15.0, 8.0, 30.0)),
        ("g-stream", cam(stream, 30.0, 30.0, 30.0)),
        ("h-lake-back", cam(lake, 200.0, 30.0, 60.0)),
        ("s-falls-low", cam(falls, 30.0, 8.0, 24.0)),
    ];
    let base = CoreLook { stamped: false, life: false, sun, ..CoreLook::default() };
    let sky_off = |c: &CoreCamera| SkyLook { on: false, focus_depth: sky::focus_depth(c), ..SkyLook::default() };

    if probe {
        let (gpu, renderer) = sink.renderer_parts();
        for (name, camera) in &views {
            core.set_sky(sky_off(camera));
            let view = camera.view(size);
            for (arm, look) in [
                ("mesh", CoreLook { primary: MESH_4X, ..base }),
                ("ray", base),
                ("ray-none", CoreLook { aa: Antialias::None, ..base }),
                ("mesh-flat", CoreLook { primary: MESH_4X, stream: StreamLook::Flat, ..base }),
                ("mesh-smooth", CoreLook { primary: MESH_4X, stream: StreamLook::Smooth, ..base }),
                ("mesh-all", CoreLook { primary: MESH_4X, life: true, stamped: true, sun, ..CoreLook::default() }),
            ] {
                let t = Instant::now();
                core.render(gpu, renderer, &view, look, size)?;
                let wall = t.elapsed().as_secs_f64() * 1e3;
                let (_, times) = core.render(gpu, renderer, &view, look, size)?;
                let (q, room) = core.water_quads(gpu)?;
                let t = times.unwrap_or_default();
                run.note(format!("probe {name} {arm}: first {wall:.1} ms wall; then water {:.3} ms GPU (build+raster {:.3}), primary {:.3}; {q} quads of {room}", t.water, t.water_raster, t.primary));
            }
        }
        run.flush()?;
        std::fs::write(out.join("DONE"), "water raster probe written\n")?;
        return Ok(());
    }

    if std::env::var_os("WRC_TIME").is_some() {
        for (name, camera) in views.iter().filter(|(n, _)| matches!(*n, "c-close-up" | "g-stream")) {
            core.set_sky(sky_off(camera));
            let view = camera.view(size);
            for (arm, primary, stream) in [("mesh", MESH_4X, StreamLook::Sheet), ("ray", Primary::Ray, StreamLook::Sheet), ("ray-flat", Primary::Ray, StreamLook::Flat)] {
                steady(&mut core, &sink, &view, CoreLook { primary, stream, ..base }, size)?;
                let (_, t) = steady(&mut core, &sink, &view, CoreLook { primary, stream, ..base }, size)?;
                run.note(format!("time {name} {arm}: water {:.2} ms (build+raster {:.2}, extra {:.2} for {} px), frame {:.2}", t.water, t.water_raster, t.water_extra, t.water_listed, t.frame()));
            }
        }
        run.flush()?;
        return Ok(());
    }
    run.note("-- parity against the 3x3 supersample with the water (stamped, life, sky off)".into());
    for (name, camera) in &views {
        core.set_sky(sky_off(camera));
        let view = camera.view(size);
        let t = Instant::now();
        let reference_wet = reference(&mut core, &sink, camera, base, size)?;
        let reference_dry = reference(&mut core, &sink, camera, CoreLook { water: false, ..base }, size)?;
        let ref_ms = t.elapsed().as_secs_f64() * 1e3;
        let (mesh, mt) = steady(&mut core, &sink, &view, CoreLook { primary: MESH_4X, ..base }, size)?;
        let (q, room) = core.water_quads(sink.renderer_parts().0)?;
        let (mesh_dry, mdt) = steady(&mut core, &sink, &view, CoreLook { primary: MESH_4X, water: false, ..base }, size)?;
        let (ray, rt) = steady(&mut core, &sink, &view, base, size)?;
        let (_, rdt) = steady(&mut core, &sink, &view, CoreLook { water: false, ..base }, size)?;
        let (m, m99, ms) = compare(&mesh, &reference_wet);
        let (md, md99, _) = compare(&mesh_dry, &reference_dry);
        let (r, r99, _) = compare(&ray, &reference_wet);
        run.note(format!(
            "{name}: Mesh{{4}} vs 3x3 with water mean {m:.3}/255, p99 {m99}, {:.2}% px > 2 (water off: mean {md:.3}, p99 {md99}); Ray adaptive mean {r:.3}, p99 {r99}; {q} quads of {room}; reference {ref_ms:.0} ms wall",
            100.0 * ms
        ));
        run.note(format!("  mesh  water on  {}", times(&mt)));
        run.note(format!("  mesh  water off {}", times(&mdt)));
        run.note(format!("  ray   water on  {}", times(&rt)));
        run.note(format!("  ray   water off {}", times(&rdt)));
        run.note(format!("  water adds {:.2} ms (mesh), {:.2} ms (ray)", mt.frame() - mdt.frame(), rt.frame() - rdt.frame()));
        run.png(&format!("{name}-ref"), &format!("{name}  3x3 SUPERSAMPLE with water (reference)"), &reference_wet)?;
        run.png(&format!("{name}-mesh"), &format!("{name}  MESH 4x, water raster: {:.1} ms (water {:.2})", mt.frame(), mt.water), &mesh)?;
        run.png(&format!("{name}-diff"), &format!("{name}  |mesh - ref| x4: mean {m:.2}, p99 {m99}"), &diff_x4(&mesh, &reference_wet))?;
        run.flush()?;
    }

    run.note("-- falling-water looks (Mesh{4}; stamped, life, sky off)".into());
    for (name, camera) in views.iter().filter(|(n, _)| matches!(*n, "g-stream" | "s-falls-low")) {
        core.set_sky(sky_off(camera));
        let view = camera.view(size);
        for (stream, look_name) in [(StreamLook::Sheet, "sheet"), (StreamLook::Flat, "flat"), (StreamLook::Smooth, "smooth")] {
            let (rgba, t) = steady(&mut core, &sink, &view, CoreLook { primary: MESH_4X, stream, ..base }, size)?;
            run.note(format!("{name} {look_name}: {}", times(&t)));
            let what = match stream {
                StreamLook::Sheet => "C soft sheet (default)",
                StreamLook::Flat => "RC-WATER flat rule (toggle)",
                _ => "B smooth ribbon (reachable)",
            };
            run.png(&format!("{name}-look-{look_name}"), &format!("{name}  {what}: water {:.2} ms", t.water), &rgba)?;
        }
        run.flush()?;
    }

    run.note("-- the whole look: sky passes, life, stamped (Mesh{4} and Ray adaptive)".into());
    for (name, camera) in views.iter().filter(|(n, _)| matches!(*n, "c-close-up" | "f-lakeside-low" | "h-lake-back")) {
        core.set_sky(SkyLook::for_camera(camera));
        let view = camera.view(size);
        for (arm, primary) in [("mesh", MESH_4X), ("ray", Primary::Ray)] {
            let (rgba, t) = steady(&mut core, &sink, &view, CoreLook { primary, sun, ..CoreLook::default() }, size)?;
            let (_, dry) = steady(&mut core, &sink, &view, CoreLook { primary, water: false, sun, ..CoreLook::default() }, size)?;
            run.note(format!("{name} all {arm}: {} (water off: frame {:.2})", times(&t), dry.frame()));
            run.png(&format!("{name}-all-{arm}"), &format!("{name}  {} everything on: {:.1} ms (water {:.2})", arm.to_uppercase(), t.frame(), t.water), &rgba)?;
        }
        run.flush()?;
    }
    run.note(format!("done in {:.1} s", t0.elapsed().as_secs_f64()));
    run.flush()?;
    std::fs::write(out.join("DONE"), "water raster captures written\n")?;
    Ok(())
}
