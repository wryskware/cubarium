//! MESH-BAKEOFF captures (2026-10-20): the free camera's picture drawn two ways, headless
//! (never a window), from one world: the render core's rays
//! (`cubarium_gpu::wgpu_backend::render_core`, adaptive 3x3) and the chunk meshes
//! rasterised with 1, 4 and 8 samples and shaded by the core's own functions
//! (`cubarium_gpu::wgpu_backend::mesh_core`). Each pass's GPU time, the meshes' build, a dig's
//! remesh, the triangle and memory counts, and the image difference.
//!
//! `mesh_bakeoff_capture OUT CONFIG WORLD MODE [ORBIT_FRAMES]`
//!
//! WORLD is a `cubarium_voxel_sim::saved` world, `found:SEED` to found one from CONFIG, or
//! `terrain:SEED` for CONFIG's terrain alone (no plants, animals or water pre-roll).
//! MODE: `study` (the render core's angles a-e at the study's focus), `scale` (near, mid and
//! far at the world's middle) or `orbit` (8 s at 60 fps round angle b: core | mesh 8x).
//! Writes `OUT/panels/*.png`, `OUT/labels.tsv` (panel, label), `OUT/mesh.txt`, `OUT/DONE`.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result, bail};
use cubarium::sink::GpuTargetKind;
use cubarium::sink::gpu::voxel::{VoxelGpuSink, VoxelGpuSinkOptions};
use cubarium::voxel::project::Projection;
use cubarium::voxel::{LayerConfig, Seeds, VoxelConfig, found as found_habitat, params_of};
use cubarium_gpu::wgpu_backend::mesh_core::{MeshCore, MeshTimes};
use cubarium_gpu::wgpu_backend::render_core::{Antialias, CoreCamera, CoreLook, CoreTimes, CoreView, EdgeRules, RenderCore, TileBox};
use cubarium_voxel_sim::{Sim, SimConfig};

const OUT_W: u32 = 1920;
const OUT_H: u32 = 1080;
const SIZE: (u32, u32) = (OUT_W, OUT_H);
const FOV: f32 = 35.0;

/// Both arms draw terrain alone: the mesh path does not mesh the core's interim stamped
/// plant and animal cells (their own passes replace them).
const LOOK: CoreLook = CoreLook {
    plan: cubarium_gpu::wgpu_backend::render_core::plan::PlanLook::NORMAL,
    primary: cubarium_gpu::wgpu_backend::render_core::Primary::Ray,
    edges: EdgeRules::Fixed,
    stamped: false,
    haze: true,
    aa: Antialias::Adaptive {
        threshold: cubarium_gpu::wgpu_backend::render_core::DEFAULT_THRESHOLD,
    },
    skip: true,
    // Terrain alone on both arms (RC-LIFE's passes would draw on the core's arm only).
    life: false,
    // And dry (RC-WATER's water is the core's alone).
    water: false,
    water_smooth: false,
    // RC-WATER's falling-water rule (RC-STREAM's default).
    stream: cubarium_gpu::wgpu_backend::render_core::StreamLook::Flat,
    water_screen: None,
    water_weather: None,
    // RTX-APP: these arms set the mesh path's sun themselves; the core marches.
    sun: cubarium_gpu::wgpu_backend::render_core::SunPath::March,
    // The cached sun map's knobs at their defaults (these looks march the sun: unused here).
    shadow_growth_steps: 4,
    shadow_index_pages_per_frame: 512,
    shadow_tile_texels: 128,
    shadow_tiles_per_frame: 8,
    shadow_drift_texels: 4.,
    capture_day: None,
    shadow_ground_mask: 20,
    shadow_hold_tiles: true,
    shadow_swap_painted: false,
    figure_sun: cubarium_gpu::wgpu_backend::render_core::FigureSun::March,
    ..CoreLook::defaults()
};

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

#[derive(Clone, Copy)]
struct Angle {
    name: &'static str,
    yaw: f32,
    pitch: f32,
    across: f32,
    focus: [f32; 3],
}

impl Angle {
    fn camera(&self) -> CoreCamera {
        CoreCamera::framing(self.focus, self.yaw, self.pitch, FOV, self.across, SIZE)
    }
}

