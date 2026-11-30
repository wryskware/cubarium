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
//! sim_scope_counts save=DIR [threads=8] [warm=40] [ticks=80] [serial=0] [rain=dry|steady]
//! ```
//! `serial=N` adds N ticks on one thread after the counted window (a tick's whole work on one
//! thread, phase by phase).

#![recursion_limit = "256"]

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

fn plant_counts(sim: &Sim) {
    let fv = sim.flora().view();
    let mut by: BTreeMap<String, usize> = BTreeMap::new();
    for s in fv.stands {
        *by.entry(format!("{:?}", s.species)).or_default() += 1;
    }
    println!("plants: stands {}  ground entries {}  burrs {}", fv.stands.len(), fv.ground.len(), fv.burrs.len());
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
        let r = rows.entry(format!("{f:?}")).or_default();
        r[0] += 1;
        r[1] += u64::from(a.state == State::Asleep);
        r[2] += u64::from(a.attached.is_some());
        r[3] = cadence;
        let due = a.state != State::Asleep && a.attached.is_none() && a.age_ticks % cadence == 0;
        r[4] += u64::from(due);
        if due {
            due_all += 1;
            *due_sum.entry(format!("{f:?}")).or_default() += 1;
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

fn window(sim: &mut Sim, ticks: u64, raining: bool, label: &str) {
    profile::reset();
    let s0 = sim.world().water_sleep_stats();
    let mut due_sum: BTreeMap<String, u64> = BTreeMap::new();
    let (mut wall, mut cpu) = ([0.0f64; 2], [0.0f64; 2]);
    let mut n = [0u64; 2];
    let mut due_total = 0usize;
    for _ in 0..ticks {
        if raining { rain(sim) } else { dry(sim) }
        due_total += animal_counts(sim, &mut due_sum, false);
        let parity = (sim.world().tick() % 2) as usize;
        let (t, c) = (Instant::now(), cpu_ms());
        sim.step();
        wall[parity] += t.elapsed().as_secs_f64() * 1e3;
        cpu[parity] += cpu_ms() - c;
        n[parity] += 1;
    }
    let s1 = sim.world().water_sleep_stats();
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
    for (name, ns, calls) in spots.iter().take(40) {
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
    println!(
        "sleep: pool members shared {:.0}  pool builds {:.3}  pool wakes {:.2}",
        d(s0.pooled, s1.pooled) / subs,
        d(s0.pool_builds, s1.pool_builds) / subs,
        d(s0.pool_wakes, s1.pool_wakes) / subs
    );
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let save = PathBuf::from(arg(&args, "save").expect("save=DIR"));
    let get = |k: &str, d: u64| arg(&args, k).map_or(d, |s| s.parse::<u64>().expect(k));
    let threads = get("threads", 8) as usize;
    let (warm, ticks, serial) = (get("warm", 40), get("ticks", 80), get("serial", 0));
    let raining = arg(&args, "rain").as_deref() == Some("steady");

    cubarium_voxel::set_thread_override(threads);
    cubarium_voxel_sim::prepare_compute_pool(threads);
    let exec = SimParams { threads, ..SimParams::default() };
    let prepared = prepare_loaded(&exec, &save).map_err(anyhow::Error::msg)?;
    let mut sim = create::ready_sim(prepared.world, prepared.flora, prepared.fauna, exec.sim_config());
    create::set_water_every(&mut sim, exec.water_every);
    create::open_closed_outlet(&mut sim);
    if !sim.world().config().water_sleep.enabled {
        let mut s = sim.world().config().water_sleep;
        s.enabled = true;
        sim.world_mut().set_water_sleep(s);
    }
    sim.world_mut().set_water_backend(WaterBackend::Cpu);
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
    window(&mut sim, ticks, raining, if raining { "downpour" } else { "dry" });
    water_counts(&sim);
    if serial > 0 {
        sim.set_threads(1);
        window(&mut sim, serial, raining, "one thread");
    }
    Ok(())
}
