//! RTX-MESH bake-off (2026-10-20): the mesh path's sun ray by the core's brick march and by
//! the RTX cores against triangle BLASes built from the chunk meshes
//! (`cubarium_gpu::wgpu_backend::mesh_core::rtx`), beside the render core's rays, on the RTX
//! trial's own headless device (never a window). Built only with `--features rtx,gpu-counters`.
//!
//! `rtx_mesh OUT CONFIG WORLD study|scale [WxH]`
//!
//! WORLD is a `cubarium_voxel_sim::saved` world or `terrain:SEED` (CONFIG's terrain alone, as
//! MESH-BAKEOFF's scale run). `study`: the core's angles a-e and the slicer at the most planted
//! animal's spot; `scale`: near, mid and far at the world's middle. Arms interleaved, medians
//! of 7. Writes `OUT/panels/*.png`, `OUT/labels.tsv`, `OUT/rtx-mesh.txt`, `OUT/DONE`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use cubarium::sink::gpu::voxel::{VoxelGpuSink, VoxelGpuSinkOptions};
use cubarium::voxel::project::Projection;
use cubarium::voxel::{LayerConfig, VoxelConfig, params_of};
use cubarium_gpu::Gpu;
use cubarium_gpu::wgpu_backend::mesh_core::MeshCore;
use cubarium_gpu::wgpu_backend::mesh_core::rtx::{MeshRtx, MeshSun, REACH};
use cubarium_gpu::wgpu_backend::render_core::{Antialias, CoreCamera, CoreLook, CoreView, EdgeRules, HazeRule, RenderCore, SkyLook, TileBox};
use cubarium_voxel_sim::{Sim, SimConfig};

const FOV: f32 = 35.0;
const RUNS: usize = 7;

/// Terrain alone on every arm, as MESH-BAKEOFF (the mesh path does not mesh the core's
/// interim stamped plant and animal cells; the plants' shade on terrain is in all arms).
const LOOK: CoreLook = CoreLook {
    plan: cubarium_gpu::wgpu_backend::render_core::plan::PlanLook::NORMAL,
    primary: cubarium_gpu::wgpu_backend::render_core::Primary::Ray,
    edges: EdgeRules::Fixed,
    stamped: false,
    haze: true,
    aa: Antialias::Adaptive { threshold: cubarium_gpu::wgpu_backend::render_core::DEFAULT_THRESHOLD },
    skip: true,
    life: false,
    // Dry, as MESH-BAKEOFF (RC-WATER's water is the core's alone).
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

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(f64::NAN)
}

/// Median and spread ((max - min) / median, %) of a sample.
fn spread(v: &[f64]) -> (f64, f64) {
    let m = median(v.to_vec());
    let lo = v.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = v.iter().copied().fold(0.0, f64::max);
    (m, 100.0 * (hi - lo) / m.max(1e-9))
}

/// Mean |a - b| per channel (of 255), the largest, and pixels whose largest channel differs.
fn compare(a: &[u8], b: &[u8]) -> (f64, u8, usize) {
    let (mut sum, mut n, mut worst, mut px) = (0u64, 0u64, 0u8, 0usize);
    for (p, q) in a.chunks_exact(4).zip(b.chunks_exact(4)) {
        let mut m = 0u8;
        for i in 0..3 {
            let d = p[i].abs_diff(q[i]);
            sum += u64::from(d);
            n += 1;
            m = m.max(d);
        }
        worst = worst.max(m);
        px += usize::from(m > 0);
    }
    (sum as f64 / n.max(1) as f64, worst, px)
}

fn diff_x(a: &[u8], b: &[u8], k: u8) -> Vec<u8> {
    a.chunks_exact(4)
        .zip(b.chunks_exact(4))
        .flat_map(|(p, q)| {
            let d = |i: usize| p[i].abs_diff(q[i]).saturating_mul(k);
            [d(0), d(1), d(2), 255]
        })
        .collect()
}

/// Bytes of GPU memory wgpu counts for acceleration structures (the `counters` feature).
fn as_memory(gpu: &Gpu) -> Option<isize> {
    let m = gpu.device.get_internal_counters().hal.acceleration_structure_memory.read();
    (m != 0).then_some(m)
}