struct Run {
    out: PathBuf,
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
        cubarium_gpu::target::write_png(&self.out.join("panels").join(format!("{name}.png")), OUT_W, OUT_H, rgba)
    }
    fn flush(&self) -> Result<()> {
        std::fs::write(self.out.join("mesh.txt"), &self.log)?;
        std::fs::write(self.out.join("labels.tsv"), &self.labels)?;
        Ok(())
    }
}

/// Median GPU times of `runs` core frames.
fn core_steady(core: &mut RenderCore, sink: &VoxelGpuSink, view: &CoreView, look: CoreLook, runs: usize) -> Result<CoreTimes> {
    let (gpu, renderer) = sink.renderer_parts();
    let mut all = Vec::new();
    for i in 0..runs + 2 {
        core.reset_history();
        if let (_, Some(t)) = core.render(gpu, renderer, view, look, SIZE)? {
            if i >= 2 {
                all.push(t);
            }
        }
    }
    Ok(CoreTimes {
        primary: median(all.iter().map(|t| t.primary).collect()),
        flag: median(all.iter().map(|t| t.flag).collect()),
        refine: median(all.iter().map(|t| t.refine).collect()),
        resolve: median(all.iter().map(|t| t.resolve).collect()),
        refined: all.first().map_or(0, |t| t.refined),
        ..CoreTimes::default()
    })
}

/// Median GPU times of `runs` mesh frames.
fn mesh_steady(mesh: &mut MeshCore, sink: &VoxelGpuSink, view: &CoreView, samples: u32, shadows: bool, runs: usize) -> Result<MeshTimes> {
    let (gpu, renderer) = sink.renderer_parts();
    let mut all = Vec::new();
    for i in 0..runs + 2 {
        mesh.reset_history();
        if let (_, Some(t)) = mesh.render(gpu, renderer, view, LOOK, samples, shadows, SIZE)? {
            if i >= 2 {
                all.push(t);
            }
        }
    }
    let first = all.first().copied().unwrap_or_default();
    Ok(MeshTimes {
        raster: median(all.iter().map(|t| t.raster).collect()),
        shade: median(all.iter().map(|t| t.shade).collect()),
        extra: median(all.iter().map(|t| t.extra).collect()),
        resolve: median(all.iter().map(|t| t.resolve).collect()),
        cull_ms: median(all.iter().map(|t| t.cull_ms).collect()),
        ..first
    })
}

