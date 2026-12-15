//! `myc_found_check`: MYC-SWITCH's small check of a founded world
//! (`design/glowcap-troops-plan-2026-12-14.md`, package 4).
//!
//! ```text
//! cargo run -p cubarium --example myc_found_check -- [CONFIG] [MINUTES] [SEED] [THREADS] [at_founding]
//! ```
//!
//! `at_founding` places every lineage at founding (`fauna.founding.arrival.mode`), so the
//! capgnawers' placement at the networks shows at once; by default they wait on the arrival
//! roster, and the run prints their readiness (supply against need, kg a year) once checked.
//!
//! Founds a world from `CONFIG` (default `config/desktop/terrarium.toml`, 256 x 128 x 48 at
//! 0.125 m) through the game's founding loop (`cubarium_voxel_sim::found::found`), prints the
//! glowcap mycelium networks rule 9 founded by their home face's habitat — **dark** (the
//! glowcap's darkness ramp above zero on the terrain sky), **shaded** (not dark, the light
//! a cap would get under the founded crowns at most one half) or **open** — with their mycelium
//! kg, the founder logs and the capgnawers placed, then steps the whole sim `MINUTES` game
//! minutes (default 3) and prints the glowcap stands (none expected), the networks, the
//! troops, the capgnawers alive and the plant books.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Result, bail};
use cubarium_voxel::{DT, World};
use cubarium_voxel_fauna::Founder;
use cubarium_voxel_flora::{Flora, Species};
use cubarium_voxel_sim::params::{Layers, Params};
use cubarium_voxel_sim::{Sim, SimConfig};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Habitat {
    Dark,
    Shaded,
    Open,
}

fn habitat(flora: &Flora, world: &World, site: cubarium_voxel_flora::Site) -> Habitat {
    let sc = flora.config().species(Species::Glowcap);
    let sky = world.view().sky_visibility(i64::from(site.x), site.y, site.z);
    if sc.darkness(sky) > 0.0 {
        return Habitat::Dark;
    }
    let light = flora.glowcap_founder_light(world, &[(site, 0.0)])[0];
    if light <= 0.5 { Habitat::Shaded } else { Habitat::Open }
}

fn networks(flora: &Flora, world: &World) -> String {
    let v = flora.view();
    let mut per: BTreeMap<u32, (usize, f64)> = BTreeMap::new();
    for g in v.ground.iter().filter(|g| g.myc > 0.0 && g.net != 0) {
        let e = per.entry(g.net).or_default();
        e.0 += 1;
        e.1 += g.myc;
    }
    let mut by: BTreeMap<Habitat, (usize, usize, f64, f64, usize)> = BTreeMap::new();
    for id in v.network_ids() {
        let n = v.network(id).expect("a live network");
        let h = habitat(flora, world, n.home);
        let (faces, kg) = per.get(&id).copied().unwrap_or_default();
        let e = by.entry(h).or_default();
        e.0 += 1;
        e.1 += faces;
        e.2 += kg;
        e.3 += n.store.organic;
        e.4 += usize::from(v.ground_at(n.home).is_some_and(|g| g.dead_wood > 0.0));
    }
    let mut s = String::new();
    for (h, (n, faces, kg, store, logs)) in by {
        s += &format!(
            "  {h:?}: {n} networks ({logs} on a log), {faces} faces, mycelium {:.1} g, stores {:.1} g\n",
            kg * 1e3,
            store * 1e3
        );
    }
    s
}

