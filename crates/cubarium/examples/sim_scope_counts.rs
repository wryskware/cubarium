//! SIM-SCOPE counting probe: how many things each phase of a World 5 tick works over.
//!
//! Loads an app save the way the app does (as `gpu_water_probe`), with the water on the CPU, and
//! prints **counts**: wet cells and columns, the sleeping columns' books per substep, stands,
//! ground entries, animals by lineage and how many decide each tick, the profile's work counts,
//! the per-rule books (calls, takes, share of time), and the process's CPU time per tick. Its
//! wall times are from whatever machine ran it: read the counts and the shares, not the
//! milliseconds.
//!
//! ```text
//! sim_scope_counts save=DIR [threads=8] [warm=40] [ticks=80] [serial=0] [rain=dry|steady] [save_out=DIR] [slice_work=1]
//!     [oracle=1] [force_written=1] [set=KNOB=VALUE ...] [slices=N] [schedule=1]
//! ```
//! `slices=N` sets the loaded plant layer's `plant_slices` (a save keeps the count its config
//! names). `schedule=1` prints, per counted tick, the periodic work it carried: the stands of
//! the plant slice it stepped, the water map's faces re-read and distances searched again, and
//! the cue fields updated.
//! `oracle=1` turns the patch oracles on for the whole run (each patched structure checked
//! against its rebuild where it is patched; slow) and prints their checks and disagreements at
//! the end.
//! `serial=N` adds N ticks on one thread after the counted window (a tick's whole work on one
//! thread, phase by phase). `slice_work=1` prints ground and seed membership work per tick.
//! `save_out=DIR` writes the whole world there after the counted window (before `bio` and
//! `serial`), for comparing two builds' worlds file by file.
//! `verify_water=1 save_out=DIR` runs the four dry/downpour and active/plane cases
//! sequentially at one thread count. Each reloads the fixture and writes its own files.
//! `force_plane=1` walks the whole plane in the CPU water passes.
//! `force_written=1` checks every sleeping column against its stored fills.

#![recursion_limit = "256"]

mod bench_knobs;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Instant;

use anyhow::Result;
use cubarium_session::{SimParams, create, prepare_loaded};
use cubarium_voxel::profile::{self, Count, Phase};
use cubarium_voxel::weather::RainMode;
use cubarium_voxel::{Command, WaterBackend};
use cubarium_voxel_fauna::State;
use cubarium_voxel_sim::Sim;

fn arg(args: &[String], key: &str) -> Option<String> {
    args.iter().find_map(|a| a.strip_prefix(&format!("{key}=")).map(str::to_string))
}

/// The process's CPU time so far (user + system, every thread), ms.
/// Read from `/proc/self/stat` (fields 14 and 15, in 10 ms clock ticks): sums over many ticks
/// are good to a fraction of a percent, one tick's alone is not.
fn cpu_ms() -> f64 {
    let Ok(stat) = std::fs::read_to_string("/proc/self/stat") else {
        return 0.0;
    };
    // The command name (field 2) may hold spaces: fields count from after its closing bracket.
    let rest = stat.rsplit_once(") ").map_or("", |(_, r)| r);
    let mut f = rest.split_ascii_whitespace().skip(11);
    let ticks: f64 = f.next().and_then(|v| v.parse().ok()).unwrap_or(0.0) + f.next().and_then(|v| v.parse().ok()).unwrap_or(0.0);
    ticks * 10.0
}

fn dry(sim: &mut Sim) {
    let world = sim.world_mut();
    if world.weather().mode() != RainMode::Clear {
        world.force_rain(RainMode::Clear);
    }
}

fn rain(sim: &mut Sim) {
    let world = sim.world_mut();
    if world.weather().mode() != RainMode::Clear {
        return;
    }
    if world.config().closed_water_budget && world.atmosphere_m3() < 50.0 {
        world.apply(Command::AddAtmosphere { volume_m3: 500.0 });
    }
    world.force_rain(RainMode::Downpour);
}