fn gpu_mib() -> Option<u64> {
    let out = std::process::Command::new("nvidia-smi")
        .args(["--query-compute-apps=pid,used_memory", "--format=csv,noheader,nounits"])
        .output()
        .ok()?;
    let me = std::process::id().to_string();
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.split_once(','))
        .find(|(pid, _)| pid.trim() == me)
        .and_then(|(_, m)| m.trim().parse().ok())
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
        std::fs::write(self.out.join("rtx-mesh.txt"), &self.log)?;
        std::fs::write(self.out.join("labels.tsv"), &self.labels)?;
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Arm {
    Core,
    Mesh(u32, MeshSun),
    NoShadows(u32),
}

impl Arm {
    fn name(&self) -> String {
        match self {
            Arm::Core => "core".into(),
            Arm::Mesh(s, MeshSun::March) => format!("mesh{s}-march"),
            Arm::Mesh(s, MeshSun::Hardware) => format!("mesh{s}-hw"),
            Arm::Mesh(s, MeshSun::HardwareTerrain) => format!("mesh{s}-hw-terrain"),
            Arm::Mesh(s, MeshSun::HardwarePlantMarch) => format!("mesh{s}-hw-plant-march"),
            Arm::NoShadows(s) => format!("mesh{s}-no-sun"),
        }
    }
}

const ARMS: [Arm; 8] = [
    Arm::Core,
    Arm::Mesh(4, MeshSun::March),
    Arm::Mesh(4, MeshSun::Hardware),
    Arm::Mesh(8, MeshSun::March),
    Arm::Mesh(8, MeshSun::Hardware),
    Arm::Mesh(8, MeshSun::HardwarePlantMarch),
    Arm::Mesh(8, MeshSun::HardwareTerrain),
    Arm::NoShadows(8),
];

struct World<'a> {
    gpu: &'a Gpu,
    vol: &'a VoxelGpuSink,
    core: &'a mut RenderCore,
    mesh: &'a mut MeshCore,
    rtx: &'a mut MeshRtx,
}

impl World<'_> {
    /// One frame of `arm`: its picture and GPU time (ms; shade + extra for the mesh arms too).
    fn draw(&mut self, arm: Arm, view: &CoreView, size: (u32, u32)) -> Result<(Vec<u8>, f64, f64)> {
        let renderer = self.vol.renderer_parts().1;
        match arm {
            Arm::Core => {
                self.core.reset_history();
                let (rgba, t) = self.core.render(self.gpu, renderer, view, LOOK, size)?;
                let t = t.map_or(f64::NAN, |t| t.core());
                Ok((rgba, t, f64::NAN))
            }
            Arm::Mesh(samples, sun) => {
                self.rtx.set_sun(self.gpu, self.mesh, sun)?;
                self.mesh.reset_history();
                let (rgba, t) = self.mesh.render(self.gpu, renderer, view, LOOK, samples, true, size)?;
                Ok((rgba, t.map_or(f64::NAN, |t| t.total()), t.map_or(f64::NAN, |t| t.shade + t.extra)))
            }
            Arm::NoShadows(samples) => {
                self.mesh.reset_history();
                let (rgba, t) = self.mesh.render(self.gpu, renderer, view, LOOK, samples, false, size)?;
                Ok((rgba, t.map_or(f64::NAN, |t| t.total()), t.map_or(f64::NAN, |t| t.shade + t.extra)))
            }
        }
    }
}

