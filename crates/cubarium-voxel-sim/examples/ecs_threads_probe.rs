//! **ECS-S1b's thread-count check** (design/fauna-ecs-plan-2026-10-19.md §5, C2): the static
//! arena and a frozen-water world, each stepped `ticks=` (600) at one thread and at
//! `threads=` (12), must save the animal layer to the same bytes (`Fauna::save`, which is
//! `snapshot::encode`). The overlapped live tick is not compared: its water folds
//! reassociate across thread counts. Also checks that the roster and the body components
//! agree after the last tick, and reports how much healing (the component-mode stage) ran
//! (the wounds the loaded world carries).
//!
//! With `--features profile`, each run also prints its animal phases in ms per tick (a
//! `fauna:` line; `sync` is the roster/component syncs and the barrier).
//!
//! `ecs_threads_probe load=DIR [ticks=600] [threads=12]` — `load=` is a saved world (a
//! founded or study checkpoint: `world.bin`, `flora.bin`, `fauna.bin`), run on frozen water.
//! Headless; exits non-zero on a mismatch.
use std::path::Path;

use cubarium_voxel_fauna::Founder;
use cubarium_voxel_sim::params::Params;
use cubarium_voxel_sim::{Arena, ArenaGrid, LayerConfig, ScheduleMode, Sim, SimConfig};

fn config(threads: usize) -> SimConfig {
    SimConfig { threads, overlap: false, water_every: 1 }
}

/// The animal layer's bytes after `ticks`, the healing booked, whether roster and bodies
/// agree, and the body count at the end.
fn run(mut sim: Sim, ticks: u64) -> (Vec<u8>, f64, bool, usize) {
    let healed0: f64 = sim.fauna().view().ledger.healed_by_founder.iter().sum();
    #[cfg(feature = "profile")]
    cubarium_voxel::profile::reset();
    let t0 = std::time::Instant::now();
    for _ in 0..ticks {
        sim.step();
    }
    let dt = t0.elapsed().as_secs_f64();
    // With the `profile` feature: the animal tick's phases, ms per tick (`sync` is the
    // roster/component syncs and the barrier, ECS-S1b).
    #[cfg(feature = "profile")]
    {
        use cubarium_voxel::profile::{Phase, nanos};
        let ms = |p: Phase| nanos(p) as f64 / ticks as f64 / 1e6;
        eprintln!(
            "  fauna: threads={} total={:.3} maintenance={:.3} sense={:.3} act={:.3} births={:.3} deaths={:.3} sync={:.4}",
            sim.config().threads,
            ms(Phase::FaunaStep),
            ms(Phase::FaunaMaintenance),
            ms(Phase::FaunaSense),
            ms(Phase::FaunaAct),
            ms(Phase::FaunaBirths),
            ms(Phase::FaunaDeaths),
            ms(Phase::FaunaSync),
        );
        // ECS-S3: the controller stage's parts (inside `sense`).
        eprintln!(
            "  sense: windows={:.3} observe={:.3} reflex={:.3}",
            ms(Phase::FaunaWindows),
            ms(Phase::FaunaObserve),
            ms(Phase::FaunaReflex),
        );
    }
    let healed = sim.fauna().view().ledger.healed_by_founder.iter().sum::<f64>() - healed0;
    let agree = sim.fauna_mut().bodies_agree();
    let n = sim.fauna().view().animals.len();
    eprintln!("  {} threads: {ticks} ticks in {dt:.1} s, {n} bodies, healed {healed:.6}", sim.config().threads);
    (sim.fauna().save(), healed, agree, n)
}

/// FNV-1a of the save, so two builds' runs can be compared by eye (ECS-S3: a port that
/// changes no ordering leaves main's bytes).
fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

fn arena(threads: usize) -> Sim {
    let grid = ArenaGrid::Standard;
    let built = Arena::build(Founder::Browser, 7, grid, LayerConfig::new(&Params::defaults(), grid.voxel_m()));
    built.into_sim(config(threads))
}

fn frozen(threads: usize, load: &str) -> Result<Sim, String> {
    let s = cubarium_voxel_sim::saved::load(Path::new(load), &[])?;
    let mut sim = Sim::ambient(s.world, s.flora, s.fauna, config(threads));
    sim.set_mode(ScheduleMode::FrozenWater);
    let wounded = sim.fauna().view().animals.iter().filter(|a| a.wound > 0.0).count();
    eprintln!("  loaded {} bodies, {wounded} wounded", sim.fauna().view().animals.len());
    Ok(sim)
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let get = |key: &str| args.iter().find_map(|a| a.strip_prefix(key));
    let ticks: u64 = get("ticks=").unwrap_or("600").parse().map_err(|e| format!("ticks: {e}"))?;
    let n: usize = get("threads=").unwrap_or("12").parse().map_err(|e| format!("threads: {e}"))?;
    let load = get("load=").ok_or("load=DIR (a saved world) is required")?;
    let mut ok = true;

    eprintln!("static arena:");
    let a1 = run(arena(1), ticks);
    let an = run(arena(n), ticks);
    let same = a1.0 == an.0;
    eprintln!(
        "  saves {} ({} bytes, fnv {:016x}); bodies agree {} / {}",
        if same { "EQUAL" } else { "DIFFER" },
        a1.0.len(),
        fnv(&a1.0),
        a1.2,
        an.2
    );
    ok &= same && a1.2 && an.2;

    eprintln!("frozen-water world:");
    let f1 = run(frozen(1, load)?, ticks);
    let fnn = run(frozen(n, load)?, ticks);
    let same = f1.0 == fnn.0;
    eprintln!(
        "  saves {} ({} bytes, fnv {:016x}); bodies agree {} / {}",
        if same { "EQUAL" } else { "DIFFER" },
        f1.0.len(),
        fnv(&f1.0),
        f1.2,
        fnn.2
    );
    ok &= same && f1.2 && fnn.2;

    if ok {
        eprintln!("C2 PASS");
        Ok(())
    } else {
        Err("C2 FAIL".into())
    }
}