fn water_counts(sim: &Sim) {
    let w = sim.world();
    let c = w.config();
    let plane = c.width as usize * c.depth as usize;
    let mut cells = Vec::new();
    w.view().wet_cells(&mut cells);
    let mut per_col = vec![0u32; plane];
    for &i in &cells {
        per_col[i % plane] += 1;
    }
    let wet_cols = per_col.iter().filter(|&&n| n > 0).count();
    let (mut one, mut few, mut deep) = (0, 0, 0);
    for &n in &per_col {
        match n {
            0 => {}
            1 => one += 1,
            2..=4 => few += 1,
            _ => deep += 1,
        }
    }
    // Columns that hold water or touch one that does: what a rule over "active" columns visits.
    let mut near = vec![false; plane];
    let (wd, dp) = (c.width as usize, c.depth as usize);
    for col in 0..plane {
        if per_col[col] == 0 {
            continue;
        }
        let (x, z) = (col % wd, col / wd);
        near[col] = true;
        near[z * wd + (x + 1) % wd] = true;
        near[z * wd + (x + wd - 1) % wd] = true;
        near[((z + 1) % dp) * wd + x] = true;
        near[((z + dp - 1) % dp) * wd + x] = true;
    }
    let near_cols = near.iter().filter(|&&b| b).count();
    println!(
        "water: columns {plane}  wet cells {}  wet columns {wet_cols} ({:.1} % of the plane)  wet or beside wet {near_cols} ({:.1} %)",
        cells.len(),
        100.0 * wet_cols as f64 / plane as f64,
        100.0 * near_cols as f64 / plane as f64
    );
    println!("water: wet columns holding 1 cell {one}, 2-4 cells {few}, 5 or more {deep}");
    println!(
        "water: substeps a tick {}  slow water every {}  sleep on {}  pipes on {}",
        c.water_substeps, c.slow_water_every, c.water_sleep.enabled, c.pipes.enabled
    );
}

