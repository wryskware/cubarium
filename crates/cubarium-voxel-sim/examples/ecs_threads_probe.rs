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
//! `ecs_threads_probe load=DIR [ticks=600] [threads=12] [churn | churn=both] [save=FILE]
//! [colonists=N,M,..] [colony_ticks=T]` — `load=` is a saved world (a founded or study
//! checkpoint: `world.bin`, `flora.bin`, `fauna.bin`), run on frozen water; `churn` makes its
//! births and deaths happen inside the run ([`churn`]), `churn=both` runs the world plain and
//! churned; `save=` writes the one-thread frozen-world save, to compare across builds (with
//! `churn=both`, the plain one to FILE and the churned one to FILE.churn).
//!
//! COLONY-BRIDGE: `colonists=` then runs the plain frozen world again for each count, with
//! that many founder bodies made colonists and given probe jobs ([`colonize`]), `colony_ticks`
//! (default `ticks`) at one thread and at `threads=`, saves compared; with `--features
//! profile` each run's `colony:` line is the colony boundary's ms per tick.
//! Headless; exits non-zero on a mismatch.
use std::path::Path;

use cubarium_voxel_colony::{Dest, Job, Stock};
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
    // ECS-S5: the births' and deaths' passes ran (born and died over the run).
    let life = |sim: &Sim| {
        let l = &sim.fauna().view().ledger;
        (l.births, l.deaths_by_cause.iter().sum::<u64>())
    };
    let life0 = life(&sim);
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
            "  fauna: threads={} total={:.3} maintenance={:.3} field={:.3} sense={:.3} (windows={:.3} remote={:.3} wread={:.3} wlay={:.3}) act={:.3} births={:.3} deaths={:.3} sync={:.4}",
            sim.config().threads,
            ms(Phase::FaunaStep),
            ms(Phase::FaunaMaintenance),
            ms(Phase::FaunaField),
            ms(Phase::FaunaSense),
            ms(Phase::FaunaWindows),
            ms(Phase::FaunaRemote),
            ms(Phase::FaunaWindowRead),
            ms(Phase::FaunaWindowLay),
            ms(Phase::FaunaAct),
            ms(Phase::FaunaBirths),
            ms(Phase::FaunaDeaths),
            ms(Phase::FaunaSync),
        );
        // ECS-S3: the controller stage's other parts (inside `sense`, beside `windows`).
        eprintln!("  sense: observe={:.3} reflex={:.3}", ms(Phase::FaunaObserve), ms(Phase::FaunaReflex));
        // COLONY-BRIDGE: the colony boundary (outside `total`), and what it did on the last tick.
        let p = *sim.ecs().resource::<cubarium_voxel_colony::ColonyPass>();
        eprintln!(
            "  colony: ms={:.4} colonists={} eligible={} (last tick: held={} lost={} taken={})",
            ms(Phase::Colony),
            p.colonists,
            p.eligible,
            p.held,
            p.lost,
            p.taken
        );
        // ECS-S8a: the whole-roster syncs a tick (the due bodies' own sync not counted).
        let per = |c: cubarium_voxel::profile::Count| cubarium_voxel::profile::count(c) as f64 / ticks as f64;
        eprintln!(
            "  syncs: gathers={:.2} scatters={:.2} a tick",
            per(cubarium_voxel::profile::Count::FaunaGathers),
            per(cubarium_voxel::profile::Count::FaunaScatters)
        );
    }
    let healed = sim.fauna().view().ledger.healed_by_founder.iter().sum::<f64>() - healed0;
    let (born, died) = life(&sim);
    eprintln!("  life: born {} died {}", born - life0.0, died - life0.1);
    // ECS-S7a: the side components agree with the side roster too.
    let (bodies_ok, sides_ok) = (sim.fauna_mut().bodies_agree(), sim.fauna_mut().sides_agree());
    let agree = bodies_ok && sides_ok;
    let n = sim.fauna().view().animals.len();
    // The bodies alone (their Debug: floats round-trip), comparable across a save-layout change.
    let rows = format!("{:?}", sim.fauna().view().animals).into_bytes();
    eprintln!(
        "  {} threads: {ticks} ticks in {dt:.1} s, {n} bodies, healed {healed:.6}, bodies hash {:016x}, roster==bodies {bodies_ok}, sides agree {sides_ok}",
        sim.config().threads,
        digest(&rows)
    );
    (sim.fauna().save(), healed, agree, n)
}

/// A digest of a save, to compare runs of two builds (the same bytes give the same digest).
fn digest(bytes: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut h);
    h.finish()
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

/// `churn` (ECS-S5): make the loaded world's births and deaths happen inside the run, so the
/// births' and deaths' component passes, applies and the barrier's spawns and despawns are
/// compared too. Every lineage's surplus hold, gestation and incubation are cut to seconds and
/// every body's reserve is filled (births); every fifth body's reserve is emptied, every
/// lineage's maintenance raised and its `body_min` lifted to its fifth-smallest body in five
/// (starvation deaths, at once and through the run). Scenario edits through the public
/// controls: the same at both thread counts.
fn churn(sim: &mut Sim) -> Result<(), String> {
    let fauna = sim.fauna_mut();
    let mut config = fauna.config().clone();
    for f in Founder::ALL {
        let mut sizes: Vec<f64> = fauna.view().animals.iter().filter(|a| a.founder == Some(f)).map(|a| a.body).collect();
        sizes.sort_by(f64::total_cmp);
        let Some(&p20) = sizes.get(sizes.len() / 5) else { continue };
        let before = config.founders[f.index()].core.body_min;
        let core = &mut config.founders[f.index()].core;
        core.body_min = before.max(p20.min(0.9 * core.birth_body));
        // Not where the lineage's own rules refuse it (an egg too small for the hatchling).
        if config.validate().is_err() {
            config.founders[f.index()].core.body_min = before;
        }
    }
    for p in &mut config.founders {
        let r = &mut p.core.reproduction;
        r.surplus_hold_s = r.surplus_hold_s.min(2.0);
        r.gestation_s = r.gestation_s.min(5.0);
        r.incubation_s = r.incubation_s.min(5.0);
        r.birth_interval_s = r.birth_interval_s.min(10.0);
        p.core.maintenance_per_s *= 400.0;
    }
    fauna.replace_config(config)?;
    let ids: Vec<u64> = fauna.view().animals.iter().map(|a| a.id).collect();
    for (k, id) in ids.into_iter().enumerate() {
        fauna.set_reserve_fraction(id, if k % 5 == 0 { 0.0 } else { 1.0 });
    }
    Ok(())
}

