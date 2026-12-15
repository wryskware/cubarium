//! YOUNG-FOOD probe: where a young ripple-snail or capgnawer spends its time, and what food
//! it can sense, against the grown of its lineage. Loads each checkpoint given, steps it a
//! few sim-minutes, and per body and tick sorts its time into: asleep, hiding (retracted
//! or hunkered), fleeing, sated (eating latch off), travelling (latch on, moving), feeding
//! (latch on, still, a bite in the last 2 s) and waiting (latch on, still, no bite). It
//! measures intake against the gut's ceiling over all its time and over its feeding time
//! only, and the gaps between feeding bouts. Every 10 s it reads the food round each body:
//! the capgnawer's glowcaps (edible caps and mycelium, induced defence, other capgnawers
//! at them), the snail's film (edible film on sites within reach, in water or ashore).
//! At each load it also reads the film in water and on land, the film ledger (cumulative,
//! so successive checkpoints difference into a budget: produced, respired, died, grazed),
//! and round each snail the water film within 1 m and the nearest water face worth a walk.
//! `minutes` 0 loads and reads only.
//!
//! cargo run --release -p cubarium --example young_food_probe -- <minutes> <threads> <ckpt dir>...
use cubarium_voxel_fauna::{Food, Founder, State, Steer, TICK_HZ};
use cubarium_voxel_flora::{FilmWet, Species};
use cubarium_voxel_sim::{Sim, SimConfig};
use std::collections::HashMap;

const CATS: [&str; 7] = ["asleep", "hiding", "fleeing", "sated", "travel", "feeding", "waiting"];

#[derive(Default, Clone)]
struct Track {
    founder: Option<Founder>,
    young: bool,
    ticks: u64,
    cat: [u64; 7],
    eaten: f64,
    ceiling: f64,
    eaten_feeding: f64,
    ceiling_feeding: f64,
    last_bite: Option<u64>,
    in_bout: bool,
    bout_end: Option<u64>,
    gaps_s: Vec<f64>,
    stomach: f64,
    // per category: steer name -> ticks; ashore ticks; thirsty ticks
    steer: HashMap<(usize, String), u64>,
    ashore: [u64; 7],
    wait_fwd: u64,
    wait_turn: u64,
    wait_since: Option<(u64, f64, f64)>,
    waits: Vec<(f64, f64)>,
    thirsty: [u64; 7],
}