/// The awake wet columns by depth of water and by their fastest pipe face: whether the columns
/// the exchange works every substep carry a stream or only simmer.
fn awake_classes(sim: &Sim) {
    let w = sim.world();
    let c = w.config();
    let (wd, dp) = (c.width as usize, c.depth as usize);
    let plane = wd * dp;
    let view = w.view();
    let mut cells = Vec::new();
    view.wet_cells(&mut cells);
    let mut depth = vec![0.0f64; plane];
    let mut under_roof = vec![false; plane];
    let (qx, qz, sky) = w.pipe_faces();
    if qx.len() != plane || qz.len() != plane || sky.len() != plane {
        println!("awake: pipe or sky planes unavailable before the first water step");
        return;
    }
    for &i in &cells {
        let (y, col) = (i / plane, i % plane);
        let (x, z) = (col % wd, col / wd);
        depth[col] += view.free_at(x as i64, y as u32, z as u32);
        if (y as u32) < sky[col] {
            under_roof[col] = true;
        }
    }
    // Each sky-open wet column's surface (its top wet cell's row plus its fill), and the largest
    // difference to a wet neighbour's: the head the still-face rule compares with its tolerance.
    let mut top = vec![(0usize, 0.0f64); plane];
    for &i in &cells {
        let (y, col) = (i / plane, i % plane);
        if (y as u32) >= sky[col] {
            let (x, z) = (col % wd, col / wd);
            top[col] = (y, y as f64 + view.free_at(x as i64, y as u32, z as u32));
        }
    }
    const HEADS: [(&str, f64); 6] = [("under 1e-4", 1e-4), ("1e-4..3e-4", 3e-4), ("3e-4..1e-3", 1e-3), ("1e-3..1e-2", 1e-2), ("1e-2..1e-1", 1e-1), ("over 0.1", f64::MAX)];
    for asleep in [false, true] {
        let mut hist = [0u32; 6];
        let mut alone = 0u32;
        for col in 0..plane {
            if top[col].1 <= 0.0 || w.water_column_asleep(col) != asleep {
                continue;
            }
            let (x, z) = (col % wd, col / wd);
            let nb = [z * wd + (x + 1) % wd, z * wd + (x + wd - 1) % wd, ((z + 1) % dp) * wd + x, ((z + dp - 1) % dp) * wd + x];
            let mut d = -1.0f64;
            for n in nb {
                if top[n].1 > 0.0 {
                    // Each side clamped to the face's sill, as the pipes see it.
                    let sill = sky[col].max(sky[n]) as f64;
                    d = d.max((top[col].1.max(sill) - top[n].1.max(sill)).abs());
                }
            }
            if d < 0.0 {
                alone += 1;
            } else {
                hist[HEADS.iter().position(|h| d < h.1).unwrap_or(5)] += 1;
            }
        }
        println!(
            "{} sky-open wet columns by largest surface difference to a wet neighbour, cells (still tolerance {:e}): {}  no wet neighbour {alone}",
            if asleep { "asleep" } else { "awake" },
            c.water_sleep.still_head_cells,
            HEADS.iter().zip(hist).map(|(h, n)| format!("{} {n}", h.0)).collect::<Vec<_>>().join(", ")
        );
    }
    const DEPTHS: [(&str, f64); 5] = [("under 2 mm", 0.002), ("2-4 mm", 0.004), ("4 mm-2 cm", 0.02), ("2 cm-1 cell", 0.125), ("over 1 cell", f64::MAX)];
    const SPEEDS: [(&str, f64); 5] = [("no flow", 0.0), ("under 1 mm/s", 1e-3), ("1-10 mm/s", 1e-2), ("1-10 cm/s", 1e-1), ("over 10 cm/s", f64::MAX)];
    for asleep in [false, true] {
        let mut table = [[0u32; 5]; 5];
        let (mut n, mut roofed) = (0u32, 0u32);
        for col in 0..plane {
            if depth[col] <= 0.0 || w.water_column_asleep(col) != asleep {
                continue;
            }
            n += 1;
            roofed += u32::from(under_roof[col]);
            let (x, z) = (col % wd, col / wd);
            let west = z * wd + (x + wd - 1) % wd;
            let south = ((z + dp - 1) % dp) * wd + x;
            let q = qx[col].abs().max(qx[west].abs()).max(qz[col].abs()).max(qz[south].abs());
            let h = depth[col] * c.voxel_m;
            let u = if q == 0.0 { 0.0 } else { q / h.max(1e-9) };
            let di = DEPTHS.iter().position(|d| h < d.1).unwrap_or(4);
            let si = if u == 0.0 { 0 } else { SPEEDS.iter().skip(1).position(|s| u < s.1).map_or(4, |k| k + 1) };
            table[di][si] += 1;
        }
        println!("{} wet columns: {n} (holding water under a roof: {roofed}); rows depth of water, columns fastest face", if asleep { "asleep" } else { "awake" });
        println!("  {:<14}{}", "", SPEEDS.iter().map(|s| format!("{:>14}", s.0)).collect::<String>());
        for (di, d) in DEPTHS.iter().enumerate() {
            println!("  {:<14}{}", d.0, table[di].iter().map(|v| format!("{v:>14}")).collect::<String>());
        }
    }
}

fn plant_counts(sim: &Sim) {
    let fv = sim.flora().view();
    let mut by: BTreeMap<String, usize> = BTreeMap::new();
    for s in fv.stands {
        *by.entry(format!("{:?}", s.species)).or_default() += 1;
    }
    let lit = fv.stands.iter().filter(|s| s.nectar > 0.0 || (format!("{:?}", s.species) == "Glowcap" && s.foliage > 0.0)).count();
    println!("plants: stands {}  ground entries {}  burrs {}  stands that are a beacon (nectar or glowcap caps) {lit}", fv.stands.len(), fv.ground.len(), fv.burrs.len());
    println!("plants: stands by species {by:?}");
    let c = sim.flora().config();
    println!("plants: step_every {} ticks, plant_slices {}", c.step_every, c.plant_slices);
}

