//! `glowcap_feed_probe`: what keeps roofed glowcaps alive. Read only on the save: it loads
//! a copy into memory, steps the plant layer alone on its own clock (the world's tick moved
//! by hand, no water, weather or animals), and writes, for a sample of glowcaps under a
//! roof, one row per plant step of each: its stocks, its face's and its mycelium box's dead
//! pools before and after the tick it stepped on, and the layer's ledger lines that tick.
//!
//! ```text
//! cargo run --release -p cubarium --example glowcap_feed_probe -- --save DIR --out DIR \
//!     [--config FILE] [--n 40] [--rounds 200] [--threads 8] [--no-spores]
//! ```
//!
//! `--no-spores` sets the glowcap's `propagule_rate` to 0 in the loaded layer's config (in
//! memory only): the counterfactual with no spores sent, so none land as litter.
//!
//! Writes `steps.csv` (per tracked stand per plant step) and `rounds.csv` (per round of
//! `step_every` ticks: the roofed and open glowcaps' totals and the ledger lines).

use std::fmt::Write as _;
use std::path::PathBuf;

use anyhow::{Context, Result};
use cubarium::voxel::VoxelConfig;
use cubarium_voxel_flora::{FaceLayer, Flora, Site, Species, upkeep_factor};

#[derive(Clone, Copy, Default)]
struct Pools {
    face_litter: f64,
    face_dead_wood: f64,
    box_litter: f64,
    box_dead_wood: f64,
    box_film: f64,
    /// Material of every other stand whose site is in the box.
    box_others: f64,
    box_glowcaps: u32,
}

fn box_sites(site: Site, r: i64, up_down: i64, w: u32, h: u32, d: u32) -> Vec<Site> {
    let mut out = Vec::new();
    for dz in -r..=r {
        let z = site.z as i64 + dz;
        if z < 0 || z >= i64::from(d) {
            continue;
        }
        let y_lo = (i64::from(site.y) - up_down).max(0);
        let y_hi = (i64::from(site.y) + up_down).min(i64::from(h) - 1);
        for y in y_lo..=y_hi {
            for dx in -r..=r {
                let x = (site.x as i64 + dx).rem_euclid(i64::from(w)) as u32;
                out.push(Site { x, y: y as u32, z: z as u32 });
            }
        }
    }
    out
}

fn pools(flora: &Flora, site: Site, sites: &[Site], me: u64) -> Pools {
    let fv = flora.view();
    let mut p = Pools::default();
    if let Some(g) = fv.ground_at(site) {
        p.face_litter = g.litter;
        p.face_dead_wood = g.dead_wood;
    }
    for &s in sites {
        if let Some(g) = fv.ground_at(s) {
            p.box_litter += g.litter;
            p.box_dead_wood += g.dead_wood;
        }
        p.box_film += fv.film_at(s);
        for st in fv.stands_on(s) {
            if st.id == me {
                continue;
            }
            p.box_others += st.material();
            if st.species == Species::Glowcap {
                p.box_glowcaps += 1;
            }
        }
    }
    p
}

/// One box site's state between ticks: its litter, its seed bank's organic matter, and the
/// material of the stands on it.
fn site_state(flora: &Flora, s: Site) -> [f64; 3] {
    let fv = flora.view();
    let (litter, bank) = fv.ground_at(s).map_or((0.0, 0.0), |g| (g.litter, g.seeds.iter().map(|c| c.organic).sum()));
    [litter, bank, fv.stands_on(s).iter().map(|st| st.material()).sum()]
}