#[derive(Default)]
struct Sense {
    // per sample, per class
    none_near: u64,
    rich_near: u64,
    samples: u64,
    mouth_stock: Vec<f64>,
    best_near: Vec<f64>,
    rich_dist: Vec<f64>,
    rich_dy: Vec<f64>,
    crowd_at_mouth: Vec<f64>,
    defence: Vec<f64>,
    offer: Vec<f64>,
    in_water: u64,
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

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let minutes: u64 = args[1].parse().expect("minutes");
    let threads: usize = args[2].parse().expect("threads");
    cubarium_voxel::set_thread_override(threads);
    let dt = 1.0 / TICK_HZ as f64;
    let lineages = [(Founder::RippleSnail, Food::Film), (Founder::Capgnawer, Food::CapTissue)];
    let mut tracks: HashMap<(usize, u64), Track> = HashMap::new();
    let mut senses: HashMap<(Founder, bool), Sense> = HashMap::new();
    let mut world_lines = Vec::new();
    for (ci, dir) in args[3..].iter().enumerate() {
        let saved = cubarium_voxel_sim::saved::load(std::path::Path::new(dir), &[]).expect("load");
        let minute0 = saved.minute;
        let mut sim = Sim::ambient(saved.world, saved.flora, saved.fauna, SimConfig::experiment());
        if ci == 0 {
            for (g, food) in lineages {
                let phys = *sim.fauna().config().founder(g);
                let sc = phys.core;
                println!(
                    "{g:?}: body_max {:.4} birth_body {:.4} floor {} K {} b {:.3e} k {} tau {:.1} e {} give_up {:?}/{} graze_give_up {:?}",
                    sc.body_max,
                    sc.birth_body,
                    sc.growth_reserve_floor,
                    phys.bite_half_stock_for(food),
                    phys.gut.bite_per_body_s,
                    phys.gut.stomach_k,
                    phys.gut.digestion_s[food.index()],
                    phys.gut.mass_exponent,
                    phys.give_up_fraction,
                    sim.fauna().config().teachers.give_up_fraction,
                    phys.amphibious.map(|a| a.graze_give_up),
                );
            }
        }
        // The world's glowcap and film stock at load.
        {
            let fv = sim.flora().view();
            let k = sim.fauna().config().founder(Founder::Capgnawer).bite_half_stock_for(Food::CapTissue);
            let caps: Vec<f64> = fv
                .stands
                .iter()
                .filter(|s| s.species == Species::Glowcap)
                .map(|s| fv.edible_foliage(s) + fv.edible_mycelium_at(s.site))
                .collect();
            let rich = caps.iter().filter(|&&e| e > k).count();
            let total: f64 = caps.iter().sum();
            let film: f64 = fv.film_sites().map(|(s, _)| fv.edible_film_at(s)).sum();
            let n = |g: Founder, young: bool| {
                sim.fauna()
                    .view()
                    .animals
                    .iter()
                    .filter(|a| a.founder == Some(g))
                    .filter(|a| (a.body < sim.fauna().config().founder(g).core.birth_body) == young)
                    .count()
            };
            let sun = sim.world().weather().sun();
            world_lines.push(format!(
                "m{minute0}: daylight {:.2}; glowcaps {} (edible > K {rich}), edible caps+mycelium {total:.4}; edible film {film:.3}; snails young {} grown {}; capgnawers young {} grown {}",
                sun.daylight,
                caps.len(),
                n(Founder::RippleSnail, true),
                n(Founder::RippleSnail, false),
                n(Founder::Capgnawer, true),
                n(Founder::Capgnawer, false),
            ));
        }
        // Load-time snapshot: the film in water and on land, and round each snail.
        {
            let flv = sim.flora().view();
            let wv = sim.world().view();
            let fc = flv.config;
            let v = wv.config.voxel_m;
            let cap = fc.film_capacity_per_m2 * v * v;
            let ring = wv.config.wrap_m();
            let mut water = (0.0f64, 0usize, 0usize);
            let mut land = (0.0f64, 0usize, 0usize);
            let mut sites: Vec<(f64, f64, f64, f64, bool)> = Vec::new();
            let mut mineral_short = 0usize;
            let mut water_fill: Vec<f64> = Vec::new();
            for (site, _) in flv.film_sites() {
                let e = flv.edible_film_at(site);
                let wet = matches!(cubarium_voxel_flora::film_wet(&wv, fc, i64::from(site.x), site.y, site.z), FilmWet::Under(_));
                if wet {
                    let mineral = flv.ground_at(site).map_or(0.0, |g| g.mineral);
                    mineral_short += usize::from(mineral / fc.film_n_tissue.max(1e-12) < 0.1 * cap);
                    water_fill.push(flv.film_at(site) / cap);
                }
                let t = if wet { &mut water } else { &mut land };
                t.0 += e;
                t.1 += 1;
                t.2 += usize::from(e >= 0.5 * cap);
                sites.push(((f64::from(site.x) + 0.5) * v, (f64::from(site.z) + 0.5) * v, f64::from(site.y) * v, e, wet));
            }
            let phys = *sim.fauna().config().founder(Founder::RippleSnail);
            let mut rows: Vec<String> = Vec::new();
            for young in [true, false] {
                let bodies: Vec<_> = sim
                    .fauna()
                    .view()
                    .animals
                    .iter()
                    .filter(|a| a.founder == Some(Founder::RippleSnail) && (a.body < phys.core.birth_body) == young)
                    .copied()
                    .collect();
                let n = bodies.len().max(1) as f64;
                let ashore = bodies.iter().filter(|a| a.mobility.ashore).count() as f64 / n;
                let fill: Vec<f64> = bodies.iter().map(|a| a.stomach.pools.iter().map(|p| p.organic).sum::<f64>() / phys.gut.capacity(a.body).max(1e-12)).collect();
                let mut near_w = Vec::new();
                let mut near_worth = Vec::new();
                let mut ashore_worth = Vec::new();
                for a in &bodies {
                    let mut sum_w = 0.0;
                    let mut best: Option<f64> = None;
                    for &(x, z, y, e, wet) in &sites {
                        let d = (ring.dist2((a.pose.x, a.pose.z), (x, z)) + (y - a.pose.y_m).powi(2)).sqrt();
                        if wet && d <= 1.0 {
                            sum_w += e;
                        }
                        if wet && e >= 0.5 * cap {
                            best = Some(best.map_or(d, |b: f64| b.min(d)));
                        }
                    }
                    near_w.push(sum_w / cap);
                    let b = best.unwrap_or(f64::INFINITY);
                    near_worth.push(b);
                    if a.mobility.ashore {
                        ashore_worth.push(b);
                    }
                }
                rows.push(format!(
                    "    snails {}: n {} ashore {:.2}; stomach fill {}; water film within 1 m (site capacities) {}; nearest water face >= 0.5 cap (m) {}; same, ashore ones {}",
                    if young { "young" } else { "grown" },
                    bodies.len(),
                    ashore,
                    q(fill),
                    q(near_w),
                    q(near_worth),
                    q(ashore_worth)
                ));
            }
            let fl = flv.ledger;
            world_lines.push(format!("  m{minute0} water film sites: mineral short of 0.1 cap regrowth {mineral_short}; film / capacity {}", q(water_fill.clone())));
            world_lines.push(format!(
                "  m{minute0} film ledger (cumulative): produced {:.4} respired {:.4} to_litter {:.4} consumed {:.4}",
                fl.film_produced, fl.film_respired, fl.film_to_litter, fl.film_consumed
            ));
            world_lines.push(format!(
                "  m{minute0} film: water {:.3} over {} sites ({} >= 0.5 cap), land {:.3} over {} sites ({} >= 0.5 cap); site capacity {cap:.5}",
                water.0, water.1, water.2, land.0, land.1, land.2
            ));
            world_lines.extend(rows);
        }
        let l0 = sim.fauna().view().ledger.clone();
        let fill_of = |sim: &Sim, g: Founder| {
            let v: Vec<f64> = sim
                .fauna()
                .view()
                .animals
                .iter()
                .filter(|a| a.founder == Some(g))
                .map(|a| {
                    let gut = sim.fauna().config().founder(g).gut;
                    a.stomach.pools.iter().map(|p| p.organic).sum::<f64>() / gut.capacity(a.body).max(1e-12)
                })
                .collect();
            v.iter().sum::<f64>() / v.len().max(1) as f64
        };
        let fill0 = [fill_of(&sim, Founder::RippleSnail), fill_of(&sim, Founder::Capgnawer)];
        let mut pred = [0.0f64; 2];
        let mut ate_sum = [0.0f64; 2];
        let ticks = minutes * 60 * TICK_HZ as u64;
        let sample_every = 10 * TICK_HZ as u64;
        for t in 0..ticks {
            let before: HashMap<u64, f64> = sim
                .fauna()
                .view()
                .animals
                .iter()
                .filter_map(|a| {
                    let g = a.founder?;
                    lineages.iter().find(|(l, _)| *l == g)?;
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
                    let li = if g == Founder::RippleSnail { 0 } else { 1 };
                    pred[li] += digested;
                    Some((a.id, held - digested))
                })
                .collect();
            sim.step();
            let fauna = sim.fauna();
            let fv = fauna.view();
            let flv = sim.flora().view();
            let wv = sim.world().view();
            let voxel_m = wv.config.voxel_m;
            let ring = wv.config.wrap_m();
            let sample = t % sample_every == 0;
            let stays: HashMap<u64, Option<f64>> =
                if sample { fauna.forage_stays().into_iter().map(|(id, _, r)| (id, r)).collect() } else { HashMap::new() };
            for a in fv.animals.iter() {
                let Some(g) = a.founder else { continue };
                let Some((_, food)) = lineages.iter().find(|(l, _)| *l == g) else { continue };
                let Some(pre) = before.get(&a.id) else { continue };
                let phys = fauna.config().founder(g);
                let sc = phys.core;
                let young = a.body < sc.birth_body;
                let tr = tracks.entry((ci, a.id)).or_insert(Track { founder: Some(g), young, ..Track::default() });
                if young != tr.young {
                    continue;
                }
                let now: f64 = a.stomach.pools.iter().map(|p| p.organic).sum();
                let ate = (now - pre).max(0.0);
                ate_sum[if g == Founder::RippleSnail { 0 } else { 1 }] += now - pre;
                let speed = phys.gut.throughput_factor(a.body, sc.body_max);
                let ceil = phys.gut.capacity(a.body) * speed / phys.gut.digestion_s[food.index()] * dt;
                if ate > 1e-15 {
                    tr.last_bite = Some(t);
                }
                let moving = matches!(a.state, State::Walking | State::Climbing);
                let steer = fauna.steer_of(a.id);
                let bit_lately = tr.last_bite.is_some_and(|b| t.saturating_sub(b) <= 2 * TICK_HZ as u64);
                let cat = if a.rest.is_some() || a.state == State::Asleep {
                    0
                } else if a.mobility.retract_ticks > 0 || a.hunkered {
                    1
                } else if steer == Some(Steer::Flee) {
                    2
                } else if !a.eating {
                    3
                } else if moving {
                    4
                } else if bit_lately {
                    5
                } else {
                    6
                };
                if cat == 6 {
                    let h = a.founder_state.held;
                    tr.wait_fwd += u64::from(h.forward > 0.5);
                    tr.wait_turn += u64::from(h.turn.abs() > 0.1);
                    if tr.wait_since.is_none() {
                        tr.wait_since = Some((t, a.pose.x, a.pose.z));
                    }
                } else if let Some((t0, x0, z0)) = tr.wait_since.take() {
                    let d = wv.config.wrap_m().dist2((x0, z0), (a.pose.x, a.pose.z)).sqrt();
                    tr.waits.push(((t - t0) as f64 * dt, d));
                }
                tr.cat[cat] += 1;
                *tr.steer.entry((cat, format!("{:?}", steer))).or_default() += 1;
                tr.ashore[cat] += u64::from(a.mobility.ashore);
                tr.thirsty[cat] += u64::from(a.mobility.thirsty);
                tr.ticks += 1;
                tr.eaten += ate;
                tr.ceiling += ceil;
                tr.stomach += now / phys.gut.capacity(a.body).max(1e-12);
                if cat == 5 {
                    tr.eaten_feeding += ate;
                    tr.ceiling_feeding += ceil;
                    if !tr.in_bout {
                        if let Some(e) = tr.bout_end {
                            tr.gaps_s.push((t - e) as f64 * dt);
                        }
                        tr.in_bout = true;
                    }
                } else if tr.in_bout {
                    tr.in_bout = false;
                    tr.bout_end = Some(t);
                }
                if !sample || cat == 0 {
                    continue;
                }
                // What it senses round it.
                let s = senses.entry((g, young)).or_default();
                s.samples += 1;
                if let Some(Some(r)) = stays.get(&a.id) {
                    s.offer.push(*r);
                }
                let here = (a.pose.x, a.pose.z);
                let k = phys.bite_half_stock_for(*food);
                let dist = |site: cubarium_voxel_flora::Site| {
                    let c = ((f64::from(site.x) + 0.5) * voxel_m, (f64::from(site.z) + 0.5) * voxel_m);
                    let d2 = ring.dist2(here, c);
                    let dy = f64::from(site.y) * voxel_m - a.pose.y_m;
                    ((d2 + dy * dy).sqrt(), dy)
                };
                if g == Founder::Capgnawer {
                    let r = 1.5;
                    let mut best = 0.0f64;
                    let mut rich: Option<(f64, f64)> = None;
                    let mut mouth: Option<(f64, f64, f64, cubarium_voxel_flora::Site)> = None;
                    for st in flv.stands.iter().filter(|s| s.species == Species::Glowcap) {
                        let (d, dy) = dist(st.site);
                        if d > r {
                            continue;
                        }
                        let e = flv.edible_foliage(st) + flv.edible_mycelium_at(st.site);
                        best = best.max(e);
                        if e > k && rich.is_none_or(|(rd, _)| d < rd) {
                            rich = Some((d, dy));
                        }
                        if mouth.is_none_or(|(md, ..)| d < md) {
                            mouth = Some((d, e, st.defence, st.site));
                        }
                    }
                    if best <= 0.0 {
                        s.none_near += 1;
                    }
                    s.best_near.push(best / k);
                    if let Some((d, dy)) = rich {
                        s.rich_near += 1;
                        s.rich_dist.push(d);
                        s.rich_dy.push(dy);
                    }
                    if let Some((d, e, def, site)) = mouth.filter(|m| m.0 < 0.4) {
                        let _ = d;
                        s.mouth_stock.push(e / k);
                        s.defence.push(def);
                        let crowd = fv
                            .animals
                            .iter()
                            .filter(|b| b.id != a.id && b.founder == Some(Founder::Capgnawer))
                            .filter(|b| {
                                let c = ((f64::from(site.x) + 0.5) * voxel_m, (f64::from(site.z) + 0.5) * voxel_m);
                                ring.dist2((b.pose.x, b.pose.z), c).sqrt() < 0.4
                            })
                            .count();
                        s.crowd_at_mouth.push(crowd as f64);
                    }
                } else {
                    let fc = flv.config;
                    let cap = fc.film_capacity_per_m2 * voxel_m * voxel_m;
                    let give_up = phys.amphibious.map_or(0.3, |a| a.graze_give_up) * cap;
                    let r = phys.amphibious.map_or(1.0, |a| a.graze_search_m);
                    let mut best = 0.0f64;
                    let mut rich: Option<(f64, f64)> = None;
                    for (site, _) in flv.film_sites() {
                        let (d, dy) = dist(site);
                        if d > r {
                            continue;
                        }
                        let e = flv.edible_film_at(site);
                        best = best.max(e);
                        if e >= give_up && rich.is_none_or(|(rd, _)| d < rd) {
                            rich = Some((d, dy));
                        }
                    }
                    if best <= 0.0 {
                        s.none_near += 1;
                    }
                    s.best_near.push(best / k);
                    if let Some((d, dy)) = rich {
                        s.rich_near += 1;
                        s.rich_dist.push(d);
                        s.rich_dy.push(dy);
                    }
                    s.mouth_stock.push(flv.edible_film_at(a.site) / k);
                    let crowd = fv
                        .animals
                        .iter()
                        .filter(|b| b.id != a.id && b.founder == Some(Founder::RippleSnail) && b.site == a.site)
                        .count();
                    s.crowd_at_mouth.push(crowd as f64);
                    if matches!(
                        cubarium_voxel_flora::film_wet(&wv, fc, i64::from(a.site.x), a.site.y, a.site.z),
                        FilmWet::Under(_)
                    ) {
                        s.in_water += 1;
                    }
                }
            }
        }
        let l1 = &sim.fauna().view().ledger;
        for (li, g) in [Founder::RippleSnail, Founder::Capgnawer].into_iter().enumerate() {
            let k = g.index();
            world_lines.push(format!(
                "  m{minute0} {g:?} ledger: swallowed {:.5} digested {:.5}; probe: intake {:.5} predicted digestion {:.5}; stomach fill {:.3} -> {:.3}",
                l1.swallowed_by_founder[k] - l0.swallowed_by_founder[k],
                l1.digested_by_founder[k] - l0.digested_by_founder[k],
                ate_sum[li],
                pred[li],
                fill0[li],
                fill_of(&sim, g)
            ));
        }
    }
    for line in &world_lines {
        println!("{line}");
    }
    for (g, _) in lineages {
        for young in [true, false] {
            let ts: Vec<&Track> = tracks.values().filter(|t| t.young == young && t.ticks > 600 && t.ceiling > 0.0 && t.founder == Some(g)).collect();
            let name = if young { "young" } else { "grown" };
            let total: u64 = ts.iter().map(|t| t.ticks).sum();
            println!("== {g:?} {name}: {} bodies, {:.1} body-h", ts.len(), total as f64 * dt / 3600.0);
            let shares: Vec<String> = CATS
                .iter()
                .enumerate()
                .map(|(i, c)| format!("{c} {:.3}", ts.iter().map(|t| t.cat[i]).sum::<u64>() as f64 / total.max(1) as f64))
                .collect();
            println!("  time: {}", shares.join(", "));
            for (ci, c) in CATS.iter().enumerate() {
                let n: u64 = ts.iter().map(|t| t.cat[ci]).sum();
                if n == 0 {
                    continue;
                }
                let mut by: HashMap<String, u64> = HashMap::new();
                for t in &ts {
                    for ((k, st), v) in &t.steer {
                        if *k == ci {
                            *by.entry(st.clone()).or_default() += v;
                        }
                    }
                }
                let mut by: Vec<_> = by.into_iter().collect();
                by.sort_by(|a, b| b.1.cmp(&a.1));
                let top: Vec<String> = by.iter().take(4).map(|(k, v)| format!("{k} {:.2}", *v as f64 / n as f64)).collect();
                println!(
                    "    {c}: ashore {:.2}, thirsty {:.2}; steer {}",
                    ts.iter().map(|t| t.ashore[ci]).sum::<u64>() as f64 / n as f64,
                    ts.iter().map(|t| t.thirsty[ci]).sum::<u64>() as f64 / n as f64,
                    top.join(", ")
                );
            }
            let wn: u64 = ts.iter().map(|t| t.cat[6]).sum();
            println!(
                "  waiting: held forward {:.2}, turning {:.2}; stalls (s): {}; moved over a stall (m): {}",
                ts.iter().map(|t| t.wait_fwd).sum::<u64>() as f64 / wn.max(1) as f64,
                ts.iter().map(|t| t.wait_turn).sum::<u64>() as f64 / wn.max(1) as f64,
                q(ts.iter().flat_map(|t| t.waits.iter().map(|w| w.0)).collect()),
                q(ts.iter().flat_map(|t| t.waits.iter().map(|w| w.1)).collect())
            );
            println!("  intake / ceiling, all time: {}", q(ts.iter().map(|t| t.eaten / t.ceiling).collect()));
            println!(
                "  intake / ceiling, while feeding: {}",
                q(ts.iter().filter(|t| t.ceiling_feeding > 0.0).map(|t| t.eaten_feeding / t.ceiling_feeding).collect())
            );
            println!("  pooled intake / ceiling: all {:.3}, feeding {:.3}", ts.iter().map(|t| t.eaten).sum::<f64>() / ts.iter().map(|t| t.ceiling).sum::<f64>(), ts.iter().map(|t| t.eaten_feeding).sum::<f64>() / ts.iter().map(|t| t.ceiling_feeding).sum::<f64>().max(1e-30));
            println!("  stomach fill: {}", q(ts.iter().map(|t| t.stomach / t.ticks as f64).collect()));
            println!("  gaps between feeding bouts, s: {}", q(ts.iter().flat_map(|t| t.gaps_s.iter().copied()).collect()));
            if let Some(s) = senses.get(&(g, young)) {
                let n = s.samples.max(1) as f64;
                println!(
                    "  sense ({} samples): no food in range {:.3}, food over K in range {:.3}, in water {:.3}",
                    s.samples,
                    s.none_near as f64 / n,
                    s.rich_near as f64 / n,
                    s.in_water as f64 / n
                );
                println!("  best food in range / K: {}", q(s.best_near.clone()));
                println!("  mouth stock / K: {}", q(s.mouth_stock.clone()));
                println!("  nearest rich food, m: {}; its dy, m: {}", q(s.rich_dist.clone()), q(s.rich_dy.clone()));
                println!("  others at its mouth: {}", q(s.crowd_at_mouth.clone()));
                if !s.defence.is_empty() {
                    println!("  defence of its cap: {}", q(s.defence.clone()));
                }
                println!("  trailing patch offer: {}", q(s.offer.clone()));
            }
        }
    }
}