/// Per lineage: bodies, asleep, riding, the decision period in ticks, and how many are due a
/// decision on the tick about to run.
fn animal_counts(sim: &Sim, due_sum: &mut BTreeMap<String, u64>, print: bool) -> usize {
    let animals = sim.fauna().animals();
    let mut rows: BTreeMap<String, [u64; 5]> = BTreeMap::new();
    let mut due_all = 0;
    for a in animals {
        let Some(f) = a.founder else {
            rows.entry("(no lineage)".into()).or_default()[0] += 1;
            continue;
        };
        let cadence = f.manifest().cadence_ticks();
        let name = format!("{f:?}").replace("Chorister", "Veilhound");
        let r = rows.entry(name.clone()).or_default();
        r[0] += 1;
        r[1] += u64::from(a.state == State::Asleep);
        r[2] += u64::from(a.attached.is_some());
        r[3] = cadence;
        let due = a.state != State::Asleep && a.attached.is_none() && a.age_ticks % cadence == 0;
        r[4] += u64::from(due);
        if due {
            due_all += 1;
            *due_sum.entry(name).or_default() += 1;
        }
    }
    if print {
        println!("animals: bodies {}", animals.len());
        for (name, r) in &rows {
            println!(
                "animals: {name:<14} bodies {:>5}  asleep {:>5}  riding {:>4}  decides every {:>2} ticks  due now {:>4}",
                r[0], r[1], r[2], r[3], r[4]
            );
        }
    }
    due_all
}