/// One view drawn both ways: pictures, times, differences, surface agreement.
fn bake(run: &mut Run, vol: &VoxelGpuSink, core: &mut RenderCore, mesh: &mut MeshCore, name: &str, title: &str, view: &CoreView, reference: bool) -> Result<()> {
    let (gpu, renderer) = vol.renderer_parts();
    let ct = core_steady(core, vol, view, LOOK, 5)?;
    let c1 = core_steady(core, vol, view, CoreLook { aa: Antialias::None, ..LOOK }, 5)?;
    let (core_rgba, _) = core.render(gpu, renderer, view, LOOK, SIZE)?;
    let core_surface = core.read_surface(gpu)?;
    run.note(format!(
        "{name} core adaptive: {:.2} ms (primary {:.2}, flag {:.2}, refine {:.2} for {:.1}% of px); 1 ray {:.2} ms",
        ct.core(), ct.primary, ct.flag, ct.refine, 100.0 * f64::from(ct.refined) / f64::from(OUT_W * OUT_H), c1.core()
    ));
    run.png(&format!("{name}-core"), &format!("CORE rays, adaptive 3x3: {:.1} ms", ct.core()), &core_rgba)?;
    let full = if reference {
        let (full, _) = core.render(gpu, renderer, view, CoreLook { aa: Antialias::Everywhere { samples: 3 }, ..LOOK }, SIZE)?;
        run.png(&format!("{name}-core-3x3"), "CORE 3x3 rays everywhere (reference)", &full)?;
        Some(full)
    } else {
        None
    };
    for samples in [1u32, 4, 8] {
        let mt = mesh_steady(mesh, vol, view, samples, true, 5)?;
        let (rgba, _) = mesh.render(gpu, renderer, view, LOOK, samples, true, SIZE)?;
        let (mean, p99, share) = compare(&rgba, &core_rgba);
        let vs_ref = full.as_ref().map(|f| {
            let (m, p, _) = compare(&rgba, f);
            format!("; vs 3x3 reference mean {m:.3}, p99 {p}")
        });
        let mut line = format!(
            "{name} mesh {samples}x: {:.2} ms (raster {:.2}, shade {:.2}, extra {:.2} for {:.1}% of px; {} draws, {} quads = {} tris; cull {:.2} ms CPU); vs core adaptive mean {mean:.3}/255, p99 {p99}, {:.2}% px > 2{}",
            mt.total(), mt.raster, mt.shade, mt.extra, 100.0 * f64::from(mt.listed) / f64::from(OUT_W * OUT_H), mt.draws, mt.quads, 2 * mt.quads, mt.cull_ms, 100.0 * share, vs_ref.unwrap_or_default()
        );
        if samples == 8 {
            let ns = mesh_steady(mesh, vol, view, samples, false, 5)?;
            line.push_str(&format!(
                "; shadows off: shade + extra {:.2} ms (sun march = {:.2} ms)",
                ns.shade + ns.extra,
                mt.shade + mt.extra - ns.shade - ns.extra
            ));
            let surface = mesh.read_surface(gpu)?;
            let (mut same, mut both, mut dz) = (0usize, 0usize, Vec::new());
            for (a, b) in core_surface.iter().zip(&surface) {
                let (ka, kb) = (a[1] & 7, b[1] & 7);
                if ka == 7 && kb == 7 {
                    continue;
                }
                both += 1;
                if a[0] == b[0] && ka == kb {
                    same += 1;
                    dz.push((f32::from_bits(a[2]) - f32::from_bits(b[2])).abs() as f64);
                }
            }
            dz.sort_by(f64::total_cmp);
            line.push_str(&format!(
                "; centre surface (cell, face) agrees on {:.2}% of non-sky px, view depth |diff| p99 {:.4} voxels",
                100.0 * same as f64 / both.max(1) as f64,
                dz.get(dz.len() * 99 / 100).copied().unwrap_or(f64::NAN)
            ));
            run.png(&format!("{name}-diff"), &format!("|MESH 8x - CORE adaptive| x 4: mean {mean:.2}, p99 {p99}"), &diff_x4(&rgba, &core_rgba))?;
        }
        run.note(line);
        run.png(&format!("{name}-mesh{samples}"), &format!("MESH {samples}x MSAA: {:.1} ms (raster {:.1} + shade {:.1})", mt.total(), mt.raster, mt.shade + mt.extra), &rgba)?;
    }
    let _ = title;
    run.flush()
}

