//! Retained-capacity audit, without allocator hooks or windows.
//! `mem_audit config=... width=512 height=128 depth=512 minutes=0.1 threads=4 gpu=on`
//! Run through labd and scripts/run-study.py; one process owns one world.
//!
//! `founding=picker` (the default) founds as the app's picker does: the terrain drawn with
//! its feasibility probe ([`draw_terrain`]), then [`found_terrain`] watched, each phase's
//! own resident peak printed as a `MEM` line. `founding=loop` is the unwatched [`found`].
use anyhow::{Context, Result, bail};
use cubarium::sink::gpu::voxel::hosted::free_cam;
use cubarium::sink::gpu::voxel::snapshot::{PackSnapshot, SnapshotCopier};
use cubarium::sink::gpu::voxel::{OffscreenOptions, SkyBake, VoxelGpuSink};
use cubarium::voxel::{load_config, params_of, project::Projection};
use cubarium_voxel::Material;
use cubarium_voxel::memory::{HeapBytes, Report};
use cubarium_voxel_fauna::Senses;
use cubarium_voxel_sim::found::{
    LayerConfig, PLACEMENT_TRIES, Seeds, TerrainFounding, draw_terrain, found, found_terrain,
};
use cubarium_voxel_sim::habitat::{FoundingPhase, FoundingWatch};
use cubarium_voxel_sim::{Sim, SimConfig};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Instant;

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

/// Each stage's own resident peak: at every mark the peak since the last one (VmHWM, then
/// reset through `/proc/self/clear_refs`), so a phase's transient shows as that phase's,
/// not as the process's running maximum. Where the reset is refused, peaks are cumulative
/// and the `MEM` lines say so.
struct Marks {
    started: Instant,
    stage: RefCell<String>,
    since: Cell<f64>,
    peak: Cell<usize>,
    resets: bool,
}

impl Marks {
    fn new(first: &str) -> Marks {
        let resets = std::fs::write("/proc/self/clear_refs", "5").is_ok();
        println!(
            "MEM_TABLE stage; seconds in stage; RSS at its end; peak RSS during it ({})",
            if resets {
                "VmHWM reset per stage"
            } else {
                "cumulative VmHWM: reset refused"
            }
        );
        Marks {
            started: Instant::now(),
            stage: RefCell::new(first.to_string()),
            since: Cell::new(0.0),
            peak: Cell::new(0),
            resets,
        }
    }

    /// End the current stage (its line printed) and begin `next`.
    fn next(&self, next: &str) {
        if *self.stage.borrow() == next {
            return;
        }
        let rss = status_bytes("VmRSS:").unwrap_or(0);
        let hwm = status_bytes("VmHWM:").unwrap_or(0);
        self.peak.set(self.peak.get().max(hwm));
        let now = self.started.elapsed().as_secs_f64();
        println!(
            "MEM\t{}\t{:.2}\t{rss}\t{hwm}",
            self.stage.borrow(),
            now - self.since.get()
        );
        if self.resets {
            let _ = std::fs::write("/proc/self/clear_refs", "5");
        }
        self.since.set(now);
        *self.stage.borrow_mut() = next.to_string();
    }

    /// The process's peak resident size so far, across resets.
    fn peak(&self) -> usize {
        self.peak.get().max(status_bytes("VmHWM:").unwrap_or(0))
    }
}

impl FoundingWatch for Marks {
    fn attempt(&self, k: usize, _of: usize, _placement_seed: u64) {
        self.next(&format!("placement_try_{}", k + 1));
    }
    fn progress(&self, phase: FoundingPhase, _ticks: u32) {
        self.next(phase.name());
    }
    fn accepting(&self) {
        self.next("acceptance");
    }
    fn judged(&self) {
        self.next("judged");
    }
}

