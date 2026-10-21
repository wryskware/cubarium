//! Retained-capacity audit, without allocator hooks or windows.
//! `mem_audit config=... width=512 height=128 depth=512 minutes=0.1 threads=4 gpu=on`
//! Run through labd and scripts/run-study.py; one process owns one world.
use anyhow::{Context, Result, bail};
use cubarium::sink::gpu::voxel::snapshot::{PackSnapshot, SnapshotCopier};
use cubarium::sink::gpu::voxel::{OffscreenOptions, SkyBake, VoxelGpuSink};
use cubarium::voxel::{load_config, params_of, project::Projection};
use cubarium_voxel::memory::{HeapBytes, Report};
use cubarium_voxel_fauna::Senses;
use cubarium_voxel_sim::found::{LayerConfig, Seeds, found};
use cubarium_voxel_sim::{Sim, SimConfig};
use std::collections::BTreeMap;
use std::path::Path;

fn status_bytes(key: &str) -> Result<usize> {
    let text = std::fs::read_to_string("/proc/self/status")?;
    let kb = text
        .lines()
        .find_map(|line| line.strip_prefix(key))
        .context("missing process memory status")?
        .split_whitespace()
        .next()
        .context("empty process memory status")?
        .parse::<usize>()?;
    Ok(kb * 1024)
}

