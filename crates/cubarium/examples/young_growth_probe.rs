//! YOUNG-GROWTH probe: load a staged checkpoint and watch the ripple-snails and capgnawers
//! for a few sim-minutes, young (under `birth_body`) and grown apart. For each class it
//! prints what limits a body's growth: its intake against its gut's ceiling (stomach
//! capacity over digestion, the throughput factor in), its reserve fullness against the
//! growth floor, the share of ticks its eating latch is on, asleep, cropping or walking,
//! and its specific growth per hour. For the snails it also reads the glassfilm: the edible
//! film under each snail, and over all film sites their wet class, stock against the snail's
//! give-up line, and whether the site's mineral can fund the film's regrowth.
//!
//! cargo run --release -p cubarium --example young_growth_probe -- <ckpt dir> [minutes] [threads]
use cubarium_voxel_fauna::{Food, Founder, State, TICK_HZ};
use cubarium_voxel_flora::FilmWet;
use cubarium_voxel_sim::{Sim, SimConfig};
use std::collections::HashMap;

#[derive(Default, Clone, Copy)]
struct Track {
    young: bool,
    body0: f64,
    body1: f64,
    ticks: u64,
    eaten: f64,
    gut_max: f64,
    eating: u64,
    asleep: u64,
    cropping: u64,
    walking: u64,
    full: f64,
    reserve_fullness: f64,
    film_here: f64,
}