/// What the world holds, for sizing sparse stores: air (open to the sky above the column's
/// top solid, or under it), air touching a solid face, the porous ground, and free water.
fn census(world: &cubarium_voxel::World) {
    let v = world.view();
    let c = v.config;
    let (w, h, d) = (c.width as usize, c.height as usize, c.depth as usize);
    let plane = w * d;
    let solid = |i: usize| v.material[i].is_solid();
    let mut top = vec![0usize; plane];
    for y in 0..h {
        for (col, t) in top.iter_mut().enumerate() {
            if solid(y * plane + col) {
                *t = y + 1;
            }
        }
    }
    let (mut air, mut sky_air, mut shell, mut wet) = (0usize, 0usize, 0usize, 0usize);
    let mut kinds = [0usize; 4];
    let mut wet_col = vec![0u32; plane];
    for y in 0..h {
        for z in 0..d {
            for x in 0..w {
                let col = z * w + x;
                let i = y * plane + col;
                kinds[v.material[i] as usize] += 1;
                if v.material[i] != Material::Air {
                    continue;
                }
                air += 1;
                if y >= top[col] {
                    sky_air += 1;
                }
                if v.free[i] > 0.0 {
                    wet += 1;
                    wet_col[col] += 1;
                }
                let xl = z * w + (x + w - 1) % w;
                let xr = z * w + (x + 1) % w;
                let touches = y == 0
                    || solid((y - 1) * plane + col)
                    || (y + 1 < h && solid((y + 1) * plane + col))
                    || solid(y * plane + xl)
                    || solid(y * plane + xr)
                    || (z > 0 && solid(y * plane + col - w))
                    || (z + 1 < d && solid(y * plane + col + w));
                if touches {
                    shell += 1;
                }
            }
        }
    }
    let wet_columns = wet_col.iter().filter(|&&n| n > 0).count();
    let deepest = wet_col.iter().copied().max().unwrap_or(0);
    println!(
        "CENSUS cells={} columns={plane} air={air} sky_air={sky_air} under_air={} shell_air={shell} \
         bedrock={} rock={} soil={} wet_cells={wet} wet_columns={wet_columns} deepest_wet_column={deepest}",
        c.cells(),
        air - sky_air,
        kinds[Material::Bedrock as usize],
        kinds[Material::Rock as usize],
        kinds[Material::Soil as usize],
    );
    let s = world.water_sleep_stats();
    println!(
        "WATER_SLEEP substeps={} wet_column_substeps={} asleep={}",
        s.substeps, s.wet, s.asleep
    );
}

/// Resident and swapped bytes of the pages under `[start, start + bytes)`, from
/// `/proc/self/pagemap` (present bit 63, swapped bit 62; readable without privilege, frame
/// numbers hidden). Addresses are numbers only.
fn resident(
    pagemap: &mut std::fs::File,
    start: usize,
    bytes: usize,
) -> std::io::Result<(usize, usize)> {
    use std::io::{Read, Seek, SeekFrom};
    const PAGE: usize = 4096;
    if bytes == 0 {
        return Ok((0, 0));
    }
    let (first, last) = (start / PAGE, (start + bytes - 1) / PAGE);
    pagemap.seek(SeekFrom::Start((first * 8) as u64))?;
    let mut buf = vec![0u8; (last - first + 1) * 8];
    pagemap.read_exact(&mut buf)?;
    let (mut present, mut swapped) = (0usize, 0usize);
    for entry in buf.chunks_exact(8) {
        let v = u64::from_le_bytes(entry.try_into().expect("8 bytes"));
        if (v >> 63) & 1 == 1 {
            present += 1;
        } else if (v >> 62) & 1 == 1 {
            swapped += 1;
        }
    }
    Ok((present * PAGE, swapped * PAGE))
}

/// Every big allocation's resident share (`RES` lines, by system after them): capacity is
/// what was asked for, resident is what the pages written since hold (zeroed allocations
/// are mapped lazily).
fn print_resident(report: &Report, phase: &str, rss: usize) {
    let Ok(mut pagemap) = std::fs::File::open("/proc/self/pagemap") else {
        println!("RESIDENT {phase}: /proc/self/pagemap unreadable");
        return;
    };
    let mut spans: Vec<_> = report.spans.iter().collect();
    spans.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
    println!("RESIDENT_TABLE {phase}: resident bytes; swapped bytes; capacity bytes; field");
    let (mut total, mut res, mut swap) = (0usize, 0usize, 0usize);
    let mut groups = BTreeMap::<String, (usize, usize)>::new();
    for (name, start, bytes) in spans {
        let (r, s) = resident(&mut pagemap, *start, *bytes).unwrap_or((0, 0));
        println!("RES\t{r}\t{s}\t{bytes}\t{name}");
        total += bytes;
        res += r;
        swap += s;
        let key = name.split('.').take(2).collect::<Vec<_>>().join(".");
        let g = groups.entry(key).or_default();
        g.0 += r;
        g.1 += bytes;
    }
    for (group, (r, bytes)) in groups {
        println!("RES_SYSTEM\t{r}\t{bytes}\t{group}");
    }
    println!(
        "RESIDENT_TOTAL {phase} spans_capacity={total} spans_resident={res} spans_swapped={swap} RSS={rss}"
    );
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
    print_resident(report, phase, rss);
    smaps(phase);
}