fn books(flora: &Flora) -> [f64; 3] {
    let v = flora.view();
    [v.organic() - v.ledger.expected_organic(), v.mineral() - v.ledger.expected_mineral(), v.energy() - v.ledger.expected_energy()]
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let path = args.first().map_or("config/desktop/terrarium.toml", String::as_str);
    let minutes: f64 = args.get(1).map_or(Ok(3.0), |a| a.parse())?;
    let seed: u64 = args.get(2).map_or(Ok(1), |a| a.parse())?;
    let threads: usize = args.get(3).map_or(Ok(4), |a| a.parse())?;
    let at_founding = args.get(4).is_some_and(|a| a == "at_founding");
    let cfg = cubarium::voxel::load_config(Path::new(path))?;
    let mut file = toml::Table::new();
    if !cfg.sim.flora.is_empty() {
        file.insert("flora".into(), toml::Value::Table(cfg.sim.flora.clone()));
    }
    if !cfg.sim.fauna.is_empty() {
        file.insert("fauna".into(), toml::Value::Table(cfg.sim.fauna.clone()));
    }
    let params = Params::resolve_over(
        Params { world: cfg.sim.world.clone(), ..Params::defaults() },
        &Layers {
            file: Some(file),
            sets: if at_founding { vec!["fauna.founding.arrival.mode=\"at_founding\"".to_string()] } else { Vec::new() },
            ..Layers::default()
        },
    )
    .map_err(anyhow::Error::msg)?;
    let w = params.world.clone();
    let t = std::time::Instant::now();
    let counts = params.fauna.founder_counts();
    let founded = cubarium_voxel_sim::found::found(
        &w,
        &cubarium::voxel::LayerConfig::new(&params, w.voxel_m),
        counts,
        cubarium::voxel::Seeds::from(seed),
        false,
    );
    if let Some(why) = &founded.terrain_rejection {
        bail!("terrain rejected: {why}");
    }
    let (world, flora, fauna, seeded) = (founded.world, founded.flora, founded.fauna, founded.seeded);
    let c = Founder::Capgnawer.index();
    println!(
        "{path}: {}x{}x{} at {} m, seed {}, founded in {:.1} s, accepted {}",
        world.config().width,
        world.config().height,
        world.config().depth,
        world.config().voxel_m,
        founded.seed,
        t.elapsed().as_secs_f64(),
        founded.accepted
    );
    println!(
        "founding: {} networks, {} logs ({} dark, {} holding mycelium), glowcap stands {}, capgnawers placed {} of {} (shortfall {}, pending on the arrival roster {})",
        seeded.networks,
        seeded.logs,
        seeded.dark_logs,
        flora.view().ground.iter().filter(|g| g.dead_wood > 0.0 && g.myc > 0.0).count(),
        seeded.stands_by_species[Species::Glowcap.index()],
        seeded.founders[c],
        seeded.wanted[c],
        seeded.shortfall[c],
        seeded.pending[c]
    );
    if let Some(r) = founded.terrain_rejection.as_ref() {
        println!("rejection: {r}");
    }
    print!("{}", networks(&flora, &world));
    let r0 = books(&flora);

    let mut sim = Sim::new(world, flora, fauna, SimConfig::with_threads(threads), None);
    let ticks = (minutes * 60.0 / DT).round() as u64;
    let t = std::time::Instant::now();
    for _ in 0..ticks {
        sim.step();
    }
    let f = sim.flora();
    let v = f.view();
    let r1 = books(f);
    println!(
        "after {minutes} game minutes ({ticks} ticks, {:.1} s): glowcap stands {}, glowcap seed cohorts {}, networks {}, troops {}, capgnawers alive {}",
        t.elapsed().as_secs_f64(),
        v.stands.iter().filter(|s| s.species == Species::Glowcap).count(),
        v.ground.iter().map(|g| g.seeds.iter().filter(|c| c.species == Species::Glowcap).count()).sum::<usize>(),
        v.network_ids().count(),
        v.troops().count(),
        sim.fauna().view().animals.iter().filter(|a| a.founder == Some(Founder::Capgnawer)).count()
    );
    print!("{}", networks(f, sim.world()));
    let roster = sim.fauna().arrivals();
    let r = roster.of(Founder::Capgnawer);
    println!(
        "capgnawer roster: {:?}, checks {}, supply {:.4} kg/yr against need {:.4} kg/yr",
        r.state, r.checks, r.supply_kg_yr, r.need_kg_yr
    );
    println!(
        "books: residual change organic {:.3e} mineral {:.3e} energy {:.3e} (stocks {:.3} / {:.4} / {:.3})",
        r1[0] - r0[0],
        r1[1] - r0[1],
        r1[2] - r0[2],
        v.organic(),
        v.mineral(),
        v.energy()
    );
    Ok(())
}
