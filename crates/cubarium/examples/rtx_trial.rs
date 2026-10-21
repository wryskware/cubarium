//! RTX-TRIAL bake-off (2026-10-20): the render core's rays by its brick march and by the
//! RTX 5080's ray queries (`cubarium_gpu::wgpu_backend::render_core::rtx`), per ray type,
//! on the trial's own headless device (never a window). Built only with `--features
//! rtx,gpu-counters`.
//!
//! `rtx_trial OUT CONFIG (SAVE | found:SEED) [views=NAME,...]`
//!
//! SAVE is a `cubarium_voxel_sim::saved` world; `found:SEED` founds CONFIG's world (water
//! fidelity 20, no steps) into `OUT/world-save` once and loads it after. Writes `OUT/panels/<view>-{march,hardware,diff-x4}.png` (1920x1080), `OUT/rtx.txt`
//! and `OUT/DONE`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use cubarium::sink::gpu::voxel::{VoxelGpuSink, VoxelGpuSinkOptions};
use cubarium::voxel::project::Projection;
use cubarium::voxel::{LayerConfig, Seeds, VoxelConfig, params_of};
use cubarium_gpu::Gpu;
use cubarium_gpu::wgpu_backend::render_core::rtx::{RayModes, Rays, RtxTrial, SunRays, Vis};
use cubarium_gpu::wgpu_backend::render_core::{Antialias, CoreCamera, CoreLook, CoreTimes, CoreView, EdgeRules, RenderCore, TileBox};
use cubarium_voxel_sim::{Sim, SimConfig};

const OUT_W: u32 = 1920;
const OUT_H: u32 = 1080;
const SIZE: (u32, u32) = (OUT_W, OUT_H);
const FOV: f32 = 35.0;
const RUNS: usize = 7;