/// Dig the top cell of `n` columns around (x, z): each dig's remesh and upload, undone after.
fn digs(run: &mut Run, vol: &VoxelGpuSink, mesh: &mut MeshCore, x: i32, z: i32, n: i32) -> Result<()> {
    let gpu = vol.renderer_parts().0;
    let h = vol.params().height as i32;
    let (mut mesh_ms, mut up_ms, mut chunks) = (Vec::new(), Vec::new(), Vec::new());
    for i in 0..n {
        let (cx, cz) = (x + 7 * i, z + 3 * (i % 3));
        let Some(y) = (0..h).rev().find(|&y| mesh.solid(cx, y, cz)) else { continue };
        let cell = [cx.rem_euclid(vol.params().width as i32) as u32, y as u32, cz as u32];
        let r = mesh.dig(gpu, cell, false)?;
        mesh_ms.push(r.mesh_ms);
        up_ms.push(r.upload_ms);
        chunks.push(r.chunks as f64);
        mesh.dig(gpu, cell, true)?;
    }
    run.note(format!(
        "dig one voxel (median of {}): remesh {:.3} ms CPU over {:.0} chunks, upload {:.3} ms (write + submit + wait)",
        mesh_ms.len(), median(mesh_ms), median(chunks), median(up_ms)
    ));
    Ok(())
}

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 4 {
        bail!("mesh_bakeoff_capture OUT CONFIG WORLD study|scale|orbit [ORBIT_FRAMES]");
    }
    let out = PathBuf::from(&a[0]);
    let config = PathBuf::from(&a[1]);
    let mode = a[3].as_str();
    let orbit_frames: u32 = a.get(4).map(|s| s.parse()).transpose()?.unwrap_or(480);
    let text = std::fs::read_to_string(&config).with_context(|| format!("{}", config.display()))?;
    let table: toml::Table = text.parse()?;
    let cfg: VoxelConfig = toml::Value::Table(table).try_into()?;
    std::fs::create_dir_all(out.join("panels"))?;
    let mut run = Run {
        out: out.clone(),
        log: String::new(),
        labels: String::new(),
    };
    let t0 = Instant::now();
    let terrain = a[2].strip_prefix("terrain:").map(str::parse::<u64>).transpose()?;
    let (world, flora, fauna) = match a[2].strip_prefix("found:").filter(|_| terrain.is_none()) {
        _ if terrain.is_some() => {
            // The terrain alone, no water pre-roll, plants or animals: what the bake-off draws.
            let seed = terrain.unwrap();
            let params = params_of(&cfg, &[])?;
            let world = cubarium_voxel::World::new(cubarium_voxel::Config { seed, ..cfg.sim.world.clone() });
            let (flora, fauna) = LayerConfig::new(&params, cfg.sim.world.voxel_m).layers();
            run.note(format!("terrain seed {seed} generated in {:.1} s (no plants, animals or water pre-roll)", t0.elapsed().as_secs_f64()));
            (world, flora, fauna)
        }
        Some(seed) => {
            let params = params_of(&cfg, &[])?;
            let f = found_habitat(
                &cfg.sim.world,
                &LayerConfig::new(&params, cfg.sim.world.voxel_m),
                cubarium_voxel_fauna::FaunaConfig::default().founder_counts(),
                Seeds::from(seed.parse::<u64>()?),
                false,
            );
            run.note(format!("founded seed {seed} in {:.1} s", t0.elapsed().as_secs_f64()));
            (f.world, f.flora, f.fauna)
        }
        None => {
            let s = cubarium_voxel_sim::saved::load(Path::new(&a[2]), &[]).map_err(anyhow::Error::msg)?;
            run.note(format!("loaded {} (sim minute {})", a[2], s.minute));
            (s.world, s.flora, s.fauna)
        }
    };
    let sim = Sim::new(world, flora, fauna, SimConfig::with_threads(8), None);
    let mut vol_cfg = cfg.clone();
    vol_cfg.figures.animals = cubarium::voxel::figure::AnimalDraw::Stamped;
    let mut vol = VoxelGpuSink::new(
        &vol_cfg,
        Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &cfg.sim.world)?,
        VoxelGpuSinkOptions {
            target: GpuTargetKind::Headless,
            models: cubarium::voxel::load_models(&cfg),
            ..VoxelGpuSinkOptions::default()
        },
    )?;
    stage(&mut vol, &sim)?;
    let p = vol.params();
    run.note(format!("world {}x{}x{}, s {} rise {}, device {}", p.width, p.height, p.depth, p.s, p.rise, vol.renderer_parts().0.name));
    let mut core = {
        let (gpu, renderer) = vol.renderer_parts();
        RenderCore::new(gpu, renderer)?
    };
    let mut mesh = {
        let (gpu, renderer) = vol.renderer_parts();
        MeshCore::new(gpu, renderer, core.bricks(), core.sky_cut())?
    };
    let st = mesh.stats();
    run.note(format!(
        "meshes: built in {:.1} ms (meshing {:.1} ms CPU, {} threads, dev profile), {} chunks ({} with faces), {} quads = {} triangles; vertices {:.1} MB in a {:.1} MB pool, shared index {:.2} MB, CPU terrain copy {:.1} MB",
        mesh.build_ms, mesh.mesh_ms, std::thread::available_parallelism().map_or(0, |n| n.get()), st.chunks, st.nonempty, st.quads, 2 * st.quads,
        st.vertex_bytes as f64 / 1e6, st.pool_bytes as f64 / 1e6, st.index_bytes as f64 / 1e6, st.cpu_bytes as f64 / 1e6
    ));
    {
        // The core's dirty list: the 8 boxes its capture times, both ways.
        let (gpu, renderer) = vol.renderer_parts();
        let boxes: Vec<_> = (0..8u32).map(|i| TileBox { x: i * 80..i * 80 + 16, z: 32..48.min(p.depth) }).collect();
        let (mut c, mut m, mut u) = (Vec::new(), Vec::new(), Vec::new());
        for _ in 0..3 {
            c.push(core.update_tiles(gpu, &boxes)?.unwrap_or(f64::NAN));
            let t = Instant::now();
            let r = mesh.update_tiles(gpu, renderer, &boxes)?;
            u.push(t.elapsed().as_secs_f64() * 1e3);
            m.push(r.mesh_ms);
        }
        run.note(format!(
            "8 dirty 16x16 tiles: core bricks {:.3} ms GPU; meshes {:.2} ms all told (volume read back, remesh {:.2} ms CPU, upload)",
            median(c), median(u), median(m)
        ));
    }

    let middle = |x: f32, z: f32| -> [f32; 3] {
        let y = (0..p.height as i32).rev().find(|&y| mesh.solid(x as i32, y, z as i32)).unwrap_or(0);
        [x, y as f32 + 2.0, z]
    };
    match mode {
        "study" | "orbit" => {
            // The render core capture's focus: the animal deep in the strip with little open
            // water round it and the most plants within 3 m.
            let vm = cfg.sim.world.voxel_m;
            let w = f64::from(p.width);
            let (fauna, flora, wv) = (sim.fauna().view(), sim.flora().view(), sim.world().view());
            let deep = (f64::from(p.depth) * 0.3, f64::from(p.depth) * 0.75);
            let r = (3.0 / vm) as i64;
            let mut best: Option<(usize, [f32; 3])> = None;
            for an in fauna.animals {
                let (ax, az) = (an.pose.x / vm, an.pose.z / vm);
                if az < deep.0 || az > deep.1 {
                    continue;
                }
                let (mut wet, mut cols) = (0usize, 0usize);
                for dz in -r..=r {
                    for dx in -r..=r {
                        let z = az as i64 + dz;
                        if dx * dx + dz * dz > r * r || z < 0 || z >= i64::from(p.depth) {
                            continue;
                        }
                        cols += 1;
                        if (0..p.height).any(|y| wv.free_at(ax as i64 + dx, y, z as u32) > 0.05) {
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
                        dx * dx + dz * dz < (3.0 / vm) * (3.0 / vm)
                    })
                    .count();
                if best.as_ref().is_none_or(|b| near > b.0) {
                    best = Some((near, [ax as f32, (an.pose.y_m / vm) as f32 + 2.0, az as f32]));
                }
            }
            let (_, focus) = best.context("no animals in the world")?;
            run.note(format!("focus voxel ({:.0}, {:.0}, {:.0})", focus[0], focus[1], focus[2]));
            let fx = focus[0];
            let angles = [
                Angle { name: "b-three-quarter", yaw: 35.0, pitch: 35.0, across: 120.0, focus },
                Angle { name: "c-close-up", yaw: 25.0, pitch: 20.0, across: 40.0, focus },
                Angle { name: "d-overview", yaw: 20.0, pitch: 55.0, across: 240.0, focus: [fx, focus[1], p.depth as f32 * 0.5] },
                Angle { name: "e-far", yaw: 20.0, pitch: 45.0, across: 640.0, focus: [fx, 30.0, p.depth as f32 * 0.5] },
            ];
            if mode == "orbit" {
                orbit(&mut run, &vol, &mut core, &mut mesh, angles[0], orbit_frames)?;
            } else {
                let (cw, ch) = (OUT_W / 2, OUT_H / 2);
                let fx_px = (focus[0] * p.s as f32) as i32;
                let fy_px = p.base - (focus[1] * p.s as f32) as i32 - (focus[2] * p.rise as f32) as i32;
                let x0 = fx_px - cw as i32 / 2;
                let y0 = (fy_px - ch as i32 / 2).clamp(0, (p.raster_h as i32 - ch as i32).max(0));
                let ob2 = CoreView::oblique(p.s, p.rise, p.base, x0 as f32, y0 as f32, 2.0, SIZE);
                bake(&mut run, &vol, &mut core, &mut mesh, "a-today-view", "", &ob2, true)?;
                for angle in &angles {
                    bake(&mut run, &vol, &mut core, &mut mesh, angle.name, "", &angle.camera().view(SIZE), angle.name != "e-far")?;
                }
                // The slicer at (b): everything above four levels under the focus hidden.
                let mut cam = angles[0].camera();
                let level = focus[1] as i32 - 4;
                cam.set_slice(Some(level));
                run.note(format!("slicer at level {level}:"));
                bake(&mut run, &vol, &mut core, &mut mesh, "b-slice", "", &cam.view(SIZE), false)?;
                digs(&mut run, &vol, &mut mesh, focus[0] as i32, focus[2] as i32, 9)?;
            }
        }
        "scale" => {
            let (cx, cz) = (p.width as f32 * 0.5, p.depth as f32 * 0.5);
            let focus = middle(cx, cz);
            run.note(format!("focus voxel ({:.0}, {:.0}, {:.0})", focus[0], focus[1], focus[2]));
            let far = p.width.max(p.depth) as f32 * 1.1;
            for (name, across) in [("near", 40.0), ("mid", 240.0), ("far", far)] {
                let angle = Angle { name, yaw: 30.0, pitch: 40.0, across, focus };
                bake(&mut run, &vol, &mut core, &mut mesh, &format!("scale-{name}"), "", &angle.camera().view(SIZE), name != "far")?;
            }
            digs(&mut run, &vol, &mut mesh, focus[0] as i32, focus[2] as i32, 9)?;
        }
        _ => bail!("mode {mode}: study, scale or orbit"),
    }
    run.note(format!("done in {:.1} s", t0.elapsed().as_secs_f64()));
    run.flush()?;
    std::fs::write(out.join("DONE"), "mesh bake-off captures written\n")?;
    Ok(())
}