/// The process's resident pages by mapping (`/proc/self/smaps`): the brk heap, anonymous
/// maps (big allocations, thread arenas, driver memory), device maps, libraries. Separates
/// what the heap rows can see from what the GPU driver holds.
fn smaps(phase: &str) {
    let Ok(text) = std::fs::read_to_string("/proc/self/smaps") else {
        println!("SMAPS {phase}: unreadable");
        return;
    };
    let mut groups = BTreeMap::<String, (usize, usize, usize)>::new();
    let mut name = String::new();
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let first = parts.next().unwrap_or("");
        if first.contains('-') && first.chars().next().is_some_and(|c| c.is_ascii_hexdigit()) {
            let path = line.split_whitespace().nth(5).unwrap_or("");
            name = if path.is_empty() {
                "[anon]".to_string()
            } else if path.ends_with(".so") || path.contains(".so.") {
                "[libraries]".to_string()
            } else {
                path.to_string()
            };
            groups.entry(name.clone()).or_default().2 += 1;
        } else if let Some(kb) = line.strip_prefix("Rss:") {
            let kb: usize = kb.trim().trim_end_matches("kB").trim().parse().unwrap_or(0);
            groups.entry(name.clone()).or_default().0 += kb * 1024;
        } else if let Some(kb) = line.strip_prefix("Swap:") {
            let kb: usize = kb.trim().trim_end_matches("kB").trim().parse().unwrap_or(0);
            groups.entry(name.clone()).or_default().1 += kb * 1024;
        }
    }
    let mut rows: Vec<_> = groups
        .into_iter()
        .filter(|(_, (r, s, _))| r + s >= 1 << 20)
        .collect();
    rows.sort_by(|a, b| (b.1.0 + b.1.1).cmp(&(a.1.0 + a.1.1)));
    for (name, (rss, swap, maps)) in rows {
        println!("SMAPS\t{phase}\t{rss}\t{swap}\t{maps}\t{name}");
    }
}

/// **Where founding's transient goes**: the founding's own big steps again, one at a time on
/// the founded layers, each its own `MEM` stage (its peak over the RSS it started from).
fn probes(
    marks: &Marks,
    world: &cubarium_voxel::World,
    flora: &cubarium_voxel_flora::Flora,
    fauna: &cubarium_voxel_fauna::Fauna,
    layers: &LayerConfig,
    counts: [usize; cubarium_voxel_fauna::Founder::COUNT],
) {
    use cubarium_voxel_fauna::{Founder, RouteGraph};
    use cubarium_voxel_sim::habitat;
    let margin = fauna.config().founding.clearance_margin_m;
    marks.next("probe_idle");
    for founder in Founder::ALL {
        let phys = fauna.config().founder(founder);
        marks.next(&format!("probe_route_graph_{founder:?}"));
        let g = RouteGraph::for_founder(&world.view(), phys, margin);
        drop(g);
        marks.next(&format!("probe_route_map_{founder:?}"));
        let m = habitat::judged_route_map(&world.view(), phys, margin);
        drop(m);
    }
    marks.next("probe_support_sites");
    drop(habitat::support_sites(world));
    marks.next("probe_accept");
    drop(habitat::accept(world, flora, fauna, counts));
    marks.next("probe_reachability");
    let _ = habitat::reachability(world, flora, fauna);
    marks.next("probe_world_clone");
    let mut probe = world.clone();
    marks.next("probe_feasibility");
    drop(cubarium_voxel_sim::found::feasibility(
        &mut probe, layers, counts,
    ));
    marks.next("probe_drop");
    drop(probe);
    marks.next("probe_done");
}