fn window(sim: &mut Sim, ticks: u64, raining: bool, label: &str, slice_work: bool, schedule: bool) {
    profile::reset();
    let mut act = cubarium_voxel_fauna::act_profile::Window::default();
    let s0 = sim.world().water_sleep_stats();
    let before = sim.world().water_sleep_work().visits;
    let mut max_reads = [0; 4];
    let mut due_sum: BTreeMap<String, u64> = BTreeMap::new();
    let (mut wall, mut cpu) = ([0.0f64; 2], [0.0f64; 2]);
    let mut n = [0u64; 2];
    let mut due_total = 0usize;
    // Per step of the 20-tick second (the world's tick at the step's start, mod 20): the
    // quickest tick seen, which on a loaded machine is the one least disturbed.
    let mut by_step = [f64::MAX; 20];
    // The same per phase and per spot timer: each step's quickest reading, so that the
    // periodic work shows on the step that carries it.
    let mut phase_step: Vec<[f64; 20]> = vec![[f64::MAX; 20]; Phase::ALL.len()];
    let mut spot_step: BTreeMap<&'static str, [f64; 20]> = BTreeMap::new();
    let mut seen_step = [0u32; 20];
    let mut rule_step: BTreeMap<&'static str, [f64; 20]> = BTreeMap::new();
    // The decisions due by step of the second, summed, and by lineage on each step mod 5.
    let mut due_step = [0u64; 20];
    let mut due_mod5: BTreeMap<String, [u64; 5]> = BTreeMap::new();
    for _ in 0..ticks {
        if raining { rain(sim) } else { dry(sim) }
        let parity = (sim.world().tick() % 2) as usize;
        let step = (sim.world().tick() % 20) as usize;
        let mut due_now: BTreeMap<String, u64> = BTreeMap::new();
        let due_here = animal_counts(sim, &mut due_now, false);
        due_total += due_here;
        due_step[step] += due_here as u64;
        for (k, v) in due_now {
            due_mod5.entry(k.clone()).or_insert([0; 5])[step % 5] += v;
            *due_sum.entry(k).or_insert(0) += v;
        }
        let ru0: BTreeMap<&'static str, u64> = profile::rules::Rule::ALL.iter().map(|&r| (r.name(), profile::rules::read(r)[0])).collect();
        let ph0: Vec<u64> = Phase::ALL.iter().map(|&ph| profile::nanos(ph)).collect();
        let sp0: BTreeMap<&'static str, u64> = profile::spot::read().into_iter().map(|(name, ns, _)| (name, ns)).collect();
        let membership = || [Count::ActGroundProbes, Count::ActGroundRuns, Count::ActGroundEntries,
            Count::SeedSitesDue, Count::SeedSitesRefiled].map(profile::count);
        let previous = slice_work.then(membership);
        let carried = || [Count::SliceStands, Count::WaterMapFaces, Count::WaterMapSearched, Count::CueFieldUpdates].map(profile::count);
        let carried0 = carried();
        let at = sim.world().tick();
        let (t, c) = (Instant::now(), cpu_ms());
        sim.step();
        if schedule {
            let now = carried();
            let [stands, faces, searched, fields] = std::array::from_fn(|i| now[i] - carried0[i]);
            println!("schedule at tick {at} (mod 40: {}): slice stands {stands}, water map faces read {faces}, distances searched {searched}, cue fields updated {fields}", at % 40);
        }
        for (max, reads) in max_reads.iter_mut().zip(sim.world().water_sleep_work().fill_reads) {
            *max = (*max).max(reads);
        }
        by_step[step] = by_step[step].min(t.elapsed().as_secs_f64() * 1e3);
        if let Some(previous) = previous {
            let now = membership();
            let [probes, runs, entries, due, refiled] = std::array::from_fn(|i| now[i] - previous[i]);
            println!("plant work at tick {}: ground probes {probes}, runs {runs}, entries {entries}, seed sites due {due}, refiled {refiled}", sim.world().tick());
        }
        for (k, &ph) in Phase::ALL.iter().enumerate() {
            let ms = (profile::nanos(ph) - ph0[k]) as f64 / 1e6;
            phase_step[k][step] = phase_step[k][step].min(ms);
        }
        for (name, ns, _) in profile::spot::read() {
            let ms = (ns - sp0.get(name).copied().unwrap_or(0)) as f64 / 1e6;
            let row = spot_step.entry(name).or_insert([f64::MAX; 20]);
            // A spot first seen now read nothing on the steps before it.
            if seen_step[step] > 0 && row[step] == f64::MAX {
                row[step] = 0.0;
            }
            row[step] = row[step].min(ms);
        }
        for &r in profile::rules::Rule::ALL.iter() {
            let ms = (profile::rules::read(r)[0] - ru0[r.name()]) as f64 / 1e6;
            let row = rule_step.entry(r.name()).or_insert([f64::MAX; 20]);
            row[step] = row[step].min(ms);
        }
        seen_step[step] += 1;
        wall[parity] += t.elapsed().as_secs_f64() * 1e3;
        cpu[parity] += cpu_ms() - c;
        n[parity] += 1;
    }
    let s1 = sim.world().water_sleep_stats();
    // The act's stages, on stderr as `fauna-act:` lines (per tick).
    act.report(0, ticks);
    let t = ticks as f64;
    println!("\n== {label}: {ticks} ticks, threads {} ==", sim.config().threads);
    for p in 0..2 {
        if n[p] > 0 {
            println!(
                "tick parity {p}: n {}  wall {:.1} ms/tick (this machine, loaded)  process CPU {:.1} ms/tick",
                n[p],
                wall[p] / n[p] as f64,
                cpu[p] / n[p] as f64
            );
        }
    }
    println!(
        "all ticks: wall {:.1} ms/tick  process CPU {:.1} ms/tick",
        (wall[0] + wall[1]) / t,
        (cpu[0] + cpu[1]) / t
    );
    println!("quickest tick by step of the second (tick mod 20), ms: {}", by_step.iter().enumerate().filter(|(_, v)| **v < f64::MAX).map(|(k, v)| format!("{k}:{v:.0}")).collect::<Vec<_>>().join(" "));
    println!("-- by step of the second: each step's quickest reading, the phases and spots of 1.5 ms and over");
    for step in 0..20 {
        if seen_step[step] == 0 {
            continue;
        }
        let mut parts: Vec<(f64, String)> = Vec::new();
        for (k, &ph) in Phase::ALL.iter().enumerate() {
            let v = phase_step[k][step];
            if v < f64::MAX && v >= 1.5 {
                parts.push((v, format!("{ph:?} {v:.1}")));
            }
        }
        for (name, row) in &spot_step {
            let v = row[step];
            if v < f64::MAX && v >= 1.5 {
                parts.push((v, format!("{name} {v:.1}")));
            }
        }
        parts.sort_by(|a, b| b.0.total_cmp(&a.0));
        println!("step {step:>2}: tick {:.0} ms | {}", by_step[step], parts.iter().map(|p| p.1.as_str()).collect::<Vec<_>>().join(", "));
        let mut rules: Vec<(f64, &str)> = rule_step.iter().map(|(name, row)| (row[step], *name)).filter(|(v, _)| *v < f64::MAX && *v >= 0.5).collect();
        rules.sort_by(|a, b| b.0.total_cmp(&a.0));
        println!("step {step:>2} rules (0.5 ms and over, summed over workers), decisions due {:.0}: {}", due_step[step] as f64 / f64::from(seen_step[step]), rules.iter().map(|(v, name)| format!("{name} {v:.1}")).collect::<Vec<_>>().join(", "));
    }
    let per5 = (ticks as f64 / 5.0).max(1.0);
    println!("decisions due by lineage on each step mod 5 (mean a tick): {:?}", due_mod5.iter().map(|(k, v)| (k.clone(), v.map(|x| (x as f64 / per5).round()))).collect::<Vec<_>>());
    println!("decisions due a tick: {:.1}  by lineage {:?}", due_total as f64 / t, due_sum.iter().map(|(k, v)| (k.clone(), (*v as f64 / t * 10.0).round() / 10.0)).collect::<Vec<_>>());
    println!("-- phases: ms/tick (wall on this machine), calls/tick");
    for ph in Phase::ALL {
        let ns = profile::nanos(ph);
        if ns > 0 {
            println!("phase {:<18} {:>8.3} ms  {:>7.2} calls{}", format!("{ph:?}"), ns as f64 / 1e6 / t, profile::calls(ph) as f64 / t, if ph.is_total() { "  (total)" } else { "" });
        }
    }
    println!("-- work counts per tick");
    for c in Count::ALL {
        let v = profile::count(c);
        if v > 0 {
            println!("count {:<48} {:>12.1}", c.name(), v as f64 / t);
        }
    }
    println!("-- animal rules: ms/tick (summed over workers), calls/tick, takes/tick, us/call");
    let mut rules: Vec<(&str, [u64; 3])> = profile::rules::Rule::ALL.iter().map(|&r| (r.name(), profile::rules::read(r))).filter(|(_, v)| v[1] > 0).collect();
    rules.sort_by(|a, b| b.1[0].cmp(&a.1[0]));
    let total: u64 = rules.iter().map(|(_, v)| v[0]).sum();
    println!("rules total {:.3} ms/tick", total as f64 / 1e6 / t);
    for (name, v) in rules.iter().take(45) {
        println!(
            "rule {:<22} {:>8.3} ms  {:>8.1} calls  {:>7.1} takes  {:>9.1} us/call",
            name,
            v[0] as f64 / 1e6 / t,
            v[1] as f64 / t,
            v[2] as f64 / t,
            v[0] as f64 / 1e3 / v[1] as f64
        );
    }
    println!("-- spot timers: ms/tick, calls/tick");
    let mut spots = profile::spot::read();
    spots.sort_by(|a, b| b.1.cmp(&a.1));
    for (name, ns, calls) in spots.iter() {
        println!("spot {:<40} {:>8.3} ms  {:>8.2} calls", name, *ns as f64 / 1e6 / t, *calls as f64 / t);
    }
    println!("-- terrain readers: ms/tick, of it whole rebuilds");
    for r in profile::Reader::ALL {
        let (ns, whole) = profile::reader_ns(r);
        if ns > 0 {
            println!("reader {:<24} {:>8.3} ms  whole {:>8.3} ms", r.name(), ns as f64 / 1e6 / t, whole as f64 / 1e6 / t);
        }
    }
    let d = |a: u64, b: u64| (b - a) as f64;
    let subs = d(s0.substeps, s1.substeps).max(1.0);
    println!("-- sleeping water, per substep ({} substeps)", subs);
    println!(
        "sleep: wet columns {:.0}  asleep {:.0}  awake and wet (measured) {:.0}  of those moved {:.0}  loose {:.0}",
        d(s0.wet, s1.wet) / subs,
        d(s0.asleep, s1.asleep) / subs,
        d(s0.measured, s1.measured) / subs,
        d(s0.moved, s1.moved) / subs,
        d(s0.loose, s1.loose) / subs
    );
    println!(
        "sleep: sleepers looked at {:.0}  wakes {:.1} (drift {:.1}, push {:.1})  sleeps {:.1}  wet cells {:.0}  cells skipped outright {:.0}",
        d(s0.looked, s1.looked) / subs,
        d(s0.wakes, s1.wakes) / subs,
        d(s0.drift_wakes, s1.drift_wakes) / subs,
        d(s0.push_wakes, s1.push_wakes) / subs,
        d(s0.sleeps, s1.sleeps) / subs,
        d(s0.wet_cells, s1.wet_cells) / subs,
        d(s0.skipped_cells, s1.skipped_cells) / subs
    );
    let work = sim.world().water_sleep_work();
    let v = work.visits;
    println!("water column visits/tick: pipes {:.0} rule {:.0} confined-head {:.0} sleep-update {:.0} clears {:.0}",
        d(before.pipes, v.pipes) / t, d(before.rule, v.rule) / t, d(before.head, v.head) / t,
        d(before.update, v.update) / t, d(before.clears, v.clears) / t);
    println!("sleep checks in the last four substeps: fill reads {:?}, pools shared {:?}",
        work.fill_reads, work.pools_shared);
    println!("sleep checks: maximum fill reads by substep over the window {max_reads:?}");
    println!(
        "sleep: pool members shared {:.0}  pool builds {:.3}  pool wakes {:.2}",
        d(s0.pooled, s1.pooled) / subs,
        d(s0.pool_builds, s1.pool_builds) / subs,
        d(s0.pool_wakes, s1.pool_wakes) / subs
    );
}

