//! `light_rule_check`: the light rule (Wrysk 2026-12-14, `design/flora.md` "How close plants
//! stand") on a grown save, one arm per process: `new` runs the save as it loads (the decided
//! defaults; a save's old upkeep is a retired default and follows), `old` puts back the four
//! old knob values after the load (upkeep derived at the biomass reference, porous crowns,
//! no crown room, the newborn-only gate). Same binary, same save.
//!
//! At load and at each checkpoint it prints upright stands by species, wet and dry apart
//! (`μ >= 0.05` against below: the soil-water fault leaves the uplands at wilting point, so
//! the dry set is the fault and the wet set shows the rule), seedlings refused by the canopy
//! gate, deaths by cause, production per day since the last read, and the ledgers'
//! residuals. At load it also prints each species' upkeep and the crown room's spread and
//! cost in counts. Each checkpoint is saved under `--out` (`ckpt-<k>`), to resume or branch.
//!
//! ```text
//! cargo run --release -p cubarium --example light_rule_check -- --save DIR --config FILE \
//!     --arm new|old --days 2 --every-days 0.5 --threads 8 --out DIR
//! ```

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use cubarium::voxel::VoxelConfig;
use cubarium_voxel_flora::derive::{P_BIOMASS_REF, photo_maintenance, photo_spec};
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
        let clocks = prepared.world.config().ecology_clocks();
        let mut c = prepared.flora.config().clone();
        for sp in Species::ALL {
            if let Some(spec) = photo_spec(sp) {
                let m = photo_maintenance(c.species(sp), spec, clocks, P_BIOMASS_REF);
                c.species_mut(sp).maintenance = m;
            }
        }
        c.porous_crowns = true;
        c.crown_room = false;
        c.establish_grown = false;
        prepared.flora.replace_config(c).map_err(anyhow::Error::msg)?;
    }
    {
        let c = prepared.flora.config();
        println!(
            "knobs: porous_crowns {} crown_room {} establish_grown {}; p_world {}",
            c.porous_crowns,
            c.crown_room,
            c.establish_grown,
            prepared.world.config().ecology.p_world
        );
        let m: Vec<String> = Species::ALL.iter().map(|&sp| format!("{} {:.4e}", sp.name(), c.species(sp).maintenance)).collect();
        println!("upkeep (/s per unit wood): {}", m.join(", "));
        // The crown room as it stands, read with the knob on whatever the arm runs.
        let mut on = prepared.flora.clone();
        let mut oc = on.config().clone();
        oc.crown_room = true;
        on.replace_config(oc).map_err(anyhow::Error::msg)?;
        let t = Instant::now();
        let (room, count) = on.crown_rooms(&prepared.world, threads);
        let ms = t.elapsed().as_secs_f64() * 1e3;
        let v = on.view();
        let mut per = BTreeMap::<Species, Vec<f64>>::new();
        for (s, r) in v.stands.iter().zip(&room) {
            if upright(&on, s.species) {
                per.entry(s.species).or_default().push(*r);
            }
        }
        println!("crown room over every stand: {count:?} ({ms:.0} ms here, one read)");
        for (sp, mut r) in per {
            r.sort_by(f64::total_cmp);
            let q = |p: f64| r[((r.len() - 1) as f64 * p) as usize];
            let none = r.iter().filter(|&&x| x < 0.05).count();
            println!("  {:>13}: room p10 {:.2} p50 {:.2} p90 {:.2}; under 0.05: {none} of {}", sp.name(), q(0.1), q(0.5), q(0.9), r.len());
        }
    }
    let mut sim = Sim::ambient(prepared.world, prepared.flora, prepared.fauna, SimConfig::with_threads(threads));
    let day_ticks = (sim.world().config().day.day_s() * f64::from(cubarium_voxel::TICK_HZ)).round() as u64;
    let seg = ((every * day_ticks as f64).round() as u64).max(1);
    let segs = ((days / every).round() as u64).max(1);
    let mut deaths = BTreeMap::<(Species, String), u64>::new();
    let mut prev = books(sim.flora());
    report(&sim, "load", &deaths, prev, 0.0);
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
        prev = books(sim.flora());
        let (world, flora, fauna) = sim.layers();
        let dir = out.join(format!("ckpt-{k}"));
        cubarium_voxel_sim::saved::save(&dir, world, flora, fauna, world.tick() / (60 * u64::from(cubarium_voxel::TICK_HZ)))
            .map_err(anyhow::Error::msg)?;
    }
    Ok(())
}
