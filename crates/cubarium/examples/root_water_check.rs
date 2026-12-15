//! `root_water_check`: root water (Wrysk 2026-12-14, `design/flora.md` "How close plants
//! stand") on a grown save, one arm per process: `new` runs the save as it loads (the decided
//! defaults: income follows the water got, roots grow with the plant, the bigger plant drinks
//! first; a save made before them has none of the three knobs and loads them at their
//! defaults), `old` puts the three knobs back to false after the load. Same binary, same save.
//!
//! At load and at each checkpoint it prints upright stands by species, wet and dry apart
//! (`μ >= 0.05` against below; under the new rule `μ` is the water a plant got, so a plant
//! short of water reads dry), seedlings refused by the canopy gate, deaths by cause,
//! production per day since the last read, the ledgers' residuals, and **the drink's cost**
//! since the last read: stands read, their root boxes' voxels and soil cells, the
//! stand-voxel wants, the voxels two or more stands share, and the drink's time per tick
//! (the fine clocks are on in both arms). Each checkpoint is saved under `--out`
//! (`ckpt-<k>`), to resume or branch.
//!
//! ```text
//! cargo run --release -p cubarium --example root_water_check -- --save DIR --config FILE \
//!     --arm new|old --days 2 --every-days 0.5 --threads 8 --out DIR
//! ```

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use cubarium::voxel::VoxelConfig;
use cubarium_voxel_flora::{DeathCause, Flora, Species, Trophic};
use cubarium_voxel_sim::{Sim, SimConfig};

/// The root water below which a stand is on dry ground (the fault's), above wet.
const WET_MU: f64 = 0.05;

fn upright(f: &Flora, sp: Species) -> bool {
    let sc = f.config().species(sp);
    sc.trophic == Trophic::Photo && !sc.ground_cover
}

/// Totals read off the plant layer's books, to difference between reads.
#[derive(Clone, Copy, Default)]
struct Books {
    fixed: f64,
    respired: f64,
    refused: [u64; Species::COUNT],
}

fn books(f: &Flora) -> Books {
    let l = &f.view().ledger;
    let mut refused = [0; Species::COUNT];
    for (k, r) in refused.iter_mut().enumerate() {
        *r = l.canopy_refused[k] + l.runner_canopy_refused[k];
    }
    Books { fixed: l.fixed_in, respired: l.stand_respired.iter().sum(), refused }
}

/// The drink's cost counters and clocks, to difference between reads.
#[derive(Clone, Default)]
struct Cost {
    spots: BTreeMap<&'static str, (u64, u64)>,
    phases: BTreeMap<&'static str, u64>,
    ticks: u64,
}

const COST_SPOTS: [&str; 10] = [
    "n.root.drinks",
    "n.root.stands",
    "n.root.box_voxels",
    "n.root.soil_cells",
    "n.root.wants",
    "n.root.shared_voxels",
    "n.root.shared_wants",
    "drink.reads",
    "drink.settle",
    "plan.drink_split",
];

fn cost(ticks: u64) -> Cost {
    use cubarium_voxel::profile;
    let mut spots = BTreeMap::new();
    for (name, ns, calls) in profile::spot::read() {
        if COST_SPOTS.contains(&name) {
            spots.insert(name, (ns, calls));
        }
    }
    let mut phases = BTreeMap::new();
    for p in [profile::Phase::Drink, profile::Phase::Settle, profile::Phase::FloraStep] {
        phases.insert(p.name(), profile::nanos(p));
    }
    Cost { spots, phases, ticks }
}