fn main() -> Result<()> {
    // FAUNA-TRIM: this tool reads the fine clocks (spots, rules, act stages), which are opt-in.
    cubarium_voxel::profile::set_fine(true);
    let args: Vec<String> = std::env::args().skip(1).collect();
    if arg(&args, "verify_water").as_deref() != Some("1") {
        return run(&args);
    }
    let root = PathBuf::from(arg(&args, "save_out").expect("verify_water needs save_out=DIR"));
    let threads = arg(&args, "threads").unwrap_or_else(|| "8".into());
    let common: Vec<_> = args.into_iter().filter(|s| {
        !["save_out=", "rain=", "force_plane="].iter().any(|key| s.starts_with(key))
    }).collect();
    for rain in ["dry", "steady"] {
        for (name, force) in [("active", 0), ("plane", 1)] {
            let dir = root.join(format!("{name}-{rain}-{threads}"));
            let mut args = common.clone();
            args.extend([format!("rain={rain}"), format!("force_plane={force}"), format!("save_out={}", dir.display())]);
            run(&args)?;
        }
    }
    Ok(())
}

fn run(args: &[String]) -> Result<()> {
    let save = PathBuf::from(arg(args, "save").expect("save=DIR"));
    let get = |k: &str, d: u64| arg(args, k).map_or(d, |s| s.parse::<u64>().expect(k));
    let threads = get("threads", 8) as usize;
    let (warm, ticks, serial) = (get("warm", 40), get("ticks", 80), get("serial", 0));
    let slice_work = get("slice_work", 0) != 0;
    let schedule = get("schedule", 0) != 0;
    let raining = arg(args, "rain").as_deref() == Some("steady");
    let oracle = get("oracle", 0) != 0;
    profile::oracle::set(oracle);

    cubarium_voxel::set_thread_override(threads);
    cubarium_voxel_sim::prepare_compute_pool(threads);
    let exec = SimParams { threads, ..SimParams::default() };
    let mut prepared = prepare_loaded(&exec, &save).map_err(anyhow::Error::msg)?;
    if let Some(n) = arg(args, "slices") {
        let mut c = prepared.flora.config().clone();
        c.plant_slices = n.parse().expect("slices");
        prepared.flora.replace_config(c).map_err(anyhow::Error::msg)?;
    }
    {
        let mut s = prepared.world.config().water_sleep;
        s.enabled = true;
        // `still_head=X` (cells) and `still_speed=X` (m/s): the sleeping water's stillness
        // tolerances, for counting what a wider one would put to sleep.
        if let Some(v) = arg(args, "still_head") {
            s.still_head_cells = v.parse().expect("still_head");
        }
        if let Some(v) = arg(args, "still_speed") {
            s.still_speed_m_per_s = v.parse().expect("still_speed");
        }
        prepared.world.set_water_sleep(s);
    }
    bench_knobs::apply(&mut prepared, args)?;
    let mut sim = create::ready_sim(prepared.world, prepared.flora, prepared.fauna, exec.sim_config());
    create::set_water_every(&mut sim, exec.water_every);
    create::open_closed_outlet(&mut sim);
    sim.world_mut().force_water_plane(get("force_plane", 0) != 0);
    sim.world_mut().force_water_written(get("force_written", 0) != 0);
    // PROFILE-3X: `water=gpu` keeps the GPU water (the app's default backend; the run needs
    // CUBARIUM_GPU naming the card), so the tick is the live one the sim bench times.
    if arg(args, "water").as_deref() == Some("gpu") {
        sim.world_mut().set_water_backend(WaterBackend::Gpu);
    } else {
        sim.world_mut().set_water_backend(WaterBackend::Cpu);
    }
    let c = sim.world().config().clone();
    println!("world {}x{}x{} at tick {}; sim threads {}; overlap {}", c.width, c.height, c.depth, sim.world().tick(), sim.config().threads, sim.config().overlap);
    let t = Instant::now();
    for k in 0..warm {
        if raining { rain(&mut sim) } else { dry(&mut sim) }
        sim.step();
        if k == 0 {
            println!("first tick after the load: {:.1} s", t.elapsed().as_secs_f64());
        }
    }
    println!("warm: {warm} ticks in {:.1} s", t.elapsed().as_secs_f64());
    water_counts(&sim);
    plant_counts(&sim);
    animal_counts(&sim, &mut BTreeMap::new(), true);
    window(&mut sim, ticks, raining, if raining { "downpour" } else { "dry" }, slice_work, schedule);
    if let Some(dir) = arg(args, "save_out") {
        cubarium_session::store::save_whole(std::path::Path::new(&dir), sim.world(), sim.flora(), sim.fauna())?;
        println!("saved the world at tick {} to {dir}", sim.world().tick());
    }
    water_counts(&sim);
    awake_classes(&sim);
    // `bio=N`: the plants and animals alone (the frozen-water schedule: no water leg at all),
    // N ticks on every thread and N on one: what the tick is when a GPU steps the water, and
    // how much of it the threads share out.
    let bio = get("bio", 0);
    if bio > 0 {
        sim.set_mode(cubarium_voxel_sim::ScheduleMode::FrozenWater);
        window(&mut sim, bio, raining, "plants and animals alone, every thread", slice_work, false);
        sim.set_threads(1);
        window(&mut sim, bio, raining, "plants and animals alone, one thread", slice_work, false);
        sim.set_mode(cubarium_voxel_sim::ScheduleMode::Live);
        sim.set_threads(threads);
    }
    if serial > 0 {
        sim.set_threads(1);
        window(&mut sim, serial, raining, "one thread", slice_work, false);
    }
    if oracle {
        for &c in profile::oracle::Check::ALL {
            let [n, d] = profile::oracle::read(c);
            if n > 0 && c == profile::oracle::Check::WaterChoice {
                // Not an oracle: M5's rule against the one it replaced (ORACLE-CHECK).
                let [pairs, gap, old_only, new_only] = profile::oracle::water_walk_gap();
                println!("compare {:<23} checks {n:>7}  differed {d} (M5's water by walk against the old straight-line pick; \
                    old minus new steps {gap} over {pairs} pairs, old only {old_only}, new only {new_only})", c.name());
            } else if n > 0 {
                println!("oracle {:<24} checks {n:>7}  disagreed {d}", c.name());
            }
        }
    }
    Ok(())
}