/// A full turn round (b)'s focus in `frames` frames at 60 fps: core adaptive | mesh 8x.
fn orbit(run: &mut Run, vol: &VoxelGpuSink, core: &mut RenderCore, mesh: &mut MeshCore, b: Angle, frames: u32) -> Result<()> {
    let path = run.out.join("orbit.mp4");
    let mut ff = std::process::Command::new("ffmpeg")
        .args(["-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgba", "-s", "3840x1080", "-r", "60", "-i", "-"])
        .args(["-c:v", "libx264", "-preset", "medium", "-pix_fmt", "yuv444p", "-crf", "12"])
        .arg(&path)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .context("ffmpeg")?;
    let mut stdin = ff.stdin.take().unwrap();
    let mut frame = vec![0u8; 3840 * 1080 * 4];
    let started = Instant::now();
    let (gpu, renderer) = vol.renderer_parts();
    let (mut core_ms, mut mesh_ms) = (Vec::new(), Vec::new());
    for i in 0..frames {
        let a = Angle { yaw: b.yaw + 360.0 * i as f32 / frames as f32, ..b };
        let view = a.camera().view(SIZE);
        let (left, ct) = core.render(gpu, renderer, &view, LOOK, SIZE)?;
        let (right, mt) = mesh.render(gpu, renderer, &view, LOOK, 8, true, SIZE)?;
        core_ms.push(ct.map_or(f64::NAN, |t| t.core()));
        mesh_ms.push(mt.map_or(f64::NAN, |t| t.total()));
        for (k, rgba) in [left, right].iter().enumerate() {
            for y in 0..OUT_H as usize {
                let s = y * OUT_W as usize * 4;
                let d = (y * 3840 + k * OUT_W as usize) * 4;
                frame[d..d + OUT_W as usize * 4].copy_from_slice(&rgba[s..s + OUT_W as usize * 4]);
            }
        }
        stdin.write_all(&frame)?;
    }
    drop(stdin);
    let status = ff.wait()?;
    if !status.success() {
        bail!("ffmpeg failed: {status}");
    }
    let worst = |v: &[f64]| v.iter().copied().fold(0.0, f64::max);
    let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len().max(1) as f64;
    run.note(format!(
        "orbit: {frames} frames in {:.1} s -> {}; core adaptive mean {:.2} ms, worst {:.2}; mesh 8x mean {:.2} ms, worst {:.2}",
        started.elapsed().as_secs_f64(), path.display(), mean(&core_ms), worst(&core_ms), mean(&mesh_ms), worst(&mesh_ms)
    ));
    Ok(())
}