/// What the device allocator holds (wgpu's Vulkan allocator report): every buffer and
/// texture the process made, by label, and the memory blocks they sit in. Driver-internal
/// memory (pipelines, descriptor pools, the swap chain) is outside it.
fn vram_report<T: cubarium::sink::gpu::voxel::SinkTarget>(sink: &VoxelGpuSink<T>) {
    let (gpu, _) = sink.renderer_parts();
    let Some(report) = gpu.device.generate_allocator_report() else {
        println!("VRAM allocator report unavailable on this backend");
        return;
    };
    let mut by = BTreeMap::<String, (u64, usize)>::new();
    for a in &report.allocations {
        let e = by.entry(a.name.clone()).or_default();
        e.0 += a.size;
        e.1 += 1;
    }
    let mut rows: Vec<_> = by.into_iter().collect();
    rows.sort_by(|a, b| b.1.0.cmp(&a.1.0).then_with(|| a.0.cmp(&b.0)));
    println!("VRAM_TABLE bytes; allocations; label");
    for (name, (bytes, n)) in rows {
        println!("VROW\t{bytes}\t{n}\t{name}");
    }
    println!(
        "VRAM allocated={} reserved={} blocks={} allocations={}",
        report.total_allocated_bytes,
        report.total_reserved_bytes,
        report.blocks.len(),
        report.allocations.len()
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
    let marks = Marks::new("start");
    let params = params_of(&cfg, &[])?;
    let layers = LayerConfig::new(&params, params.world.voxel_m);
    let counts = params.fauna.founder_counts();
    let picker = get("founding=").unwrap_or("picker") != "loop";
    let (world, mut flora, fauna, accepted, seed) = if picker {
        marks.next("terrain_draw");
        let asked = params.world.seed;
        let terrain = draw_terrain(
            &params.world,
            Some(asked),
            1,
            || asked,
            Some((&layers, counts)),
            &|| true,
        )
        .map_err(|e| anyhow::anyhow!("no terrain: {e:?}"))?;
        for warning in &terrain.warnings {
            eprintln!("terrain warning: {warning}");
        }
        marks.next("founding_start");
        match found_terrain(
            terrain.world,
            terrain.seed,
            &layers,
            counts,
            PLACEMENT_TRIES,
            &marks,
        ) {
            TerrainFounding::Founded(f) => (f.world, f.flora, f.fauna, true, f.seed),
            TerrainFounding::Refused(why) => bail!("every placement refused: {why:?}"),
            TerrainFounding::Rejected(why) => bail!("terrain rejected: {why}"),
            TerrainFounding::Cancelled => bail!("founding cancelled"),
        }
    } else {
        marks.next("found_loop");
        let made = found(
            &params.world,
            &layers,
            counts,
            Seeds::Asked(params.world.seed),
            false,
        );
        for warning in &made.warnings {
            eprintln!("founding warning: {warning}");
        }
        (made.world, made.flora, made.fauna, made.accepted, made.seed)
    };
    marks.next("after_founding");
    println!(
        "FOUNDED seconds={:.3} accepted={accepted} seed={seed} animals={} stands={} founding={}",
        start.elapsed().as_secs_f64(),
        fauna.animals().len(),
        flora.view().stands.len(),
        if picker { "picker" } else { "loop" }
    );
    census(&world);
    println!(
        "SAFE_CUT founding flora capacity bytes_released={}",
        flora.trim_capacity()
    );
    smaps("founded");
    if get("probes=").unwrap_or("off") == "on" {
        probes(&marks, &world, &flora, &fauna, &layers, counts);
    }
    marks.next("senses_and_sim");
    let mut senses = Senses::new();
    senses.settle(&world.view(), &flora.view());
    let mut sim = Sim::new(
        world,
        flora,
        fauna,
        SimConfig::with_threads(threads),
        Some(senses),
    );
    marks.next("ticks");
    for _ in 0..ticks {
        sim.step();
    }
    marks.next("report");
    let cells = sim.world().config().cells();
    let rss = status_bytes("VmRSS:")?;
    let peak = marks.peak();
    let mut report = Report::default();
    sim.heap_bytes(&mut report, "sim");
    print_report(&report, cells, "sim", rss, peak);
    drop(report);

    if get("gpu=").unwrap_or("on") == "on" {
        marks.next("renderer_build");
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
        marks.next("first_pack");
        if !sink.stage_snapshot(&mut snapshots[0]) {
            bail!("initial headless pack refused");
        }
        marks.next("first_frame");
        if get("core=").unwrap_or("on") == "on" {
            use cubarium_gpu::wgpu_backend::render_core::CoreCamera;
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
            // The app's path (`free_frame`): an upload-only walk frame carries the pack into
            // the volume and retires, then the render core is built over it and drawn. The
            // core alone (`render_core`) needs a frame already finished.
            let _ = sink.free_frame(&camera.view(size), free_cam::app_look(), size, true)?;
        }
        marks.next("renderer_report");
        let rss = status_bytes("VmRSS:")?;
        let peak = marks.peak();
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
        vram_report(&sink);
        println!(
            "RENDERER headless lit pack; sky planes allocated, sky bake disabled; one app-look free-camera frame at 320x180 unless core=off; no loaded model assets, save encoder or in-flight save clone; opaque device/driver allocations excluded from capacity sum."
        );
    }
    println!(
        "DENSE renderer bytes/voxel: Mirror.free=8 Delta.master=4 roof_materials=1 roof=1 light.sky=1 keyed=.125 dirty_bits=.125 animal.pose=1 lit_stand.owner=4 stand.grid={} animal.grid={}",
        std::mem::size_of::<cubarium::voxel::stand::Part>(),
        std::mem::size_of::<cubarium::voxel::animal::AnimalPart>()
    );
    println!(
        "DENSE fauna: OpenAir.open=1 bit/voxel when populated; LiveGrid.cells=1/voxel mask=1/column; scent value+emit+next=56/node; detritus each value+emit+prime+seen=28/face, 3 fields sharing connectivity. All other soil/route/flora vectors are sparse/per-face/per-column, with measured capacities in ROWs."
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