/// One view: every arm interleaved, `RUNS` times after a warm-up, then the pictures, the
/// image differences and the probes.
fn bake(run: &mut Run, w: &mut World<'_>, name: &str, view: &CoreView) -> Result<()> {
    let size = run.size;
    let mut times: Vec<(Vec<f64>, Vec<f64>)> = ARMS.iter().map(|_| (Vec::new(), Vec::new())).collect();
    for round in 0..RUNS + 1 {
        for (i, &arm) in ARMS.iter().enumerate() {
            let (_, t, s) = w.draw(arm, view, size)?;
            if round > 0 {
                times[i].0.push(t);
                times[i].1.push(s);
            }
        }
    }
    let mut pics = Vec::new();
    for &arm in &ARMS {
        pics.push(w.draw(arm, view, size)?.0);
    }
    let med: Vec<(f64, f64, f64)> = times
        .iter()
        .map(|(t, s)| {
            let (m, sp) = spread(t);
            (m, sp, median(s.clone()))
        })
        .collect();
    let at = |a: Arm| ARMS.iter().position(|&b| b == a).unwrap();
    let mut line = format!("{name}:");
    for (i, arm) in ARMS.iter().enumerate() {
        line.push_str(&format!(" {} {:.2} ms (+-{:.0}%", arm.name(), med[i].0, med[i].1));
        if !med[i].2.is_nan() {
            line.push_str(&format!(", shade {:.2}", med[i].2));
        }
        line.push(')');
        line.push(';');
    }
    run.note(line);
    let off = med[at(Arm::NoShadows(8))].2;
    let s8 = |sun| med[at(Arm::Mesh(8, sun))].2 - off;
    run.note(format!(
        "{name} sun cost at 8x (shade - no-sun shade): march {:.2} ms, hardware both geometries {:.2} ms, hardware terrain + plant march {:.2} ms, hardware terrain alone {:.2} ms",
        s8(MeshSun::March), s8(MeshSun::Hardware), s8(MeshSun::HardwarePlantMarch), s8(MeshSun::HardwareTerrain)
    ));
    for samples in [4u32, 8] {
        let m = &pics[at(Arm::Mesh(samples, MeshSun::March))];
        let h = &pics[at(Arm::Mesh(samples, MeshSun::Hardware))];
        let (mean, worst, px) = compare(h, m);
        let (tm, tw, tpx) = compare(&pics[at(Arm::Mesh(8, MeshSun::HardwareTerrain))], &pics[at(Arm::Mesh(8, MeshSun::March))]);
        let (cm, cw, _) = compare(h, &pics[0]);
        let (pm, pw, ppx) = compare(&pics[at(Arm::Mesh(8, MeshSun::HardwarePlantMarch))], &pics[at(Arm::Mesh(8, MeshSun::March))]);
        run.note(format!(
            "{name} {samples}x |hw - march|: mean {mean:.4}/255, max {worst}, {px} px differ ({:.4}%); vs core adaptive mean {cm:.3}, max {cw}{}",
            100.0 * px as f64 / f64::from(size.0 * size.1),
            if samples == 8 { format!("; hw terrain + plant march vs march mean {pm:.4}, max {pw}, {ppx} px; hw terrain alone vs march mean {tm:.4}, max {tw}, {tpx} px (the plants' shade)") } else { String::new() }
        ));
        if samples == 8 {
            run.png(&format!("{name}-diff"), &format!("|MESH 8x HW SUN - MESH 8x MARCH| x 16: mean {mean:.3}, max {worst}"), &diff_x(h, m, 16))?;
        }
    }
    for (i, arm) in ARMS.iter().enumerate() {
        if matches!(arm, Arm::NoShadows(_) | Arm::Mesh(_, MeshSun::HardwareTerrain | MeshSun::HardwarePlantMarch)) {
            continue;
        }
        let label = match arm {
            Arm::Core => format!("CORE rays, adaptive 3x3: {:.1} ms", med[i].0),
            Arm::Mesh(s, MeshSun::March) => format!("MESH {s}x, sun MARCHED: {:.1} ms", med[i].0),
            Arm::Mesh(s, _) => format!("MESH {s}x, sun HARDWARE: {:.1} ms", med[i].0),
            Arm::NoShadows(_) => unreachable!(),
        };
        run.png(&format!("{name}-{}", arm.name()), &label, &pics[i])?;
    }
    // The probes, over the 8x frame's surface (interleaved, medians of RUNS).
    w.draw(Arm::Mesh(8, MeshSun::March), view, size)?;
    let renderer = w.vol.renderer_parts().1;
    let probes = [("4 AO x 8 vox", 4u32, 0u32), ("1 reflection x 128 vox", 0, 1), ("4 AO + 1 reflection", 4, 1)];
    let mut pt: Vec<[Vec<f64>; 2]> = probes.iter().map(|_| [Vec::new(), Vec::new()]).collect();
    let mut means = vec![[0.0; 2]; probes.len()];
    for round in 0..RUNS + 1 {
        for (k, &(_, ao, refl)) in probes.iter().enumerate() {
            for hw in [false, true] {
                let (ms, mean) = w.rtx.probe(w.gpu, w.mesh, renderer, hw, ao, 8.0, refl)?;
                if round > 0 {
                    pt[k][usize::from(hw)].push(ms);
                }
                means[k][usize::from(hw)] = mean;
            }
        }
    }
    for (k, &(label, _, _)) in probes.iter().enumerate() {
        let (m, ms) = spread(&pt[k][0]);
        let (h, hs) = spread(&pt[k][1]);
        run.note(format!(
            "{name} probe {label} a px: march {m:.2} ms (+-{ms:.0}%), hardware {h:.2} ms (+-{hs:.0}%), x{:.1}; mean {:.4} vs {:.4}",
            m / h.max(1e-9), means[k][0], means[k][1]
        ));
    }
    run.flush()
}