fn main() -> Result<()> {
    let mut config = PathBuf::from("config/desktop/terrarium-512.toml");
    let (mut save, mut out) = (None::<PathBuf>, None::<PathBuf>);
    let (mut n_track, mut rounds, mut threads) = (40usize, 200u64, 8usize);
    let mut no_spores = false;
    let mut it = std::env::args().skip(1);
    while let Some(k) = it.next() {
        match k.as_str() {
            "--config" => config = it.next().context("--config FILE")?.into(),
            "--save" => save = Some(it.next().context("--save DIR")?.into()),
            "--out" => out = Some(it.next().context("--out DIR")?.into()),
            "--n" => n_track = it.next().context("--n N")?.parse()?,
            "--rounds" => rounds = it.next().context("--rounds N")?.parse()?,
            "--threads" => threads = it.next().context("--threads N")?.parse()?,
            "--no-spores" => no_spores = true,
            _ => anyhow::bail!("unknown argument {k}"),
        }
    }
    let cfg: VoxelConfig = toml::from_str(&std::fs::read_to_string(&config)?)?;
    let save = save.context("--save DIR")?;
    let out = out.context("--out DIR")?;
    std::fs::create_dir_all(&out)?;
    let prepared = cubarium_session::prepare_loaded(&cfg.sim, &save).map_err(anyhow::Error::msg)?;
    let (mut world, mut flora) = (prepared.world, prepared.flora);
    if no_spores {
        let mut c = flora.config().clone();
        c.species_mut(Species::Glowcap).propagule_rate = 0.0;
        flora.replace_config(c).map_err(anyhow::Error::msg)?;
    }
    let (w, h, d) = {
        let c = world.config();
        (c.width, c.height, c.depth)
    };
    // The highest solid cell of each column: a site is roofed when it is below it.
    let mut top = vec![0u32; (w * d) as usize];
    {
        let view = world.view();
        for z in 0..d {
            for x in 0..w {
                top[(z * w + x) as usize] =
                    (0..h).rev().find(|&y| view.is_solid(i64::from(x), y, z)).unwrap_or(0);
            }
        }
    }
    let roofed = |s: Site| top[(s.z * w + s.x) as usize] > s.y;
    let sc = flora.config().species(Species::Glowcap).clone();
    let step_every = u64::from(flora.config().step_every.max(1));
    let (r, ud) = (i64::from(sc.rooting_radius), i64::from(sc.substrate_reach_up_down));

    // The sample: every k-th roofed glowcap in stand order.
    let roofed_ids: Vec<(Site, u64)> = flora
        .view()
        .stands
        .iter()
        .filter(|s| s.species == Species::Glowcap && roofed(s.site))
        .map(|s| (s.site, s.id))
        .collect();
    let k = (roofed_ids.len() / n_track.max(1)).max(1);
    struct Track {
        site: Site,
        id: u64,
        sites: Vec<Site>,
        last: u64,
        before: Pools,
        alive: bool,
        /// Box-litter rises of at least 1e-4 between consecutive ticks: (count, sum).
        pulses: (u32, f64),
        /// Each box site's [`site_state`] after the last tick.
        state: Vec<[f64; 3]>,
    }
    // Litter rises of at least 1e-5 on one box site between ticks, by what fell: a seed
    // bank's organic matter that dropped, a stand on the site that lost material (a death or
    // a cure's shed), or neither (litter from elsewhere: a vine, a crop, a lost spore).
    let mut sources = [0.0f64; 3];
    let mut source_n = [0u64; 3];
    let mut tracks: Vec<Track> = roofed_ids
        .iter()
        .step_by(k)
        .take(n_track)
        .map(|&(site, id)| {
            let sites = box_sites(site, r, ud, w, h, d);
            let st = flora.view().stand_in(site, FaceLayer::Fungus).copied();
            Track { site, id, last: st.map_or(0, |s| s.last_step_tick), before: pools(&flora, site, &sites, id), state: sites.iter().map(|&s| site_state(&flora, s)).collect(), sites, alive: true, pulses: (0, 0.0) }
        })
        .collect();
    eprintln!("roofed glowcaps {}, tracking {}", roofed_ids.len(), tracks.len());

    let mut steps = String::from(
        "id,tick,dt,upkeep,wood,caps,reserve,mineral,moisture,light,\
         face_litter_before,face_litter_after,box_litter_before,box_litter_after,box_dead_wood_before,box_dead_wood_after,\
         box_film,box_others_before,box_others_after,box_glowcaps,\
         pulses_n,pulses_sum,shed_est,maint_est,glow_uptake_tick,glow_shed_tick,glow_respired_tick\n",
    );
    let mut round_csv = String::from(
        "round,tick,roofed_n,roofed_wood,roofed_caps,roofed_reserve,open_n,open_wood,open_caps,open_reserve,\
         roofed_litter,roofed_dead_wood,roofed_film,roofed_other_stands,\
         glow_uptake,glow_uptake_litter,glow_uptake_dead_wood,glow_shed,glow_respired,film_to_litter,film_produced,vine_litter,\
         deposited_in,seep_in,fixed_in,respired_out,births,deaths,\
         glow_propagule_funded,glow_propagule_landed,glow_seeds_landed,glow_seeds_lost,glow_seeds_died,glow_deaths\n",
    );
    // The layer's organic balance: its stocks against what its ledger says they should be.
    let balance = |f: &Flora| (f.view().organic(), f.view().ledger.expected_organic());
    let (o0, e0) = balance(&flora);
    let t0 = std::time::Instant::now();
    let total_ticks = rounds * step_every;
    let mut last_led = flora.view().ledger.clone();
    let mut round_led = last_led.clone();
    let gi = Species::Glowcap.index();
    for t in 0..total_ticks {
        world.advance_tick();
        flora.step_clocked(&mut world, threads);
        let led = flora.view().ledger.clone();
        let upkeep = upkeep_factor(world.life_temperature_c(), world.config().climate.temperature_c, flora.config().upkeep_q10);
        for tr in tracks.iter_mut().filter(|t| t.alive) {
            let fv = flora.view();
            let st = fv.stand_in(tr.site, FaceLayer::Fungus).copied().filter(|s| s.id == tr.id);
            let Some(st) = st else {
                tr.alive = false;
                writeln!(steps, "{},{},dead,,,,,,,,,,,,,,,,,,,,,,,,", tr.id, fv.tick)?;
                continue;
            };
            let after = pools(&flora, tr.site, &tr.sites, tr.id);
            for (j, &s) in tr.sites.iter().enumerate() {
                let now = site_state(&flora, s);
                let was = tr.state[j];
                let up = now[0] - was[0];
                if up >= 1e-5 {
                    let k = if was[1] - now[1] > 0.5 * up {
                        0
                    } else if was[2] - now[2] > 0.5 * up {
                        1
                    } else {
                        2
                    };
                    sources[k] += up;
                    source_n[k] += 1;
                }
                tr.state[j] = now;
            }
            let rise = after.box_litter - tr.before.box_litter;
            if rise >= 1e-4 {
                tr.pulses.0 += 1;
                tr.pulses.1 += rise;
            }
            if st.last_step_tick != tr.last {
                let dt = (st.last_step_tick - tr.last) as f64 * cubarium_voxel_flora::DT;
                tr.last = st.last_step_tick;
                let b = tr.before;
                writeln!(
                    steps,
                    "{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
                    tr.id, st.last_step_tick, dt, upkeep, st.wood, st.foliage, st.reserve, st.mineral, st.moisture, st.light,
                    b.face_litter, after.face_litter, b.box_litter, after.box_litter, b.box_dead_wood, after.box_dead_wood,
                    after.box_film, b.box_others, after.box_others, after.box_glowcaps,
                    tr.pulses.0, tr.pulses.1, sc.senescence * st.foliage * dt, sc.maintenance * upkeep * st.wood * dt,
                    led.substrate_uptake[gi] - last_led.substrate_uptake[gi],
                    led.shed_organic[gi] - last_led.shed_organic[gi],
                    led.stand_respired[gi] - last_led.stand_respired[gi],
                )?;
            }
            tr.before = after;
        }
        last_led = led;
        if (t + 1) % step_every == 0 {
            let fv = flora.view();
            let mut a = [0.0f64; 8];
            let (mut rn, mut on) = (0u64, 0u64);
            for s in fv.stands.iter() {
                if s.species == Species::Glowcap {
                    if roofed(s.site) {
                        rn += 1;
                        a[0] += s.wood;
                        a[1] += s.foliage;
                        a[2] += s.reserve;
                    } else {
                        on += 1;
                        a[3] += s.wood;
                        a[4] += s.foliage;
                        a[5] += s.reserve;
                    }
                } else if roofed(s.site) {
                    a[6] += s.material();
                }
            }
            let (mut rl, mut rd, mut rf) = (0.0, 0.0, 0.0);
            for g in fv.ground {
                if roofed(g.site) {
                    rl += g.litter;
                    rd += g.dead_wood;
                    rf += fv.film_at(g.site);
                }
            }
            let l = fv.ledger;
            let p = &round_led;
            writeln!(
                round_csv,
                "{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
                (t + 1) / step_every, fv.tick, rn, a[0], a[1], a[2], on, a[3], a[4], a[5], rl, rd, rf, a[6],
                l.substrate_uptake[gi] - p.substrate_uptake[gi],
                l.substrate_by_pool[1] - p.substrate_by_pool[1],
                l.substrate_by_pool[0] - p.substrate_by_pool[0],
                l.shed_organic[gi] - p.shed_organic[gi],
                l.stand_respired[gi] - p.stand_respired[gi],
                l.film_to_litter - p.film_to_litter,
                l.film_produced - p.film_produced,
                l.vine_litter - p.vine_litter,
                l.deposited_organic_in - p.deposited_organic_in,
                l.seep_organic_in - p.seep_organic_in,
                l.fixed_in - p.fixed_in,
                l.respired_out - p.respired_out,
                l.births - p.births,
                l.deaths - p.deaths,
                l.propagule_funded[gi] - p.propagule_funded[gi],
                l.propagule_landed[gi] - p.propagule_landed[gi],
                l.seeds_landed[gi] - p.seeds_landed[gi],
                l.seeds_lost[gi] - p.seeds_lost[gi],
                l.seeds_died[gi] - p.seeds_died[gi],
                l.deaths_by_cause.iter().map(|c| c[gi]).sum::<u64>() - p.deaths_by_cause.iter().map(|c| c[gi]).sum::<u64>(),
            )?;
            round_led = l.clone();
            if (t + 1) / step_every % 20 == 0 {
                eprintln!("round {} at {:.1} s", (t + 1) / step_every, t0.elapsed().as_secs_f64());
            }
        }
    }
    eprintln!(
        "box-site litter rises >= 1e-5 (tracked boxes, overlaps counted once per box): seed bank died {:.4e} ({}), stand on site lost material {:.4e} ({}), other {:.4e} ({})",
        sources[0], source_n[0], sources[1], source_n[1], sources[2], source_n[2]
    );
    let (o1, e1) = balance(&flora);
    eprintln!(
        "organic: stocks {o0:.9} -> {o1:.9} (change {:.3e}); ledger expects change {:.3e}; residual {:.3e}",
        o1 - o0,
        e1 - e0,
        (o1 - o0) - (e1 - e0)
    );
    std::fs::write(out.join("steps.csv"), steps)?;
    std::fs::write(out.join("rounds.csv"), round_csv)?;
    eprintln!("done in {:.1} s", t0.elapsed().as_secs_f64());
    Ok(())
}