fn report_cost(now: &Cost, prev: &Cost, stands: usize) {
    let d = |k: &str| {
        let (a, b) = (now.spots.get(k).copied().unwrap_or_default(), prev.spots.get(k).copied().unwrap_or_default());
        (a.0 - b.0, a.1 - b.1)
    };
    let ticks = (now.ticks - prev.ticks).max(1) as f64;
    let reads = d("n.root.stands").1.max(1) as f64;
    let per = |k: &str| d(k).1 as f64 / reads;
    println!(
        "drink cost since the last read: {} stand reads in {} drink calls; per stand read: box voxels {:.2}, soil cells {:.2}, wants {:.2}, shared wants {:.2}; shared voxels {:.3} per stand read",
        d("n.root.stands").1,
        d("n.root.drinks").1,
        per("n.root.box_voxels"),
        per("n.root.soil_cells"),
        per("n.root.wants"),
        per("n.root.shared_wants"),
        per("n.root.shared_voxels"),
    );
    println!(
        "  per plant step (one read of each of today's {stands} stands): box voxels {:.0}, soil cells {:.0}, wants {:.0}, shared voxels {:.0}",
        per("n.root.box_voxels") * stands as f64,
        per("n.root.soil_cells") * stands as f64,
        per("n.root.wants") * stands as f64,
        per("n.root.shared_voxels") * stands as f64,
    );
    let ms = |ns: u64| ns as f64 / 1e6 / ticks;
    let phase: Vec<String> = now.phases.iter().map(|(k, v)| format!("{k} {:.3}", ms(v - prev.phases.get(k).copied().unwrap_or(0)))).collect();
    let spot: Vec<String> = ["drink.reads", "drink.settle", "plan.drink_split"].iter().map(|k| format!("{k} {:.3}", ms(d(k).0))).collect();
    println!("  ms a tick: phases {}; spots {}", phase.join(", "), spot.join(", "));
}

fn report(sim: &Sim, label: &str, deaths: &BTreeMap<(Species, String), u64>, prev: Books, days: f64) {
    let (world, flora, fauna) = sim.layers();
    let v = flora.view();
    println!("== {label}: tick {} (day {:.2})", world.tick(), world.tick() as f64 / (20.0 * world.config().day.day_s().max(1.0)));
    let mut wet = BTreeMap::<Species, usize>::new();
    let mut dry = BTreeMap::<Species, usize>::new();
    let mut grown = BTreeMap::<Species, usize>::new();
    for s in v.stands.iter() {
        if !upright(flora, s.species) {
            continue;
        }
        let m = if s.moisture >= WET_MU { &mut wet } else { &mut dry };
        *m.entry(s.species).or_default() += 1;
        if s.wood >= 0.9 * flora.config().species(s.species).wood_max {
            *grown.entry(s.species).or_default() += 1;
        }
    }
    let (tw, td): (usize, usize) = (wet.values().sum(), dry.values().sum());
    println!("upright stands: {} (wet ground {tw}, dry ground {td})", tw + td);
    for sp in Species::ALL.into_iter().filter(|&sp| upright(flora, sp)) {
        let (w, d, g) = (wet.get(&sp).copied().unwrap_or(0), dry.get(&sp).copied().unwrap_or(0), grown.get(&sp).copied().unwrap_or(0));
        println!("  {:>13}: {:>6} (wet {w:>6}, dry {d:>6}; at 90% of full size {g})", sp.name(), w + d);
    }
    let ground: usize = v.stands.iter().filter(|s| !upright(flora, s.species)).count();
    println!("other stands (ground cover, fungi): {ground}");
    let now = books(flora);
    let refused: Vec<String> = Species::ALL
        .iter()
        .filter(|sp| now.refused[sp.index()] > prev.refused[sp.index()])
        .map(|sp| format!("{} {}", sp.name(), now.refused[sp.index()] - prev.refused[sp.index()]))
        .collect();
    println!("seedlings and runners refused by the canopy gate since the last read: {}", if refused.is_empty() { "none".into() } else { refused.join(", ") });
    let mut by_cause = BTreeMap::<String, u64>::new();
    for ((_, c), n) in deaths {
        *by_cause.entry(c.clone()).or_default() += n;
    }
    println!("plant deaths since load by cause: {by_cause:?}");
    let per: Vec<String> = deaths.iter().map(|((sp, c), n)| format!("{} {c} {n}", sp.name())).collect();
    println!("  by species: {}", per.join(", "));
    if days > 0.0 {
        let (fx, rs) = ((now.fixed - prev.fixed) / days, (now.respired - prev.respired) / days);
        println!("production per game day since the last read: fixed {fx:.1}, stand respiration {rs:.1}, net {:.1} (organic units, kg dry)", fx - rs);
    }
    let a = fauna.view();
    println!(
        "ledger residuals: flora organic {:.3e} mineral {:.3e} energy {:.3e}; fauna organic {:.3e} mineral {:.3e} energy {:.3e}",
        v.organic() - v.ledger.expected_organic(),
        v.mineral() - v.ledger.expected_mineral(),
        v.energy() - v.ledger.expected_energy(),
        a.organic() - a.ledger.expected_organic(),
        a.mineral() - a.ledger.expected_mineral(),
        a.energy() - a.ledger.expected_energy(),
    );
}

