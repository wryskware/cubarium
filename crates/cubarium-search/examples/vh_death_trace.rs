//! **A per-body trace of one founder's bodies in a live check world** (VH-BRAIN-DEATHS):
//! founds the world as `voxel-live-train`'s brain check does (`--world`, `--ecology` with its
//! `base` chain, `found_world_redrawing` on `seed`, `water_every`), optionally installs a
//! brain, steps `seconds`, and prints one line per body every `every` ticks (intent held and
//! proposed, subject, state, site, mobility mode, submerged ticks, wound, body, reserve,
//! fuel, energy) plus a line for every death with its cause off the ledger.
//!
//! ```text
//! vh_death_trace world=WORLD.toml ecology=ECO.toml [brain=FILE] [founder=chorister]
//!                [seed=21] [seconds=120] [every=20] [water_every=4] [from=0]
//! ```

use cubarium_search::es::voxel::live::{ecology::EcologyParams, world};
use cubarium_search::es::voxel::store::load_brain_driver;
use cubarium_voxel_fauna::Departure;

fn arg<'a>(args: &'a [String], key: &str) -> Option<&'a str> {
    args.iter().find_map(|a| a.strip_prefix(&format!("{key}=")))
}

/// `main.rs`'s `config_with_base`: the `base = "<file>"` chain merged under the file.
fn config_with_base(path: &std::path::Path, depth: usize) -> Result<toml::Table, String> {
    if depth >= 8 {
        return Err(format!("{}: `base` nests too deep", path.display()));
    }
    let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let mut table: toml::Table = text.parse().map_err(|e| format!("{} is not TOML: {e}", path.display()))?;
    let Some(base) = table.remove("base") else { return Ok(table) };
    let Some(base) = base.as_str() else {
        table.insert("base".into(), base);
        return Ok(table);
    };
    let mut merged = config_with_base(&path.parent().unwrap_or(std::path::Path::new(".")).join(base), depth + 1)?;
    fn merge(under: &mut toml::Table, over: toml::Table) {
        for (k, v) in over {
            match (under.get_mut(&k), v) {
                (Some(toml::Value::Table(u)), toml::Value::Table(o)) => merge(u, o),
                (_, v) => {
                    under.insert(k, v);
                }
            }
        }
    }
    merge(&mut merged, table);
    Ok(merged)
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let f = cubarium_search::es::voxel::parse_founder(arg(&args, "founder").unwrap_or("chorister"))?;
    let seed: u64 = arg(&args, "seed").unwrap_or("21").parse().map_err(|e| format!("seed: {e}"))?;
    let seconds: u64 = arg(&args, "seconds").unwrap_or("120").parse().map_err(|e| format!("seconds: {e}"))?;
    let every: u64 = arg(&args, "every").unwrap_or("20").parse().map_err(|e| format!("every: {e}"))?;
    let from: u64 = arg(&args, "from").unwrap_or("0").parse().map_err(|e| format!("from: {e}"))?;
    let water_every: u32 = arg(&args, "water_every")
        .map_or(Ok(cubarium_voxel_sim::EXPERIMENT_WATER_EVERY), str::parse)
        .map_err(|e| format!("water_every: {e}"))?;
    let world_path = std::path::Path::new(arg(&args, "world").ok_or("world=")?);
    let cfg = cubarium_voxel::world_config_from_table(match config_with_base(world_path, 0)?.remove("world") {
        Some(toml::Value::Table(t)) => t,
        _ => toml::Table::new(),
    })?;
    let ecology = match arg(&args, "ecology") {
        Some(p) => EcologyParams::parse(&toml::to_string(&config_with_base(std::path::Path::new(p), 0)?).map_err(|e| e.to_string())?)?,
        None => EcologyParams::defaults(),
    };
    let (mut sim, _) = world::found_world_redrawing(&cfg, seed, ecology.fauna().founder_counts_without_egg_bank(), &ecology, |n| {
        println!("# seed {seed}: {n}")
    })?;
    sim.world_mut().set_water_every(water_every);
    if let Some(p) = arg(&args, "brain") {
        let d = load_brain_driver(std::path::Path::new(p), f)?;
        cubarium_search::es::voxel::live::install_centres(sim.fauna_mut(), &[(f, d)]);
        println!("# brain {p}");
    } else {
        println!("# heuristic");
    }
    let menu = cubarium_voxel_fauna::menu_of(f);
    let name = |k: u8| menu.named.get(usize::from(k)).map_or("spare", |c| c.name);
    let hz = u64::from(cubarium_voxel_fauna::TICK_HZ);
    let causes = |sim: &cubarium_voxel_sim::Sim| sim.fauna().view().ledger.deaths_by_founder_cause[f.index()];
    let mut before = causes(&sim);
    let mut last: std::collections::BTreeMap<u64, String> = Default::default();
    for t in 0..seconds * hz {
        sim.step();
        let tick = t + 1;
        let now = causes(&sim);
        let v = sim.fauna().view();
        let alive: std::collections::BTreeSet<u64> = v.animals.iter().filter(|a| a.founder == Some(f)).map(|a| a.id).collect();
        if now != before {
            for d in Departure::ALL.iter().filter(|d| now[d.index()] != before[d.index()]) {
                println!("DEATH t={tick} ({:.2} s) cause={d:?} n={}", tick as f64 / hz as f64, now[d.index()] - before[d.index()]);
            }
            for (id, line) in last.iter().filter(|(id, _)| !alive.contains(id)) {
                println!("  gone id={id}; its last line: {line}");
            }
            before = now;
        }
        last.retain(|id, _| alive.contains(id));
        for a in v.animals.iter().filter(|a| a.founder == Some(f)) {
            let line = format!(
                "t={tick} id={} held={} prop={} subj={:?} since={} state={:?} site=({},{},{}) mode={:?} sub={} fall={} wound={:.3} body={:.2} res={:.2} fuel={:.2} energy={:.2} speed={:.2} ended={:?} over={:?}",
                a.id,
                name(a.intent.held),
                name(a.intent.proposal),
                a.intent.subject,
                a.intent.since_tick,
                a.state,
                a.site.x,
                a.site.y,
                a.site.z,
                a.mobility.mode,
                a.mobility.submerged_ticks,
                a.mobility.falling,
                a.wound,
                a.body,
                a.reserve,
                a.fuel,
                a.energy,
                a.speed_m_s,
                a.intent.ended,
                a.intent.overridden,
            );
            if tick >= from && tick % every == 0 {
                println!("{line}");
            }
            last.insert(a.id, line);
        }
    }
    println!("# end: {} bodies", sim.fauna().view().animals.iter().filter(|a| a.founder == Some(f)).count());
    Ok(())
}