fn print_report(report: &Report, cells: usize, phase: &str, rss: usize, peak: usize) {
    let mut rows: Vec<_> = report.rows.iter().collect();
    rows.sort_by(|a, b| b.1.allocated.cmp(&a.1.allocated).then_with(|| a.0.cmp(b.0)));
    println!(
        "TABLE {phase}: capacity bytes; used bytes; slack bytes; observed bytes/world-cell; field"
    );
    for (name, usage) in rows {
        println!(
            "ROW\t{}\t{}\t{}\t{:.6}\t{name}",
            usage.allocated,
            usage.used,
            usage.allocated.saturating_sub(usage.used),
            usage.allocated as f64 / cells as f64
        );
    }
    let mut groups = BTreeMap::<String, usize>::new();
    for (name, usage) in &report.rows {
        let key = name.split('.').take(2).collect::<Vec<_>>().join(".");
        *groups.entry(key).or_default() += usage.allocated;
    }
    for (group, bytes) in groups {
        println!("SYSTEM\t{bytes}\t{group}");
    }
    println!(
        "TOTAL {phase} accounted={} RSS={} VmHWM={} unaccounted_signed={}",
        report.total(),
        rss,
        peak,
        rss as i128 - report.total() as i128
    );
    println!(
        "NOTE capacities are allocations, not resident pages; map/ECS payloads are lower bounds; allocator, stacks, executable, schedules, driver and opaque controller heaps remain in the residual."
    );
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let get = |k: &str| args.iter().find_map(|a| a.strip_prefix(k));
    let num =
        |k: &str, d: u64| -> Result<u64> { Ok(get(k).map(str::parse).transpose()?.unwrap_or(d)) };
    let file = get("config=").unwrap_or("config/desktop/terrarium-wide.toml");
    let mut cfg = load_config(Path::new(file))?;
    cfg.sim.world.width = u32::try_from(num("width=", cfg.sim.world.width as u64)?)?;
    cfg.sim.world.height = u32::try_from(num("height=", cfg.sim.world.height as u64)?)?;
    cfg.sim.world.depth = u32::try_from(num("depth=", cfg.sim.world.depth as u64)?)?;
    cfg.sim.world.seed = num("seed=", 1)?;
    let threads = usize::try_from(num("threads=", 4)?)?.max(1);
    let minutes = get("minutes=").unwrap_or("0.1").parse::<f64>()?;
    if !minutes.is_finite() || minutes < 0.0 {
        bail!("minutes must be finite and nonnegative");
    }
    let ticks = (minutes * 60.0 / cubarium_voxel::DT).ceil() as u64;
    cubarium_voxel_sim::prepare_compute_pool(threads);
    cubarium_voxel::water::prepare_pool(threads);
    println!(
        "AUDIT {}x{}x{} seed={} minutes={minutes} ticks={ticks} threads={threads} config={file}",
        cfg.sim.world.width, cfg.sim.world.height, cfg.sim.world.depth, cfg.sim.world.seed
    );
    let start = std::time::Instant::now();
    let params = params_of(&cfg, &[])?;
    let mut made = found(
        &params.world,
        &LayerConfig::new(&params, params.world.voxel_m),
        params.fauna.founder_counts(),
        Seeds::Asked(params.world.seed),
        false,
    );
    println!(
        "FOUNDED seconds={:.3} accepted={} seed={} animals={} stands={}",
        start.elapsed().as_secs_f64(),
        made.accepted,
        made.seed,
        made.fauna.animals().len(),
        made.flora.view().stands.len()
    );
    for warning in &made.warnings {
        eprintln!("founding warning: {warning}");
    }
    println!(
        "SAFE_CUT founding flora capacity bytes_released={}",
        made.flora.trim_capacity()
    );
    let mut senses = Senses::new();
    senses.settle(&made.world.view(), &made.flora.view());
    let mut sim = Sim::new(
        made.world,
        made.flora,
        made.fauna,
        SimConfig::with_threads(threads),
        Some(senses),
    );
    for _ in 0..ticks {
        sim.step();
    }
    let cells = sim.world().config().cells();
    let rss = status_bytes("VmRSS:")?;
    let peak = status_bytes("VmHWM:")?;
    let mut report = Report::default();
    sim.heap_bytes(&mut report, "sim");
    print_report(&report, cells, "sim", rss, peak);
    drop(report);

    if get("gpu=").unwrap_or("on") == "on" {
        let (world, flora, fauna) = sim.layers();
        let mut copier = SnapshotCopier::new(16);
        let mut snapshots = [PackSnapshot::default(), PackSnapshot::default()];
        for snapshot in &mut snapshots {
            copier.fill(&world.view(), flora.view(), fauna.view(), snapshot);
        }
        let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, 0, &cfg.sim.world)?;
        let mut sink = VoxelGpuSink::offscreen_with(
            &cfg,
            proj,
            None,
            OffscreenOptions {
                sky: SkyBake::Never,
                ..Default::default()
            },
        )?;
        if !sink.stage_snapshot(&mut snapshots[0]) {
            bail!("initial headless pack refused");
        }
        if get("core=").unwrap_or("on") == "on" {
            use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreLook};
            let size = (320, 180);
            let camera = CoreCamera::framing(
                [
                    cfg.sim.world.width as f32 * 0.5,
                    cfg.sim.world.height as f32 * 0.5,
                    cfg.sim.world.depth as f32 * 0.5,
                ],
                0.0,
                30.0,
                45.0,
                cfg.sim.world.width as f32,
                size,
            );
            let _ = sink.render_core(&camera.view(size), CoreLook::default(), size, None)?;
        }
        let rss = status_bytes("VmRSS:")?;
        let peak = status_bytes("VmHWM:")?;
        let mut report = Report::default();
        sim.heap_bytes(&mut report, "sim");
        copier.heap_bytes(&mut report, "snapshots.copier");
        for (i, snapshot) in snapshots.iter().enumerate() {
            snapshot.heap_bytes(&mut report, &format!("snapshots.buffer{i}"));
        }
        sink.heap_bytes(&mut report, "renderer");
        print_report(&report, cells, "sim+renderer", rss, peak);
        println!(
            "MAPPED_UPLOAD device allocation bytes={} (excluded from heap sum; mappings may contribute to RSS)",
            sink.mapped_upload_bytes()
        );
        println!(
            "DEVICE_STORAGE lower_bound_bytes={} (base textures/buffers only, not measured VRAM residency)",
            sink.device_storage_lower_bound()
        );
        println!(
            "RENDERER headless lit pack; sky planes allocated, sky bake disabled; free-camera core rendered at 320x180 unless core=off; no loaded model assets, save encoder or in-flight save clone; opaque device/driver allocations excluded from capacity sum."
        );
    }
    println!(
        "DENSE renderer bytes/voxel: Mirror.free=8 Delta.master=4 roof_materials=1 roof=1 light.sky=1 keyed=.125 dirty_bits=.125 animal.pose=1 lit_stand.owner=4 stand.grid={} animal.grid={}",
        std::mem::size_of::<cubarium::voxel::stand::Part>(),
        std::mem::size_of::<cubarium::voxel::animal::AnimalPart>()
    );
    println!(
        "DENSE fauna: OpenAir.comp=4/voxel when populated; LiveGrid.cells=1/voxel mask=1/column; scent value+emit+next=56/node; detritus each value+emit+prime+seen=28/face, 3 fields sharing connectivity. All other soil/route/flora vectors are sparse/per-face/per-column, with measured capacities in ROWs."
    );
    println!(
        "DENSE per voxel per world: material={} free=f64:8 wet.slot=u32:4 lazy_sky=atomic_u64:8; flora.drink.cell=[f64;2]:16 touched=bit:0.125. Inspect both live and lagged world rows for duplication.",
        std::mem::size_of::<cubarium_voxel::Material>()
    );
    println!(
        "EXTRAPOLATE fixed height=128: each 1 byte/voxel costs 32 MiB at 512², 72 MiB at 768², 128 MiB at 1024²; each 1 byte/column costs 0.25/0.5625/1 MiB. Sparse rows require density assumptions; observed bytes/cell are printed, not promised scaling."
    );
    println!("FINISHED seconds={:.3}", start.elapsed().as_secs_f64());
    Ok(())
}
