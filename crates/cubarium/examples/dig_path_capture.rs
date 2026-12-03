//! DIG-PATH probe (2026-10-20): digs of increasing size through the app's own path — the
//! snapshot pack (`SnapshotCopier` → `stage_snapshot`), then the free camera's asynchronous
//! frame (`free_submit`: the upload-only walk frame, the core's brick patch, the mesh
//! primary's remesh, the hardware sun's BLAS rebuild) — headless, never a window.
//!
//! `dig_path_capture OUT CONFIG SAVE ARM [W H]`, ARM `patch` (DIG-PATH: the terrain patched
//! where the change record says it moved) or `whole` (every terrain edit packed in full, the
//! path before DIG-PATH). Per dig: the pack's CPU ms and its terrain step, the frame's submit
//! wall (calling thread), the remeshed chunks, and submit-to-done ms of the frames before,
//! at and after the dig; then the picture after the dig on Mesh{4} (the hardware sun where
//! the device has ray queries) and Ray, uncut and under a slicer cut through the pit, each
//! compared with a fresh renderer of the same world (pixels differing at all). Writes
//! `OUT/<ARM>.tsv`, `OUT/<ARM>.txt`, `OUT/panels/<ARM>-dig<k>-{mesh,mesh-cut}.png`.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use cubarium::sink::GpuTargetKind;
use cubarium::sink::gpu::voxel::hosted::free_cam::{self, FreeFlight};
use cubarium::sink::gpu::voxel::snapshot::{PackSnapshot, SnapshotCopier};
use cubarium::sink::gpu::voxel::{TerrainPack, VoxelGpuSink, VoxelGpuSinkOptions};
use cubarium::voxel::VoxelConfig;
use cubarium::voxel::project::Projection;
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreLook, CoreView, Primary};
use cubarium_voxel::{CellEdit, Material};
use cubarium_voxel_sim::{Sim, SimConfig};

/// The pits' sides, voxels (0.125 m each): a single cell up to 3 m.
const SIDES: [u32; 6] = [1, 2, 4, 8, 16, 24];

fn sink(cfg: &VoxelConfig, proj: Projection) -> Result<VoxelGpuSink> {
    VoxelGpuSink::new(
        cfg,
        proj,
        VoxelGpuSinkOptions { target: GpuTargetKind::Headless, models: cubarium::voxel::load_models(cfg), ..VoxelGpuSinkOptions::default() },
    )
}

/// Stage the live world through the snapshot path until the sky plane is current (bounded):
/// the first pack's ms and the seconds until the sky plane for this terrain landed. The
/// pack must land within [`PACK_WAIT`]; the sky plane is baked whole on every terrain edit
/// (about 16 s of the wide world on 15 threads, longer under load) and gets [`sky_wait`].
fn stage_snap(sink: &mut VoxelGpuSink, copier: &mut SnapshotCopier, snap: &mut PackSnapshot, sim: &Sim, clock: f64) -> Result<(f64, f64, TerrainPack)> {
    sink.set_clock(sim.world().tick(), clock);
    let at = Instant::now();
    copier.fill(&sim.world().view(), sim.flora().view(), sim.fauna().view(), snap);
    let copy_ms = at.elapsed().as_secs_f64() * 1e3;
    let mut first = None;
    let (mut staged, mut refused) = (0u32, 0u32);
    loop {
        let ok = sink.stage_snapshot(snap);
        if ok {
            staged += 1;
        } else {
            refused += 1;
        }
        if ok && first.is_none() {
            // The pack that took the snapshot in: what it did with the terrain (later packs
            // of the same snapshot see the terrain unmoved).
            first = Some((sink.last_pack().0, sink.last_terrain_pack()));
            // With `pack-profile`: the first pack's phases, and the snapshot copy before it.
            let phases = cubarium::sink::gpu::pack_timer::phases();
            if !phases.is_empty() {
                let list: Vec<String> = phases.iter().map(|(n, ms)| format!("{n} {ms:.1}")).collect();
                eprintln!("pack phases (copy {copy_ms:.1} ms): {}", list.join(", "));
            }
        }
        if ok && (!sink.light_pending() || no_sky_wait()) {
            if staged > 1 {
                // The pack that took the sky plane in (with `pack-profile`, its phases).
                let phases = cubarium::sink::gpu::pack_timer::phases();
                if !phases.is_empty() {
                    let list: Vec<String> = phases.iter().filter(|p| p.1 >= 0.5).map(|(n, ms)| format!("{n} {ms:.1}")).collect();
                    eprintln!("plane pack {:.1} ms: {}", sink.last_pack().0, list.join(", "));
                }
            }
            break;
        }
        // A still world waits for the plane without packing again (bounded), as the app's
        // still-world poll does; one more pack takes it in.
        while ok && !no_sky_wait() && sink.light_pending() && !sink.wait_sky(Duration::from_millis(50)) && at.elapsed() <= sky_wait() {}
        let waited = at.elapsed();
        if (first.is_none() && waited > PACK_WAIT) || waited > sky_wait() {
            bail!(
                "the pack or its sky plane did not land in {:.0} s ({staged} packs staged, {refused} refused; light pending {}; last terrain {:?})",
                waited.as_secs_f64(),
                sink.light_pending(),
                sink.last_terrain_pack()
            );
        }
        std::thread::sleep(Duration::from_millis(5));
        copier.fill(&sim.world().view(), sim.flora().view(), sim.fauna().view(), snap);
    }
    sink.set_clock(sim.world().tick(), clock);
    let (ms, terrain) = first.unwrap_or((f64::NAN, TerrainPack::default()));
    Ok((ms, at.elapsed().as_secs_f64(), terrain))
}