const FIXED: CoreLook = CoreLook {
    primary: cubarium_gpu::wgpu_backend::render_core::Primary::Ray,
    edges: EdgeRules::Fixed,
    stamped: true,
    haze: true,
    aa: Antialias::Adaptive { threshold: cubarium_gpu::wgpu_backend::render_core::DEFAULT_THRESHOLD },
    skip: true,
    // The trial times the core's terrain with its interim stamped cells (as when it ran).
    life: false,
    // Dry, as when the trial ran (RC-WATER's water is the core's alone).
    water: false,
    water_smooth: false,
    // RC-WATER's falling-water rule (RC-STREAM's default).
    stream: cubarium_gpu::wgpu_backend::render_core::StreamLook::Flat,
    // RTX-APP: these arms set the mesh path's sun themselves; the core marches.
    sun: cubarium_gpu::wgpu_backend::render_core::SunPath::March,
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

/// Mean |a - b| per channel (of 255), its largest, and the share of pixels that differ.
fn compare(a: &[u8], b: &[u8]) -> (f64, u8, f64) {
    let (mut sum, mut n, mut worst, mut px_diff, mut px) = (0u64, 0u64, 0u8, 0u64, 0u64);
    for (p, q) in a.chunks_exact(4).zip(b.chunks_exact(4)) {
        let mut m = 0u8;
        for i in 0..3 {
            let d = p[i].abs_diff(q[i]);
            sum += u64::from(d);
            n += 1;
            m = m.max(d);
        }
        worst = worst.max(m);
        px += 1;
        px_diff += u64::from(m > 0);
    }
    (sum as f64 / n as f64, worst, px_diff as f64 / px as f64)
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

/// This process's GPU memory, MiB (nvidia-smi).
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

/// Every exposed terrain face as two triangles, a list a 16^3 chunk (x fastest, then y, z).
fn terrain_triangles(wv: &cubarium_voxel::VoxelView<'_>, (w, h, d): (u32, u32, u32)) -> Vec<Vec<[f32; 3]>> {
    let (cw, ch, cd) = (w.div_ceil(16), h.div_ceil(16), d.div_ceil(16));
    let mut out = vec![Vec::new(); (cw * ch * cd) as usize];
    let solid = |x: i64, y: i64, z: i64| y < 0 || (y < i64::from(h) && z >= 0 && z < i64::from(d) && wv.is_solid(x, y as u32, z as u32));
    for z in 0..d {
        for y in 0..h {
            for x in 0..w {
                let (xi, yi, zi) = (i64::from(x), i64::from(y), i64::from(z));
                if !solid(xi, yi, zi) {
                    continue;
                }
                let list = &mut out[(((z / 16) * ch + y / 16) * cw + x / 16) as usize];
                for (axis, side) in [(0, 0), (0, 1), (1, 0), (1, 1), (2, 0), (2, 1)] {
                    let mut nb = [xi, yi, zi];
                    nb[axis] += if side == 1 { 1 } else { -1 };
                    if solid(nb[0], nb[1], nb[2]) {
                        continue;
                    }
                    let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
                    let corner = |du: u32, dv: u32| {
                        let mut c = [x as f32, y as f32, z as f32];
                        c[axis] += side as f32;
                        c[u] += du as f32;
                        c[v] += dv as f32;
                        c
                    };
                    let q = [corner(0, 0), corner(1, 0), corner(1, 1), corner(0, 1)];
                    list.extend([q[0], q[1], q[2], q[0], q[2], q[3]]);
                }
            }
        }
    }
    out
}

struct View {
    name: String,
    view: CoreView,
}

fn main() -> Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 3 {
        bail!("rtx_trial OUT CONFIG (SAVE | found:SEED)");
    }
    let out = PathBuf::from(&a[0]);
    let config = PathBuf::from(&a[1]);
    let text = std::fs::read_to_string(&config).with_context(|| format!("{}", config.display()))?;
    let cfg: VoxelConfig = toml::Value::Table(text.parse()?).try_into()?;
    std::fs::create_dir_all(out.join("panels"))?;
    let mut log = String::new();
    let note = |log: &mut String, s: String| {
        eprintln!("{s}");
        log.push_str(&s);
        log.push('\n');
    };
    let t0 = Instant::now();
    let gpu = Arc::new(Gpu::open_ray_query_trial()?);
    let saved = out.join("world-save");
    let sim = if let Some(seed) = a[2].strip_prefix("found:").filter(|_| !saved.join("fauna.bin").is_file()) {
        // Founded with the studies' water fidelity (20): a picture to time, not a world to show.
        let params = params_of(&cfg, &[])?;
        let founded = cubarium_voxel_sim::found::found_with_water_every(
            &cfg.sim.world,
            &LayerConfig::new(&params, cfg.sim.world.voxel_m),
            cubarium_voxel_fauna::FaunaConfig::default().founder_counts(),
            Seeds::from(seed.parse::<u64>()?),
            false,
            20,
        );
        note(&mut log, format!("founded {} seed {seed} in {:.1} s", config.display(), t0.elapsed().as_secs_f64()));
        cubarium_voxel_sim::saved::save(&saved, &founded.world, &founded.flora, &founded.fauna, 0).map_err(anyhow::Error::msg)?;
        Sim::new(founded.world, founded.flora, founded.fauna, SimConfig::with_threads(8), None)
    } else {
        let path = if a[2].starts_with("found:") { saved.clone() } else { PathBuf::from(&a[2]) };
        let s = cubarium_voxel_sim::saved::load(&path, &[]).map_err(anyhow::Error::msg)?;
        note(&mut log, format!("loaded {} (sim minute {})", path.display(), s.minute));
        Sim::new(s.world, s.flora, s.fauna, SimConfig::with_threads(8), None)
    };
    // The core's volume: the renderer with its animals stamped into the cells.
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
    note(&mut log, format!("world {}x{}x{}, device {} (Vulkan, EXPERIMENTAL_RAY_QUERY)", p.width, p.height, p.depth, gpu.name));
    let mut core = RenderCore::new(&gpu, vol.renderer_parts().1)?;
    let mem0 = gpu_mib();
    let (mut trial, built) = RtxTrial::new(&gpu, &core, vol.renderer_parts().1)?;
    let mem1 = gpu_mib();
    let (box_bytes, _) = trial.boxes();
    note(&mut log, format!(
        "first build: {} chunks, {} holding bricks, {} bricks (AABBs); read+pack {:.2} ms, BLAS+TLAS GPU {:.3} ms, wall {:.2} ms",
        built.chunks, built.filled, built.bricks, built.read_ms, built.gpu_ms, built.wall_ms
    ));
    note(&mut log, format!(
        "memory: this process's GPU memory {mem0:?} -> {mem1:?} MiB over the trial's build (nvidia-smi; the box buffer is {:.2} MiB of it)",
        box_bytes as f64 / 1048576.0
    ));
    {
        let started = Instant::now();
        let tris = terrain_triangles(&sim.world().view(), (p.width, p.height, p.depth));
        let meshed = started.elapsed().as_secs_f64() * 1e3;
        let before = gpu_mib();
        let s = trial.set_triangles(&gpu, &tris)?;
        note(&mut log, format!(
            "triangles (every exposed terrain face, not merged): {} in {} chunks; meshed on the CPU {meshed:.0} ms; BLAS+TLAS GPU {:.2} ms, wall {:.1} ms; GPU memory {before:?} -> {:?} MiB",
            s.bricks, s.filled, s.gpu_ms, s.wall_ms, gpu_mib()
        ));
    }
    let mut full = Vec::new();
    for _ in 0..3 {
        full.push(trial.rebuild_all(&gpu, &core)?);
    }
    note(&mut log, format!(
        "full rebuild (median of 3): GPU {:.3} ms, wall {:.2} ms (read+pack {:.2})",
        median(full.iter().map(|s| s.gpu_ms).collect()), median(full.iter().map(|s| s.wall_ms).collect()),
        median(full.iter().map(|s| s.read_ms).collect())
    ));

    // The views.
    let wv = sim.world().view();
    let (w, d) = (p.width as f32, p.depth as f32);
    let ground = |x: f32, z: f32| wv.surface_y(x as i64, z as u32).unwrap_or(p.height / 3) as f32;
    let mut views = Vec::new();
    let wide = p.depth < 256;
    if wide {
        // The core's study angles round the capture's focus (render-core-2026-10-19: (116, 53, 64)).
        let focus = [116.0f32, ground(116.0, 64.0) + 2.0, 64.0];
        let x0 = focus[0] * p.s as f32 - (OUT_W / 4) as f32;
        let y0 = (p.base as f32 - focus[1] * p.s as f32 - focus[2] * p.rise as f32 - (OUT_H / 4) as f32).max(0.0);
        views.push(View { name: "a-today-view".into(), view: CoreView::oblique(p.s, p.rise, p.base, x0, y0, 2.0, SIZE) });
        for (name, yaw, pitch, across, f) in [
            ("b-three-quarter", 35.0, 35.0, 120.0, focus),
            ("c-close-up", 25.0, 20.0, 40.0, focus),
            ("d-overview", 20.0, 55.0, 240.0, [focus[0], focus[1], d * 0.5]),
            ("e-whole-strip", 20.0, 45.0, 640.0, [focus[0], 30.0, d * 0.5]),
        ] {
            views.push(View { name: name.into(), view: CoreCamera::framing(f, yaw, pitch, FOV, across, SIZE).view(SIZE) });
        }
    } else {
        let focus = [w * 0.5, ground(w * 0.5, d * 0.5) + 2.0, d * 0.5];
        for (name, yaw, pitch, across) in [
            ("near", 25.0, 20.0, 40.0),
            ("mid", 35.0, 35.0, 160.0),
            ("far", 20.0, 45.0, 720.0),
        ] {
            views.push(View { name: name.into(), view: CoreCamera::framing(focus, yaw, pitch, FOV, across, SIZE).view(SIZE) });
        }
    }

    let arms = [
        ("march/march", RayModes { primary: Rays::March, sun: SunRays::March }),
        ("hw/march", RayModes { primary: Rays::Hardware, sun: SunRays::March }),
        ("march/hw", RayModes { primary: Rays::March, sun: SunRays::Hardware }),
        ("hw/hw", RayModes { primary: Rays::Hardware, sun: SunRays::Hardware }),
        ("march/off", RayModes { primary: Rays::March, sun: SunRays::Off }),
        ("hw/off", RayModes { primary: Rays::Hardware, sun: SunRays::Off }),
    ];
    let cold = trial.prepare(&gpu, &arms.map(|(_, m)| m));
    note(&mut log, format!("the six arms' pipelines compiled in {cold:.1} s (in parallel; the driver caches them after)"));
    let line = |t: &CoreTimes| {
        format!(
            "core {:.2} ms (primary {:.2}, refine {:.2} for {:.1}% px)",
            t.core(), t.primary, t.refine, 100.0 * f64::from(t.refined) / f64::from(OUT_W * OUT_H)
        )
    };
    let write = |name: &str, rgba: &[u8]| -> Result<()> {
        cubarium_gpu::target::write_png(&out.join("panels").join(format!("{name}.png")), OUT_W, OUT_H, rgba)
    };
    if let Some(only) = a.get(3).and_then(|s| s.strip_prefix("views=")) {
        let keep: Vec<&str> = only.split(',').collect();
        views.retain(|v| keep.iter().any(|k| v.name.starts_with(k)));
    }
    for v in &views {
        let renderer = vol.renderer_parts().1;
        // The core's own passes: the reference picture and surface.
        trial.remove(&mut core);
        let (reference, _) = core.render(&gpu, renderer, &v.view, FIXED, SIZE)?;
        let ref_surface = core.read_surface(&gpu)?;
        write(&format!("{}-march", v.name), &reference)?;
        for (tag, modes) in arms {
            trial.set_modes(&gpu, &mut core, modes);
            let (rgba, _) = core.render(&gpu, renderer, &v.view, FIXED, SIZE)?;
            let surface = core.read_surface(&gpu)?;
            let differs = |a: &[u32; 4], b: &[u32; 4]| a[0] != b[0] || (a[1] & 0x1FFF) != (b[1] & 0x1FFF);
            let other = surface.iter().zip(&ref_surface).filter(|(a, b)| differs(a, b)).count();
            let (mean, worst, share) = compare(&rgba, &reference);
            let dec = |s: &[u32; 4]| ((s[0] & 0xFFF, (s[0] >> 12) & 0x1FF, s[0] >> 21), s[1] & 7, (s[1] >> 3) & 15, (s[1] >> 7) & 15, f32::from_bits(s[2]));
            let odd: Vec<_> = surface.iter().zip(&ref_surface).enumerate()
                .filter(|(_, (a, b))| differs(a, b))
                .step_by(97).take(3)
                .map(|(i, (a, b))| format!("px ({}, {}): {:?} vs {:?}", i as u32 % OUT_W, i as u32 / OUT_W, dec(a), dec(b)))
                .collect();
            note(&mut log, format!(
                "IMAGE {} {tag}: vs the core's own passes mean {mean:.4}/255, max {worst}, {:.4}% px differ; texel met differs at {other} px ({:.4}%){}{}",
                v.name, 100.0 * share, 100.0 * other as f64 / surface.len() as f64,
                if odd.is_empty() { "" } else { ", e.g. " }, odd.join("; ")
            ));
            if tag == "hw/hw" {
                write(&format!("{}-hardware", v.name), &rgba)?;
                write(&format!("{}-diff-x4", v.name), &diff_x4(&rgba, &reference))?;
            }
        }
        // GPU times: every arm once a round, RUNS rounds (the 5080 is shared), medians.
        let looks = [("adaptive", FIXED), ("1-ray", CoreLook { aa: Antialias::None, ..FIXED })];
        let mut runs: Vec<Vec<CoreTimes>> = vec![Vec::new(); (arms.len() + 1) * looks.len()];
        for round in 0..RUNS + 1 {
            for (ai, arm) in std::iter::once(None).chain(arms.iter().map(|(_, m)| Some(*m))).enumerate() {
                match arm {
                    None => trial.remove(&mut core),
                    Some(m) => trial.set_modes(&gpu, &mut core, m),
                }
                for (li, (_, look)) in looks.iter().enumerate() {
                    core.reset_history();
                    if let (_, Some(t)) = core.render(&gpu, renderer, &v.view, *look, SIZE)? {
                        if round > 0 {
                            runs[ai * looks.len() + li].push(t);
                        }
                    }
                }
            }
        }
        for (ai, tag) in std::iter::once("core").chain(arms.iter().map(|(t, _)| *t)).enumerate() {
            for (li, (lt, _)) in looks.iter().enumerate() {
                let all = &runs[ai * looks.len() + li];
                let med = |f: &dyn Fn(&CoreTimes) -> f64| median(all.iter().map(f).collect());
                let t = CoreTimes {
                    primary: med(&|t| t.primary),
                    flag: med(&|t| t.flag),
                    refine: med(&|t| t.refine),
                    resolve: med(&|t| t.resolve),
                    refined: all.first().map_or(0, |t| t.refined),
                    ..CoreTimes::default()
                };
                note(&mut log, format!("TIMING {} {tag} {lt}: {}", v.name, line(&t)));
            }
        }
        // AO probe rays: 4 a pixel, 8 voxels long (timing only, never drawn).
        trial.set_modes(&gpu, &mut core, RayModes { primary: Rays::Hardware, sun: SunRays::Hardware });
        core.render(&gpu, renderer, &v.view, CoreLook { aa: Antialias::None, ..FIXED }, SIZE)?;
        let mut ao: [Vec<f64>; 2] = Default::default();
        let mut open = [0.0; 2];
        for _ in 0..RUNS {
            for (i, how) in [Rays::March, Rays::Hardware].into_iter().enumerate() {
                let (t, o) = trial.ao_probe(&gpu, &core, renderer, 4, 8.0, how)?;
                ao[i].push(t);
                open[i] = o;
            }
        }
        for (i, how) in ["march", "hw"].iter().enumerate() {
            note(&mut log, format!("TIMING {} AO-probe {how}: 4 rays x 8 voxels a pixel {:.2} ms, mean open {:.4}", v.name, median(ao[i].clone()), open[i]));
        }
        // The visibility probe: terrain alone, march | AABBs | triangles.
        core.render(&gpu, renderer, &v.view, CoreLook { aa: Antialias::None, ..FIXED }, SIZE)?;
        let probes = [("primary", false, 0u32), ("primary+sun", true, 0), ("primary+sun+4ao", true, 4)];
        let ways = [(Vis::March, "march"), (Vis::Aabbs, "aabbs"), (Vis::Triangles, "triangles")];
        let mut vis: Vec<Vec<f64>> = vec![Vec::new(); probes.len() * ways.len()];
        let mut means = vec![0.0; probes.len() * ways.len()];
        for round in 0..RUNS + 1 {
            for (pi, &(_, sun, ao)) in probes.iter().enumerate() {
                for (wi, &(how, _)) in ways.iter().enumerate() {
                    let (ms, mean) = trial.vis_probe(&gpu, &core, renderer, how, sun, ao, 8.0)?;
                    if round > 0 {
                        vis[pi * ways.len() + wi].push(ms);
                    }
                    means[pi * ways.len() + wi] = mean;
                }
            }
        }
        for (pi, (pt, _, _)) in probes.iter().enumerate() {
            let cells: Vec<String> = ways
                .iter()
                .enumerate()
                .map(|(wi, (_, wt))| format!("{wt} {:.2} ms (mean {:.4})", median(vis[pi * ways.len() + wi].clone()), means[pi * ways.len() + wi]))
                .collect();
            note(&mut log, format!("VIS {} {pt}: {}", v.name, cells.join(", ")));
        }
        std::fs::write(out.join("rtx.txt"), &log)?;
    }

    // Digs: zero the cell under the first perspective view's centre, then the next five
    // along x, each with the core's tile update and the trial's chunk rebuild.
    let v = &views[views.len().min(2) - 1];
    let renderer = vol.renderer_parts().1;
    trial.set_modes(&gpu, &mut core, RayModes { primary: Rays::Hardware, sun: SunRays::Hardware });
    let (before, _) = core.render(&gpu, renderer, &v.view, FIXED, SIZE)?;
    let s = core.read_surface(&gpu)?[(OUT_H / 2 * OUT_W + OUT_W / 2) as usize];
    let cell = (s[0] & 0xFFF, (s[0] >> 12) & 0x1FF, s[0] >> 21);
    let cells = renderer.volume_view().texture().clone();
    let mut tiles_ms = Vec::new();
    let mut rebuild = Vec::new();
    for i in 0..6u32 {
        let x = (cell.0 + i) % p.width;
        gpu.queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: &cells, mip_level: 0, origin: wgpu::Origin3d { x, y: cell.1, z: cell.2 }, aspect: wgpu::TextureAspect::All },
            &[0u8; 4],
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4), rows_per_image: Some(1) },
            wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
        );
        let tile = [TileBox { x: x..x + 1, z: cell.2..cell.2 + 1 }];
        tiles_ms.push(core.update_tiles(&gpu, &tile)?.unwrap_or(f64::NAN));
        rebuild.push(trial.update_tiles(&gpu, &core, &tile)?);
    }
    let r = &rebuild[rebuild.len() / 2];
    note(&mut log, format!(
        "dig at {cell:?} (+5 along x): core bricks {:.3} ms; trial {} chunks: read+pack {:.2} ms, BLAS+TLAS GPU {:.3} ms, wall {:.2} ms (medians of 6: GPU {:.3}, wall {:.2})",
        median(tiles_ms), r.chunks, r.read_ms, r.gpu_ms, r.wall_ms,
        median(rebuild.iter().map(|s| s.gpu_ms).collect()), median(rebuild.iter().map(|s| s.wall_ms).collect())
    ));
    let (hw, _) = core.render(&gpu, renderer, &v.view, FIXED, SIZE)?;
    trial.set_modes(&gpu, &mut core, RayModes { primary: Rays::March, sun: SunRays::March });
    let (march, _) = core.render(&gpu, renderer, &v.view, FIXED, SIZE)?;
    let (_, _, changed) = compare(&hw, &before);
    let (mean, worst, share) = compare(&hw, &march);
    note(&mut log, format!(
        "after the digs: {:.3}% px changed; hardware vs march mean {mean:.4}, max {worst}, {:.4}% px differ",
        100.0 * changed, 100.0 * share
    ));
    write(&format!("{}-dug-hardware", v.name), &hw)?;
    write(&format!("{}-dug-march", v.name), &march)?;
    let errors = gpu.take_errors();
    note(&mut log, format!("wgpu errors: {}", if errors.is_empty() { "none".to_owned() } else { errors.join(" | ") }));
    note(&mut log, format!("done in {:.1} s", t0.elapsed().as_secs_f64()));
    std::fs::write(out.join("rtx.txt"), &log)?;
    std::fs::write(out.join("DONE"), "rtx trial written\n")?;
    Ok(())
}
