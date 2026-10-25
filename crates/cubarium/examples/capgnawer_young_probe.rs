//! CAPGNAWER-STAGE probe: load a staged checkpoint and watch the capgnawers for a few
//! sim-minutes, young (under `birth_body`) and grown apart. For each class it prints what
//! limits a body's growth: its intake against its gut's ceiling (stomach capacity over
//! digestion, the throughput factor in), the share of ticks its eating latch is on, asleep,
//! cropping or walking, the edible caps of the nearest capped glowcap and the distance to it,
//! the crowd of capgnawers within a metre, and its specific growth rate per hour.
//!
//! cargo run --release -p cubarium --example capgnawer_young_probe -- <ckpt dir> [minutes] [threads]
use cubarium_voxel_fauna::{Food, Founder, State, TICK_HZ};
use cubarium_voxel_flora::Species;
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
    let g = Founder::Capgnawer;
    let phys = *sim.fauna().config().founder(g);
    let sc = phys.core;
    let voxel_m = sim.world().config().voxel_m;
    let width = i64::from(sim.world().config().width);
    let dt = 1.0 / TICK_HZ as f64;
    let tau_cap = phys.gut.digestion_s[Food::CapTissue.index()];
    println!(
        "loaded minute {minute0}; capgnawer body_min {:.4} birth_body {:.4} body_max {:.4}; growth_max {:.3e}/s; upkeep {:.3e}/body/s; \
         cap yield {}; stomach_k {} cap tau {tau_cap:.1}s mass_exponent {}; bite_half_stock {}; lifespan median {:.1} h",
        sc.body_min,
        sc.birth_body,
        sc.body_max,
        sc.growth_max_per_s,
        sc.maintenance_per_s,
        phys.yield_for(Food::CapTissue),
        phys.gut.stomach_k,
        phys.gut.mass_exponent,
        sc.bite_half_stock,
        sc.lifespan_median_s / 3600.0,
    );
    let ticks = minutes * 60 * TICK_HZ as u64;
    let mut tracks: HashMap<u64, Track> = HashMap::new();
    let mut caps: Vec<(cubarium_voxel_flora::Site, f64, u64)> = Vec::new();
    let mut samples: [Vec<(f64, f64, f64, f64)>; 2] = [Vec::new(), Vec::new()];
    for t in 0..ticks {
        if t % (60 * TICK_HZ as u64) == 0 {
            let fv = sim.flora().view();
            caps = fv
                .stands
                .iter()
                .filter(|s| s.species == Species::Glowcap && fv.edible_foliage(s) > 0.0)
                .map(|s| (s.site, fv.edible_foliage(s), s.id))
                .collect();
        }
        // Each body's stomach before the tick and what first-order digestion takes of it this
        // tick (organic · dt / τ per class, τ shortened by the throughput factor), so the
        // tick's intake is the stomach's change plus that.
        let before: Vec<(u64, f64)> = sim
            .fauna()
            .view()
            .animals
            .iter()
            .filter(|a| a.founder == Some(g))
            .map(|a| {
                let speed = phys.gut.throughput_factor(a.body, sc.body_max);
                let held: f64 = a.stomach.pools.iter().map(|p| p.organic).sum();
                let digested: f64 = Food::ALL
                    .iter()
                    .map(|f| {
                        let tau = phys.gut.digestion_s[f.index()] / speed;
                        let o = a.stomach.pools[f.index()].organic;
                        if tau > 0.0 { (o * dt / tau).min(o) } else { o }
                    })
                    .sum();
                (a.id, held - digested)
            })
            .collect();
        sim.step();
        let sample = t % (TICK_HZ as u64 * 10) == 0;
        let fv = sim.fauna().view();
        let mine: Vec<_> = fv.animals.iter().filter(|a| a.founder == Some(g)).collect();
        for a in &mine {
            let Some((_, pre)) = before.iter().find(|(id, _)| *id == a.id) else { continue };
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
            tr.gut_max += phys.gut.capacity(a.body) * speed / tau_cap * dt;
            tr.eating += u64::from(a.eating);
            tr.asleep += u64::from(a.state == State::Asleep);
            tr.cropping += u64::from(a.state == State::Cropping);
            tr.walking += u64::from(matches!(a.state, State::Walking | State::Climbing));
            if sample {
                let (mut best, mut stock, mut near) = (f64::INFINITY, 0.0, 0u64);
                for (c, e, id) in &caps {
                    let mut dx = (i64::from(c.x) - i64::from(a.site.x)).abs();
                    dx = dx.min(width - dx);
                    let dy = i64::from(c.y) - i64::from(a.site.y);
                    let dz = i64::from(c.z) - i64::from(a.site.z);
                    let d = ((dx * dx + dy * dy + dz * dz) as f64).sqrt() * voxel_m;
                    if d < best {
                        best = d;
                        stock = *e;
                        near = *id;
                    }
                }
                let crowd = mine
                    .iter()
                    .filter(|b| b.id != a.id)
                    .filter(|b| {
                        let mut dx = (b.pose.x - a.pose.x).abs();
                        dx = dx.min(width as f64 * voxel_m - dx);
                        let dz = b.pose.z - a.pose.z;
                        (dx * dx + dz * dz).sqrt() <= 1.0
                    })
                    .count() as f64;
                let fl = sim.flora().view();
                let defence = fl.stands.iter().find(|s| s.id == near).map_or(f64::NAN, |s| s.defence);
                samples[usize::from(!(a.body < sc.birth_body))].push((best, stock, crowd, defence));
            }
        }
    }
    let q = |mut v: Vec<f64>| -> String {
        v.retain(|x| x.is_finite());
        if v.is_empty() {
            return "none".into();
        }
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let p = |f: f64| v[((v.len() - 1) as f64 * f) as usize];
        format!("n {} p10 {:.4} p50 {:.4} p90 {:.4}", v.len(), p(0.1), p(0.5), p(0.9))
    };
    for (k, name) in [(true, "young"), (false, "grown")] {
        let ts: Vec<&Track> = tracks.values().filter(|t| t.young == k && t.ticks > 600).collect();
        let h = |t: &Track| t.ticks as f64 * dt / 3600.0;
        println!("== {name}: {} bodies tracked", ts.len());
        println!("  body at start: {}", q(ts.iter().map(|t| t.body0).collect()));
        println!("  intake / gut ceiling: {}", q(ts.iter().map(|t| t.eaten / t.gut_max).collect()));
        println!("  intake per body per h: {}", q(ts.iter().map(|t| t.eaten / h(t) / (0.5 * (t.body0 + t.body1))).collect()));
        println!("  specific growth per h: {}", q(ts.iter().map(|t| (t.body1 / t.body0).ln() / h(t)).collect()));
        println!("  stomach fullness (mean): {}", q(ts.iter().map(|t| t.full / t.ticks as f64).collect()));
        println!("  eating latch share: {}", q(ts.iter().map(|t| t.eating as f64 / t.ticks as f64).collect()));
        println!("  asleep share: {}", q(ts.iter().map(|t| t.asleep as f64 / t.ticks as f64).collect()));
        println!("  cropping share: {}", q(ts.iter().map(|t| t.cropping as f64 / t.ticks as f64).collect()));
        println!("  walking share: {}", q(ts.iter().map(|t| t.walking as f64 / t.ticks as f64).collect()));
        let s = &samples[usize::from(!k)];
        println!("  distance to nearest capped glowcap, m: {}", q(s.iter().map(|x| x.0).collect()));
        println!("  edible caps on it: {}", q(s.iter().map(|x| x.1).collect()));
        println!("  induced defence of that glowcap: {}", q(s.iter().filter(|x| x.0 <= 0.25).map(|x| x.3).collect()));
        println!("  capgnawers within 1 m: {}", q(s.iter().map(|x| x.2).collect()));
    }
    let fv = sim.flora().view();
    let all: Vec<f64> = fv.stands.iter().filter(|s| s.species == Species::Glowcap).map(|s| fv.edible_foliage(s)).collect();
    println!("glowcaps {} (holding caps {}); edible caps per glowcap: {}", all.len(), caps.len(), q(all));
    let d: Vec<f64> = fv.stands.iter().filter(|s| s.species == Species::Glowcap).map(|s| s.defence).collect();
    println!("induced defence over all glowcaps: {}", q(d));
}