fn q(mut v: Vec<f64>) -> String {
    v.retain(|x| x.is_finite());
    if v.is_empty() {
        return "none".into();
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let p = |f: f64| v[((v.len() - 1) as f64 * f) as usize];
    format!("n {} p10 {:.4} p50 {:.4} p90 {:.4}", v.len(), p(0.1), p(0.5), p(0.9))
}

fn film_report(sim: &Sim, label: &str) -> f64 {
    let fv = sim.flora().view();
    let c = fv.config;
    let wv = sim.world().view();
    let voxel_m = wv.config.voxel_m;
    let cap = c.film_capacity_per_m2 * voxel_m * voxel_m;
    let give_up = 0.3 * cap;
    let (mut under, mut land, mut dry) = (0usize, 0usize, 0usize);
    let mut total = 0.0;
    let mut stock = Vec::new();
    let mut depth_light = Vec::new();
    let mut unfunded = 0usize;
    let mut over_give_up = 0usize;
    for (site, f) in fv.film_sites() {
        total += f;
        stock.push(f / cap);
        if f >= give_up {
            over_give_up += 1;
        }
        match cubarium_voxel_flora::film_wet(&wv, c, i64::from(site.x), site.y, site.z) {
            FilmWet::Under(d) => {
                under += 1;
                depth_light.push((-c.film_extinction_per_m * d).exp());
            }
            FilmWet::Land => land += 1,
            FilmWet::Dry => dry += 1,
        }
        // Can the site's mineral pay for 10 % of the capacity of new film?
        let mineral = fv.ground_at(site).map_or(0.0, |g| g.mineral);
        if mineral / c.film_n_tissue.max(1e-12) < 0.1 * cap {
            unfunded += 1;
        }
    }
    let n = stock.len();
    println!(
        "film {label}: sites {n} (under {under}, land {land}, dry {dry}); total {total:.3}; per site / capacity: {}; \
         at or over the snail give-up (0.3 cap): {over_give_up}; mineral short of 0.1 cap of regrowth: {unfunded}; \
         depth light factor (under): {}",
        q(stock),
        q(depth_light)
    );
    total
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let dir = std::path::Path::new(&args[1]);
    let minutes: u64 = args.get(2).map_or(10, |a| a.parse().expect("minutes"));
    let threads: usize = args.get(3).map_or(4, |a| a.parse().expect("threads"));
    cubarium_voxel::set_thread_override(threads);
    let saved = cubarium_voxel_sim::saved::load(dir, &[]).expect("load");
    let minute0 = saved.minute;
    let mut sim = Sim::ambient(saved.world, saved.flora, saved.fauna, SimConfig::experiment());
    let lineages = [(Founder::RippleSnail, Food::Film), (Founder::Capgnawer, Food::CapTissue)];
    let dt = 1.0 / TICK_HZ as f64;
    println!("loaded minute {minute0}");
    for (g, food) in lineages {
        let phys = *sim.fauna().config().founder(g);
        let sc = phys.core;
        println!(
            "{g:?}: body_min {:.4} birth_body {:.4} body_max {:.4}; growth_max {:.3e}/s; floor {}; upkeep {:.3e}/body/s; \
             yield {}; stomach_k {} tau {:.1}s mass_exponent {}; lifespan median {:.1} h",
            sc.body_min,
            sc.birth_body,
            sc.body_max,
            sc.growth_max_per_s,
            sc.growth_reserve_floor,
            sc.maintenance_per_s,
            phys.yield_for(food),
            phys.gut.stomach_k,
            phys.gut.digestion_s[food.index()],
            phys.gut.mass_exponent,
            sc.lifespan_median_s / 3600.0,
        );
    }
    let film0 = film_report(&sim, "at start");
    let ticks = minutes * 60 * TICK_HZ as u64;
    let mut tracks: HashMap<u64, Track> = HashMap::new();
    for _ in 0..ticks {
        // Each body's stomach before the tick and what digestion takes of it this tick, so
        // the tick's intake is the stomach's change plus that.
        let before: Vec<(u64, f64)> = sim
            .fauna()
            .view()
            .animals
            .iter()
            .filter_map(|a| {
                let g = a.founder?;
                if !lineages.iter().any(|(l, _)| *l == g) {
                    return None;
                }
                let phys = sim.fauna().config().founder(g);
                let speed = phys.gut.throughput_factor(a.body, phys.core.body_max);
                let held: f64 = a.stomach.pools.iter().map(|p| p.organic).sum();
                let digested: f64 = Food::ALL
                    .iter()
                    .map(|f| {
                        let tau = phys.gut.digestion_s[f.index()] / speed;
                        let o = a.stomach.pools[f.index()].organic;
                        if tau > 0.0 { (o * dt / tau).min(o) } else { o }
                    })
                    .sum();
                Some((a.id, held - digested))
            })
            .collect();
        sim.step();
        let fv = sim.fauna().view();
        let flv = sim.flora().view();
        for a in fv.animals.iter() {
            let Some(g) = a.founder else { continue };
            let Some((_, food)) = lineages.iter().find(|(l, _)| *l == g) else { continue };
            let Some((_, pre)) = before.iter().find(|(id, _)| *id == a.id) else { continue };
            let phys = sim.fauna().config().founder(g);
            let sc = phys.core;
            let now: f64 = a.stomach.pools.iter().map(|p| p.organic).sum();
            let tr = tracks.entry(a.id).or_insert(Track { young: a.body < sc.birth_body, body0: a.body, ..Track::default() });
            if (a.body < sc.birth_body) != tr.young {
                continue; // matured inside the window: keep its young record as it was
            }
            tr.body1 = a.body;
            tr.ticks += 1;
            tr.eaten += (now - pre).max(0.0);
            tr.full += now / phys.gut.capacity(a.body).max(1e-12);
            let speed = phys.gut.throughput_factor(a.body, sc.body_max);
            tr.gut_max += phys.gut.capacity(a.body) * speed / phys.gut.digestion_s[food.index()] * dt;
            tr.reserve_fullness += (a.reserve / sc.reserve_of(a.body).max(1e-12)).min(1.0);
            tr.eating += u64::from(a.eating);
            tr.asleep += u64::from(a.state == State::Asleep);
            tr.cropping += u64::from(a.state == State::Cropping);
            tr.walking += u64::from(matches!(a.state, State::Walking | State::Climbing));
            if g == Founder::RippleSnail {
                tr.film_here += flv.edible_film_at(a.site);
            }
        }
    }
    let ids: HashMap<u64, Founder> = sim.fauna().view().animals.iter().filter_map(|a| Some((a.id, a.founder?))).collect();
    for (g, _) in lineages {
        for (k, name) in [(true, "young"), (false, "grown")] {
            let ts: Vec<&Track> = tracks
                .iter()
                .filter(|(id, t)| ids.get(id) == Some(&g) && t.young == k && t.ticks > 600)
                .map(|(_, t)| t)
                .collect();
            let h = |t: &Track| t.ticks as f64 * dt / 3600.0;
            let n = |t: &Track| t.ticks as f64;
            println!("== {g:?} {name}: {} bodies tracked", ts.len());
            println!("  body at start: {}", q(ts.iter().map(|t| t.body0).collect()));
            println!("  intake / gut ceiling: {}", q(ts.iter().map(|t| t.eaten / t.gut_max).collect()));
            println!("  specific growth per h: {}", q(ts.iter().map(|t| (t.body1 / t.body0).ln() / h(t)).collect()));
            println!("  stomach fullness (mean): {}", q(ts.iter().map(|t| t.full / n(t)).collect()));
            println!("  reserve fullness (mean): {}", q(ts.iter().map(|t| t.reserve_fullness / n(t)).collect()));
            println!("  eating latch share: {}", q(ts.iter().map(|t| t.eating as f64 / n(t)).collect()));
            println!("  asleep share: {}", q(ts.iter().map(|t| t.asleep as f64 / n(t)).collect()));
            println!("  cropping share: {}", q(ts.iter().map(|t| t.cropping as f64 / n(t)).collect()));
            println!("  walking share: {}", q(ts.iter().map(|t| t.walking as f64 / n(t)).collect()));
            if g == Founder::RippleSnail {
                println!("  edible film under it (mean): {}", q(ts.iter().map(|t| t.film_here / n(t)).collect()));
            }
        }
    }
    let film1 = film_report(&sim, "at end");
    println!("film change over {minutes} min: {:+.3}", film1 - film0);
}