fn main() -> Result<()> {
    let (mut save, mut config, mut out) = (None::<PathBuf>, None::<PathBuf>, None::<PathBuf>);
    let (mut arm, mut days, mut every, mut threads) = (String::from("new"), 2.0f64, 0.5f64, 8usize);
    let mut it = std::env::args().skip(1);
    while let Some(k) = it.next() {
        let mut v = || it.next().with_context(|| format!("{k} needs a value"));
        match k.as_str() {
            "--save" => save = Some(v()?.into()),
            "--config" => config = Some(v()?.into()),
            "--out" => out = Some(v()?.into()),
            "--arm" => arm = v()?,
            "--days" => days = v()?.parse()?,
            "--every-days" => every = v()?.parse()?,
            "--threads" => threads = v()?.parse()?,
            _ => bail!("unknown argument {k}"),
        }
    }
    let (save, config, out) = (save.context("--save DIR")?, config.context("--config FILE")?, out.context("--out DIR")?);
    if arm != "new" && arm != "old" {
        bail!("--arm new|old");
    }
    std::fs::create_dir_all(&out)?;
    cubarium_voxel::set_thread_override(threads);
    let cfg: VoxelConfig = toml::from_str(&std::fs::read_to_string(&config)?)?;
    let t = Instant::now();
    let mut prepared = cubarium_session::prepare_loaded(&cfg.sim, &save).map_err(anyhow::Error::msg)?;
    println!("arm {arm}: loaded {} in {:.1} s", save.display(), t.elapsed().as_secs_f64());
    if arm == "old" {
        let mut c = prepared.flora.config().clone();
        (c.income_follows_drink, c.roots_grow, c.bigger_drinks_first) = (false, false, false);
        prepared.flora.replace_config(c).map_err(anyhow::Error::msg)?;
    }
    {
        let c = prepared.flora.config();
        println!(
            "knobs: income_follows_drink {} roots_grow {} bigger_drinks_first {}; light rule: porous_crowns {} crown_room {} establish_grown {}",
            c.income_follows_drink, c.roots_grow, c.bigger_drinks_first, c.porous_crowns, c.crown_room, c.establish_grown
        );
    }
    cubarium_voxel::profile::set_fine(true);
    let mut sim = Sim::ambient(prepared.world, prepared.flora, prepared.fauna, SimConfig::with_threads(threads));
    let day_ticks = (sim.world().config().day.day_s() * f64::from(cubarium_voxel::TICK_HZ)).round() as u64;
    let seg = ((every * day_ticks as f64).round() as u64).max(1);
    let segs = ((days / every).round() as u64).max(1);
    let mut deaths = BTreeMap::<(Species, String), u64>::new();
    let mut prev = books(sim.flora());
    report(&sim, "load", &deaths, prev, 0.0);
    let mut prev_cost = cost(0);
    for k in 1..=segs {
        let t = Instant::now();
        for _ in 0..seg {
            sim.step();
            for d in sim.flora().death_log() {
                let cause = match d.cause {
                    DeathCause::Starved => "starved",
                    DeathCause::Drowned => "drowned",
                    DeathCause::Overtopped => "overtopped",
                    DeathCause::Displaced => "displaced",
                    DeathCause::Drought => "drought",
                    DeathCause::Desiccated => "desiccated",
                };
                *deaths.entry((d.species, cause.to_string())).or_default() += 1;
            }
        }
        let wall = t.elapsed().as_secs_f64();
        report(&sim, &format!("checkpoint {k} ({:.2} game days, {wall:.0} s wall, {:.1} ms a tick)", k as f64 * every, wall * 1e3 / seg as f64), &deaths, prev, every);
        let now_cost = cost(k * seg);
        report_cost(&now_cost, &prev_cost, sim.flora().view().stands.len());
        prev_cost = now_cost;
        prev = books(sim.flora());
        let (world, flora, fauna) = sim.layers();
        let dir = out.join(format!("ckpt-{k}"));
        cubarium_voxel_sim::saved::save(&dir, world, flora, fauna, world.tick() / (60 * u64::from(cubarium_voxel::TICK_HZ)))
            .map_err(anyhow::Error::msg)?;
    }
    Ok(())
}