/// Dig the top cell of `n` columns around (x, z): each dig's remesh and BLAS rebuild, undone.
fn digs(run: &mut Run, w: &mut World<'_>, x: i32, z: i32, n: i32) -> Result<()> {
    let p = w.vol.params();
    let (mut remesh, mut gpu_ms, mut wall, mut blas, mut created) = (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for i in 0..n {
        let (cx, cz) = (x + 7 * i, z + 3 * (i % 3));
        let Some(y) = (0..p.height as i32).rev().find(|&y| w.mesh.solid(cx, y, cz)) else { continue };
        let cell = [cx.rem_euclid(p.width as i32) as u32, y as u32, cz as u32];
        for solid in [false, true] {
            let t = Instant::now();
            let r = w.mesh.dig(w.gpu, cell, solid)?;
            let b = w.rtx.sync(w.gpu, w.mesh)?;
            if !solid {
                remesh.push(r.mesh_ms + r.upload_ms);
                gpu_ms.push(b.gpu_ms);
                wall.push(t.elapsed().as_secs_f64() * 1e3);
                blas.push(b.blas as f64);
                created.push(b.created as f64);
            }
        }
    }
    run.note(format!(
        "dig one voxel (median of {}): remesh + upload {:.3} ms CPU; {:.0} BLASes rebuilt ({:.0} made anew) + the TLAS: GPU {:.3} ms; whole dig wall {:.2} ms",
        remesh.len(), median(remesh), median(blas), median(created), median(gpu_ms), median(wall)
    ));
    Ok(())
}

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 4 {
        bail!("rtx_mesh OUT CONFIG WORLD study|scale [WxH]");
    }
    let out = PathBuf::from(&a[0]);
    let config = PathBuf::from(&a[1]);
    let mode = a[3].as_str();
    let size = match a.get(4) {
        Some(s) => {
            let (x, y) = s.split_once('x').context("size WxH")?;
            (x.parse()?, y.parse()?)
        }
        None => (1920u32, 1080u32),
    };
    let text = std::fs::read_to_string(&config).with_context(|| format!("{}", config.display()))?;
    let cfg: VoxelConfig = toml::Value::Table(text.parse()?).try_into()?;
    std::fs::create_dir_all(out.join("panels"))?;
    let mut run = Run { out: out.clone(), size, log: String::new(), labels: String::new() };
    let t0 = Instant::now();
    let gpu = Arc::new(Gpu::open_ray_query_trial()?);
    let (world, flora, fauna) = if let Some(seed) = a[2].strip_prefix("terrain:") {
        let seed: u64 = seed.parse()?;
        let params = params_of(&cfg, &[])?;
        let world = cubarium_voxel::World::new(cubarium_voxel::Config { seed, ..cfg.sim.world.clone() });
        let (flora, fauna) = LayerConfig::new(&params, cfg.sim.world.voxel_m).layers();
        run.note(format!("terrain seed {seed} generated in {:.1} s (no plants, animals or water pre-roll)", t0.elapsed().as_secs_f64()));
        (world, flora, fauna)
    } else {
        let s = cubarium_voxel_sim::saved::load(Path::new(&a[2]), &[]).map_err(anyhow::Error::msg)?;
        run.note(format!("loaded {} (sim minute {})", a[2], s.minute));
        (s.world, s.flora, s.fauna)
    };
    let sim = Sim::new(world, flora, fauna, SimConfig::with_threads(8), None);
    let mut vol_cfg = cfg.clone();
    vol_cfg.figures.animals = cubarium::voxel::figure::AnimalDraw::Stamped;
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &cfg.sim.world)?;
    let mut vol = VoxelGpuSink::headless_on(
        &vol_cfg,
        proj,
        VoxelGpuSinkOptions { models: cubarium::voxel::load_models(&cfg), ..VoxelGpuSinkOptions::default() },
        gpu.clone(),
    )?;
    stage(&mut vol, &sim)?;
    let p = vol.params();
    run.note(format!("world {}x{}x{}, {}x{} px, device {} (Vulkan, EXPERIMENTAL_RAY_QUERY, the adapter's buffer sizes)", p.width, p.height, p.depth, size.0, size.1, gpu.name));
    let mut core = RenderCore::new(&gpu, vol.renderer_parts().1)?;
    // The core as the mesh path draws: no sky passes, today's haze by world z.
    core.set_sky(SkyLook { on: false, haze: HazeRule::WorldZ, ..SkyLook::default() });
    let mut mesh = MeshCore::new(&gpu, vol.renderer_parts().1, core.bricks(), core.sky_cut())?;
    let st = mesh.stats();
    run.note(format!(
        "meshes: built in {:.1} ms, {} chunks ({} with faces), {} quads = {} triangles; vertices {:.1} MB in a {:.1} MB pool",
        mesh.build_ms, st.chunks, st.nonempty, st.quads, 2 * st.quads, st.vertex_bytes as f64 / 1e6, st.pool_bytes as f64 / 1e6
    ));
    let (as0, mib0) = (as_memory(&gpu), gpu_mib());
    let (mut rtx, built) = MeshRtx::new(&gpu, &mut mesh)?;
    let (as1, mib1) = (as_memory(&gpu), gpu_mib());
    run.note(format!(
        "first build: terrain {} BLASes ({} triangles); sun-stopping cells {} ({} BLASes, {} triangles; faces meshed from the CPU-side classes {:.1} ms); TLAS {} instances ({} laps either side of the first); BLAS+TLAS GPU {:.3} ms, wall {:.2} ms",
        built.blas, built.triangles, built.stop_cells, built.stop_blas, built.stop_triangles, built.stop_ms, built.instances, rtx.side_laps(), built.gpu_ms, built.wall_ms
    ));
    run.note(format!(
        "memory: acceleration structures (wgpu's counter) {:.2} -> {:.2} MiB; this process (nvidia-smi) {mib0:?} -> {mib1:?} MiB",
        as0.unwrap_or(0) as f64 / 1048576.0, as1.unwrap_or(0) as f64 / 1048576.0
    ));
    let mut full = Vec::new();
    for _ in 0..3 {
        full.push(rtx.rebuild_all(&gpu, &mut mesh)?);
    }
    run.note(format!(
        "full rebuild (median of 3): GPU {:.3} ms, wall {:.2} ms",
        median(full.iter().map(|b| b.gpu_ms).collect()), median(full.iter().map(|b| b.wall_ms).collect())
    ));
    let cold = rtx.prepare(&gpu, &[MeshSun::Hardware, MeshSun::HardwarePlantMarch, MeshSun::HardwareTerrain])?;
    run.note(format!("the three hardware arms' shade pipelines (4 each) compiled in {cold:.1} s (in parallel; cached by the driver after)"));
    {
        // The core's dirty list: 8 boxes of 16x16 columns, all three ways.
        let renderer = vol.renderer_parts().1;
        let boxes: Vec<_> = (0..8u32).map(|i| TileBox { x: i * 80..i * 80 + 16, z: 32..48.min(p.depth) }).collect();
        let (mut m, mut b, mut bw, mut sm) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for _ in 0..3 {
            core.update_tiles(&gpu, &boxes)?;
            let t = Instant::now();
            mesh.update_tiles(&gpu, renderer, &boxes)?;
            m.push(t.elapsed().as_secs_f64() * 1e3);
            let s = rtx.sync(&gpu, &mut mesh)?;
            b.push(s.gpu_ms);
            bw.push(s.wall_ms);
            sm.push(s.stop_ms);
        }
        run.note(format!(
            "8 dirty 16x16 tiles: meshes {:.2} ms all told (read back, remesh, upload); their BLASes (both geometries) + the TLAS GPU {:.3} ms, wall {:.2} ms (of it those chunks' stop faces meshed from the CPU-side classes {:.2} ms)",
            median(m), median(b), median(bw), median(sm)
        ));
    }
    let mut w = World { gpu: &gpu, vol: &vol, core: &mut core, mesh: &mut mesh, rtx: &mut rtx };
    let ground = |w: &World<'_>, x: f32, z: f32| -> f32 {
        (0..p.height as i32).rev().find(|&y| w.mesh.solid(x as i32, y, z as i32)).unwrap_or(0) as f32
    };
    match mode {
        "study" => {
            // MESH-BAKEOFF's and the core's focus on the wide world (116, 53, 64).
            let fx = 116.0f32.min(p.width as f32 - 1.0);
            let fz = 64.0f32.min(p.depth as f32 - 1.0);
            let focus = [fx, ground(&w, fx, fz) + 2.0, fz];
            run.note(format!("focus voxel ({:.0}, {:.0}, {:.0}); {REACH} vox probe reflections", focus[0], focus[1], focus[2]));
            let (cw, ch) = (size.0 / 2, size.1 / 2);
            let x0 = (focus[0] * p.s as f32) as i32 - cw as i32 / 2;
            let fy_px = p.base - (focus[1] * p.s as f32) as i32 - (focus[2] * p.rise as f32) as i32;
            let y0 = (fy_px - ch as i32 / 2).clamp(0, (p.raster_h as i32 - ch as i32).max(0));
            let ob = CoreView::oblique(p.s, p.rise, p.base, x0 as f32, y0 as f32, 2.0, size);
            bake(&mut run, &mut w, "a-today-view", &ob)?;
            let angles = [
                ("b-three-quarter", 35.0, 35.0, 120.0, focus),
                ("c-close-up", 25.0, 20.0, 40.0, focus),
                ("d-overview", 20.0, 55.0, 240.0, [fx, focus[1], p.depth as f32 * 0.5]),
                ("e-far", 20.0, 45.0, 640.0, [fx, 30.0, p.depth as f32 * 0.5]),
            ];
            for (name, yaw, pitch, across, f) in angles {
                bake(&mut run, &mut w, name, &CoreCamera::framing(f, yaw, pitch, FOV, across, size).view(size))?;
            }
            let mut cam = CoreCamera::framing(focus, 35.0, 35.0, FOV, 120.0, size);
            let level = focus[1] as i32 - 4;
            cam.set_slice(Some(level));
            run.note(format!("slicer at level {level}:"));
            bake(&mut run, &mut w, "b-slice", &cam.view(size))?;
            digs(&mut run, &mut w, focus[0] as i32, focus[2] as i32, 9)?;
        }
        "scale" => {
            let (cx, cz) = (p.width as f32 * 0.5, p.depth as f32 * 0.5);
            let focus = [cx, ground(&w, cx, cz) + 2.0, cz];
            run.note(format!("focus voxel ({:.0}, {:.0}, {:.0})", focus[0], focus[1], focus[2]));
            let far = p.width.max(p.depth) as f32 * 1.1;
            for (name, across) in [("near", 40.0), ("mid", 240.0), ("far", far)] {
                let view = CoreCamera::framing(focus, 30.0, 40.0, FOV, across, size).view(size);
                bake(&mut run, &mut w, &format!("scale-{name}"), &view)?;
            }
            digs(&mut run, &mut w, focus[0] as i32, focus[2] as i32, 9)?;
        }
        _ => bail!("mode {mode}: study or scale"),
    }
    run.note(format!("done in {:.1} s", t0.elapsed().as_secs_f64()));
    run.flush()?;
    std::fs::write(out.join("DONE"), "rtx-mesh captures written\n")?;
    Ok(())
}