/// COLONY-BRIDGE: `n` founder bodies (free, not anchored, spread evenly through the id order)
/// made colonists with jobs: every third walks to a column twelve to its east, the next hauls
/// a stone laid a voxel and a half east of it to a store by the first colonist, the next goes
/// after that same stone (one stock, two takers). Through the dev ops: the same at both thread
/// counts.
fn colonize(sim: &mut Sim, n: usize) -> Result<(), String> {
    let (width, v) = (sim.world().config().width, sim.world().config().voxel_m);
    let free: Vec<cubarium_voxel_fauna::Animal> =
        sim.fauna().view().animals.iter().filter(|a| a.founder.is_some() && a.anchor.is_none() && a.attached.is_none()).copied().collect();
    if n > free.len() {
        return Err(format!("colonists={n}: only {} free founder bodies", free.len()));
    }
    let mut last_item = None;
    let mut store = None;
    for k in 0..n {
        let a = free[k * free.len() / n];
        sim.make_colonist(a.id)?;
        let store = match store {
            Some(s) => s,
            None => *store.insert(cubarium_voxel_colony::place_store(sim.fauna_mut(), [a.pose.x, a.pose.y_m, a.pose.z], v, 1000.0)?),
        };
        let job = match k % 3 {
            0 => Job::walk_to((a.site.x + 12) % width, a.site.z),
            1 => {
                let at = [a.pose.x + 1.5 * v, a.pose.y_m, a.pose.z];
                let item = cubarium_voxel_colony::place_item(sim.fauna_mut(), Stock::cells(cubarium_voxel::Material::Rock, 1), at)?;
                last_item = Some(item);
                Job::haul(item, Dest::Store(store))
            }
            _ => last_item.map_or(Job::idle(), |item| Job::haul(item, Dest::Store(store))),
        };
        sim.set_colonist_job(a.id, job)?;
    }
    Ok(())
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
    eprintln!("  saves {} ({} bytes, hash {:016x}); bodies agree {} / {}", if same { "EQUAL" } else { "DIFFER" }, a1.0.len(), digest(&a1.0), a1.2, an.2);
    ok &= same && a1.2 && an.2;

    let variants: Vec<bool> = if args.iter().any(|a| a == "churn=both") {
        vec![false, true]
    } else {
        vec![args.iter().any(|a| a == "churn")]
    };
    let both = variants.len() == 2;
    for churned in variants {
        let frozen = |threads: usize| -> Result<Sim, String> {
            let mut sim = frozen(threads, load)?;
            if churned {
                churn(&mut sim)?;
            }
            Ok(sim)
        };
        eprintln!("frozen-water world{}:", if churned { " (churn)" } else { "" });
        let f1 = run(frozen(1)?, ticks);
        let fnn = run(frozen(n)?, ticks);
        let same = f1.0 == fnn.0;
        eprintln!("  saves {} ({} bytes, hash {:016x}); bodies agree {} / {}", if same { "EQUAL" } else { "DIFFER" }, f1.0.len(), digest(&f1.0), f1.2, fnn.2);
        ok &= same && f1.2 && fnn.2;
        // `save=FILE`: the one-thread frozen-world save, to compare against another build's.
        if let Some(path) = get("save=") {
            let path = if both && churned { format!("{path}.churn") } else { path.to_string() };
            std::fs::write(&path, &f1.0).map_err(|e| format!("{path}: {e}"))?;
        }
    }

    // COLONY-BRIDGE: the plain frozen world with probe colonists, 1 vs `threads`.
    let colony_ticks: u64 = get("colony_ticks=").map_or(Ok(ticks), str::parse).map_err(|e| format!("colony_ticks: {e}"))?;
    for count in get("colonists=").into_iter().flat_map(|s| s.split(',')) {
        let count: usize = count.parse().map_err(|e| format!("colonists: {e}"))?;
        let colonized = |threads: usize| -> Result<Sim, String> {
            let mut sim = frozen(threads, load)?;
            colonize(&mut sim, count)?;
            Ok(sim)
        };
        eprintln!("frozen-water world, {count} probe colonists, {colony_ticks} ticks:");
        let c1 = run(colonized(1)?, colony_ticks);
        let cn = run(colonized(n)?, colony_ticks);
        let same = c1.0 == cn.0;
        eprintln!("  saves {} ({} bytes, hash {:016x}); bodies agree {} / {}", if same { "EQUAL" } else { "DIFFER" }, c1.0.len(), digest(&c1.0), c1.2, cn.2);
        ok &= same && c1.2 && cn.2;
    }

    if ok {
        eprintln!("C2 PASS");
        Ok(())
    } else {
        Err("C2 FAIL".into())
    }
}