/// `DIG_PROBE_PACK_ONLY`: time the packs alone (no sky-plane wait, no fresh renderer).
fn no_sky_wait() -> bool {
    std::env::var_os("DIG_PROBE_PACK_ONLY").is_some()
}

/// How long a pack may be refused, and how long the sky plane may take, before the probe
/// gives up.
const PACK_WAIT: Duration = Duration::from_secs(20);
/// `DIG_PROBE_SKY_S` overrides the sky plane's 180 s (a 512² whole bake is ~150–170 s alone).
fn sky_wait() -> Duration {
    Duration::from_secs(std::env::var("DIG_PROBE_SKY_S").ok().and_then(|v| v.parse().ok()).unwrap_or(180))
}

/// A fresh renderer staged until its sky plane is current: baked whole (SKY-BAKE-LOCAL keeps
/// only whole bakes for a terrain that comes back, never the live renderer's local re-bakes), so
/// it gets [`sky_wait`].
fn stage_live(sink: &mut VoxelGpuSink, sim: &Sim, clock: f64) -> Result<()> {
    sink.set_clock(sim.world().tick(), clock);
    let deadline = Instant::now() + sky_wait();
    loop {
        let ok = sink.stage_world(sim.world(), sim.flora(), sim.fauna());
        if ok && !sink.light_pending() {
            break;
        }
        if Instant::now() > deadline {
            bail!("the fresh renderer's pack and sky plane did not land in {} s", sky_wait().as_secs());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    sink.set_clock(sim.world().tick(), clock);
    Ok(())
}


fn note(log: &mut String, s: String) {
    eprintln!("{s}");
    log.push_str(&s);
    log.push('\n');
}

fn differing(a: &[u8], b: &[u8]) -> usize {
    a.chunks_exact(4).zip(b.chunks_exact(4)).filter(|(p, q)| p[..3] != q[..3]).count()
}

/// One frame submitted and waited for: the submit, and its submit-to-done ms and GPU ms.
fn frame(sink: &mut VoxelGpuSink, flight: &mut FreeFlight<u32>, view: &CoreView, look: CoreLook, size: (u32, u32), upload: bool) -> Result<(free_cam::FreeSubmit, f64, f64)> {
    let sub = sink.free_submit(flight, view, look, size, upload, 0)?;
    if !sub.submitted {
        bail!("the ring refused a frame with nothing in flight");
    }
    let (mut lat, mut gpu) = (f64::NAN, f64::NAN);
    sink.free_poll(flight, true, |_, _, t, ms| {
        lat = ms;
        gpu = t.map_or(f64::NAN, |t| t.frame());
    })?;
    Ok((sub, lat, gpu))
}

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 4 {
        bail!("dig_path_capture OUT CONFIG SAVE ARM(patch|whole) [W H]");
    }
    let out = PathBuf::from(&a[0]);
    let arm = a[3].as_str();
    let patch = match arm {
        "patch" => true,
        "whole" => false,
        _ => bail!("ARM is patch or whole"),
    };
    let size = match (a.get(4), a.get(5)) {
        (Some(w), Some(h)) => (w.parse()?, h.parse()?),
        _ => (1920u32, 1080u32),
    };
    let text = std::fs::read_to_string(&a[1]).with_context(|| a[1].clone())?;
    let mut cfg: VoxelConfig = toml::Value::Table(text.parse::<toml::Table>()?).try_into()?;
    cfg.figures.plants = cubarium::voxel::figure::PlantDraw::Models;
    // `DIG_PROBE_FADES_OFF=1`: plant cells a dig uncovers draw at once in both renderers
    // (`foliage_fade_s`, `plants.grow_s` 0). With them on, a live renderer shows them mid
    // grow-in (animation never pops) where a fresh one draws them settled, and the frozen
    // clock never lets them finish: the 24³ pit's 355 px on the wide world.
    if std::env::var_os("DIG_PROBE_FADES_OFF").is_some() {
        cfg.foliage_fade_s = 0.0;
        cfg.plants.grow_s = 0.0;
    }
    std::fs::create_dir_all(out.join("panels"))?;
    let mut log = String::new();
    let s = cubarium_voxel_sim::saved::load(Path::new(&a[2]), &[]).map_err(anyhow::Error::msg)?;
    let mut sim = Sim::new(s.world, s.flora, s.fauna, SimConfig::with_threads(8), None);
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &cfg.sim.world)?;
    let mut live = sink(&cfg, proj)?;
    live.set_terrain_patch(patch);
    let mut copier = SnapshotCopier::new(cfg.pack.pore_sweep);
    // `DIG_PROBE_DIG_PATH=1`: DIG-512's local stands and pore columns off (DIG-PATH's path).
    if std::env::var_os("DIG_PROBE_DIG_PATH").is_some() {
        live.set_stand_patch(false);
        copier.set_pore_local(false);
    }
    let mut snap = PackSnapshot::default();
    // The frame clock stays at the sim's tick (the sim is not stepped): a grow-in a dig
    // starts stays where it began, so `DIG_PROBE_FADES_OFF` is the comparison's arm.
    let clock = 0.0;
    let (_, sky0, _) = stage_snap(&mut live, &mut copier, &mut snap, &sim, clock)?;
    stage_snap(&mut live, &mut copier, &mut snap, &sim, clock)?;
    let p = live.params();
    let (w, h, d) = (p.width, p.height, p.depth);
    let hw = cubarium_gpu::wgpu_backend::ray_queries_allowed() && live.renderer_parts().0.ray_queries();
    note(&mut log, format!("arm {arm}; world {w}x{h}x{d}; picture {}x{}; device {}; hardware sun {hw}; first sky plane in {sky0:.1} s", size.0, size.1, live.renderer_parts().0.name));
    let mesh = free_cam::traced_four_samples();
    let ray = CoreLook { primary: Primary::Ray, ..mesh };
    let mut flight = FreeFlight::<u32>::default();
    // Warm: the core built, the hardware sun compiled and drawn (bounded).
    let warm_view = CoreCamera::framing([w as f32 * 0.5, 40.0, d as f32 * 0.5], 30.0, 40.0, free_cam::FOV_Y_DEG, 120.0, size).view(size);
    let t = Instant::now();
    for i in 0..600 {
        frame(&mut live, &mut flight, &warm_view, mesh, size, i == 0)?;
        frame(&mut live, &mut flight, &warm_view, ray, size, false)?;
        let traced = live.free_core_state().is_some_and(|s| s.0);
        if (!hw || traced) && i >= 3 {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    note(&mut log, format!("warm in {:.1} s; sun traced {:?}", t.elapsed().as_secs_f64(), live.free_core_state().map(|s| s.0)));
    let mut tsv = String::from(
        "arm\tworld\tdig\tside\tcells\tbricks\tpatched\tterrain_ms\tpack_ms\tsubmit_ms\ttiles\tterrain_change\tremesh_chunks\tremesh_mesh_ms\tremesh_upload_ms\tsteady_ms\tdig_ms\tdig_gpu_ms\tafter_ms\tsky_s\tuploaded_bytes\tsky_cells\tpx_mesh\tpx_ray\tpx_mesh_cut\tpx_ray_cut\n",
    );
    let n = SIDES.len() as u32;
    // `DIG_PROBE_SIDES=16,24`: only these pits (at their usual places).
    let only: Option<Vec<u32>> = std::env::var("DIG_PROBE_SIDES").ok().map(|v| v.split(',').filter_map(|s| s.parse().ok()).collect());
    for (k, &side) in SIDES.iter().enumerate() {
        if only.as_ref().is_some_and(|o| !o.contains(&side)) {
            continue;
        }
        let x0 = w * (2 * k as u32 + 1) / (2 * n);
        let z0 = (d / 2).saturating_sub(side / 2);
        let view = sim.world().view();
        let sy = (x0..x0 + side)
            .flat_map(|x| (z0..z0 + side).map(move |z| (x, z)))
            .filter_map(|(x, z)| view.surface_y(i64::from(x), z))
            .max()
            .context("no ground under the pit")?;
        let mut edits = Vec::new();
        for y in sy.saturating_sub(side - 1).max(1)..=sy {
            for z in z0..(z0 + side).min(d) {
                for x in x0..x0 + side {
                    let m = view.material_at(i64::from(x), y, z);
                    if m.is_solid() && m != Material::Bedrock {
                        edits.push(CellEdit { x: i64::from(x), y, z, material: Material::Air });
                    }
                }
            }
        }
        let focus = [x0 as f32 + side as f32 * 0.5, sy as f32, z0 as f32 + side as f32 * 0.5];
        let cam = CoreCamera::framing(focus, 30.0, 40.0, free_cam::FOV_Y_DEG, (side as f32 * 4.0).max(48.0), size);
        let uncut = cam.view(size);
        let cut = CoreView { slice: Some(sy as i32 - (side as i32 / 2)), ..uncut };
        // Steady frames before the dig; then the cut view twice, so its sky cells stand built
        // at this pit's slice (DIG-512: a cut first drawn after the dig builds whole, which is
        // why every dig read "0 partial").
        let mut steady = Vec::new();
        for _ in 0..3 {
            steady.push(frame(&mut live, &mut flight, &uncut, mesh, size, false)?.1);
        }
        frame(&mut live, &mut flight, &cut, mesh, size, false)?;
        let cut_steady = frame(&mut live, &mut flight, &cut, mesh, size, false)?.1;
        let cells = edits.len();
        // SKY-PLANES: image bytes the frames upload from the dig to the comparison (the dig's
        // bricks, roof, sky plane and whatever else moved).
        let up0 = live.renderer_parts().1.upload_totals().0;
        sim.world_mut().apply_batch(&edits);
        let (pack_ms, sky_s, tp) = stage_snap(&mut live, &mut copier, &mut snap, &sim, clock)?;
        let (sub, dig_ms, dig_gpu) = frame(&mut live, &mut flight, &uncut, mesh, size, true)?;
        let mut after = Vec::new();
        for _ in 0..3 {
            after.push(frame(&mut live, &mut flight, &uncut, mesh, size, false)?.1);
        }
        // The cut view after the dig: its sky cells recast under the dig's cones alone.
        let cut_dig = frame(&mut live, &mut flight, &cut, mesh, size, false)?.1;
        let cut_sky = live.free_core_state().map_or((0, 0), |s| s.1);
        // The picture after the dig, four ways, against a fresh renderer of the same world.
        let mut mine = Vec::new();
        for (i, (v, l)) in [(&uncut, mesh), (&uncut, ray), (&cut, mesh), (&cut, ray)].into_iter().enumerate() {
            // The first carries any pack staged since the dig frame (the sky plane's).
            mine.push(live.free_frame(v, l, size, i == 0)?.rgba);
        }
        let uploaded = live.renderer_parts().1.upload_totals().0 - up0;
        let views = [(&uncut, mesh), (&uncut, ray), (&cut, mesh), (&cut, ray)];
        let mut px = vec![usize::MAX; 4];
        if !no_sky_wait() && std::env::var_os("DIG_PROBE_NO_FRESH").is_none() {
            let mut fresh = sink(&cfg, proj)?;
            stage_live(&mut fresh, &sim, clock)?;
            stage_live(&mut fresh, &sim, clock)?;
            let diff = std::env::var_os("DIG_PROBE_DIFF").is_some();
            for (i, (v, l)) in views.into_iter().enumerate() {
                let want = fresh.free_frame(v, l, size, i == 0)?.rgba;
                px[i] = differing(&mine[i], &want);
                if px[i] > 0 && diff {
                    cubarium_gpu::target::write_png(&out.join("panels").join(format!("{arm}-dig{k}-{i}-fresh.png")), size.0, size.1, &want)?;
                    cubarium_gpu::target::write_png(&out.join("panels").join(format!("{arm}-dig{k}-{i}-live.png")), size.0, size.1, &mine[i])?;
                }
            }
        }
        let r = sub.remesh.unwrap_or_default();
        let med = |mut v: Vec<f64>| {
            v.sort_by(f64::total_cmp);
            v[v.len() / 2]
        };
        let (sm, am) = (med(steady), med(after));
        note(&mut log, format!(
            "dig {k} ({side}^3 pit at x {x0}, z {z0}, top {sy}): {cells} cells; terrain {} over {} bricks ({} cells changed) {:.2} ms; pack {pack_ms:.2} ms; sky plane in {sky_s:.1} s; uploaded {:.2} MB; submit {:.2} ms (tiles {:?}, terrain change {:?}, remesh {} chunks {:.2}+{:.2} ms); frames steady {sm:.2} / dig {dig_ms:.2} (GPU {dig_gpu:.2}) / after {am:.2} ms; cut frames steady {cut_steady:.2} / after the dig {cut_dig:.2} ms, sky cells cast {} ({} partial so far); px off vs fresh: mesh {}, ray {}, mesh cut {}, ray cut {}",
            if tp.patched { "patched" } else { "packed whole" }, tp.bricks, tp.cells, tp.ms, uploaded as f64 / 1e6, sub.wall_ms, sub.tiles, sub.terrain,
            r.chunks, r.mesh_ms, r.upload_ms, cut_sky.0, cut_sky.1, px[0], px[1], px[2], px[3]
        ));
        tsv.push_str(&format!(
            "{arm}\t{w}x{h}x{d}\t{k}\t{side}\t{cells}\t{}\t{}\t{:.3}\t{pack_ms:.3}\t{:.3}\t{}\t{}\t{}\t{:.3}\t{:.3}\t{sm:.3}\t{dig_ms:.3}\t{dig_gpu:.3}\t{am:.3}\t{sky_s:.2}\t{uploaded}\t{}\t{}\t{}\t{}\t{}\n",
            tp.bricks, tp.patched, tp.ms, sub.wall_ms, sub.tiles.map_or(-1, |t| t as i64), sub.terrain.0, r.chunks, r.mesh_ms, r.upload_ms, cut_sky.0, px[0], px[1], px[2], px[3]
        ));
        cubarium_gpu::target::write_png(&out.join("panels").join(format!("{arm}-dig{k}-mesh.png")), size.0, size.1, &mine[0])?;
        cubarium_gpu::target::write_png(&out.join("panels").join(format!("{arm}-dig{k}-mesh-cut.png")), size.0, size.1, &mine[2])?;
        std::fs::write(out.join(format!("{arm}.tsv")), &tsv)?;
        std::fs::write(out.join(format!("{arm}.txt")), &log)?;
    }
    live.free_drop(&mut flight)?;
    std::fs::write(out.join(format!("{arm}.tsv")), &tsv)?;
    std::fs::write(out.join(format!("{arm}.txt")), &log)?;
    Ok(())
}
