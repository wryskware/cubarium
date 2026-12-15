//! `mycelium_probe`: the glowcap's mycelium and troops (MYC-FIELD,
//! `design/glowcap-troops-plan-2026-12-14.md`, package 1's probe), in two modes.
//!
//! ```text
//! cargo run --release -p cubarium --example mycelium_probe -- --small [--out DIR] [--threads 4]
//! cargo run --release -p cubarium --example mycelium_probe -- --save DIR --out DIR \
//!     [--config FILE] [--days 6.5] [--threads 8] [--force] [--animals]
//! cargo run --release -p cubarium --example mycelium_probe -- --small --animals [--days 1] [--heads 6]
//! ```
//!
//! **`--animals`**: keep the save's own animals (the default runs with none) and write
//! `animals.csv` each quarter day ([`Eaters`]). With `--small`, the small world's three
//! networks under the whole sim with `--heads` capgnawers on the strip, for `--days`.
//!
//! **`--small`**: a hand-built 9 m x 3 m world at 0.125 m, the day clock off, the plant layer
//! alone on its clock (the world's tick moved by hand, never stepped, so the water holds still):
//! a littered strip in the open, a log, a sealed cave floor, and open ground with an overhang.
//! Networks are founded on the strip, the log and the cave; the soil is at field capacity for
//! `wet_days`, then every soil cell's water is withdrawn and one network is founded on the
//! open ground and one under the overhang for `dry_days`. Prints the strip's front speed, the
//! dry faces' loss times against their knobs, each flush's timing and the books. Under a
//! minute.
//!
//! **`--save`**: a copy of a game save at flora schema 50 (one with the glowcap as mycelium,
//! such as the converted "World 6 kept"). First, at t = 0, the wetness of the ground faces by
//! habitat (dark; littered floor, read as the shaded forest floor; open) and their areas; it
//! stops there when the littered floor's median wetness is under `dry_below` (the soil
//! regression of 12-11) unless `--force`. Then a quarter day of the save as it is (animals off,
//! for the plant step's timing), networks founded ([`Flora::found_mycelium`]) only when the
//! save holds none, and `--days` of the whole sim with animals off: every quarter day the
//! networks and their sizes,
//! mycelium and troops by habitat, the litter eaten, the books, and the timing. Writes
//! `t0.txt`, `quarters.csv`, `networks.csv` and `summary.txt` under `--out`.

use std::fmt::Write as _;
use std::path::PathBuf;
use std::time::Instant;

use anyhow::{Context, Result};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as WorldConfig, DT, Material, World};
use cubarium_voxel_fauna::{Fauna, Food, Founder};
use cubarium_voxel_flora::{Deposit, DepositKind, Flora, FloraConfig, Site, Species, face_wetness};

const V: f64 = 0.125;

fn residuals(f: &Flora) -> [f64; 3] {
    let v = f.view();
    [v.organic() - v.ledger.expected_organic(), v.mineral() - v.ledger.expected_mineral(), v.energy() - v.ledger.expected_energy()]
}

fn net_mass(f: &Flora, id: u32) -> (usize, f64) {
    let v = f.view();
    let mut n = (0usize, 0.0);
    for g in v.ground.iter().filter(|g| g.net == id) {
        n.0 += 1;
        n.1 += g.myc;
    }
    n
}

fn myc_at(f: &Flora, s: Site) -> f64 {
    f.view().ground_at(s).map_or(0.0, |g| g.myc)
}

// ------------------------------------------------------------------------------ animals

/// `--animals`: each quarter day, per lineage that eats cap tissue (the capgnawers), its heads,
/// births and deaths, intake per head split into troop caps and ground mycelium (kg dry, the
/// fauna's `eaten_by_founder_food` cap tissue less its `eaten_mycelium_by_founder`), the share of
/// heads on a face holding mycelium and under a troop, and the books (each layer's relative
/// organic residual, `Residuals::of`). Rows go to `animals.csv`.
struct Eaters {
    founders: Vec<Founder>,
    /// Per lineage: heads, deaths, caps eaten, mycelium eaten, at the last row.
    last: Vec<(usize, u64, f64, f64)>,
    rows: String,
}

impl Eaters {
    fn new(fauna: &Fauna) -> Eaters {
        let founders: Vec<Founder> =
            Founder::ALL.into_iter().filter(|&f| fauna.config().founder(f).diet.eats(Food::CapTissue)).collect();
        let last = founders.iter().map(|&f| Self::read(fauna, f)).collect();
        Eaters {
            founders,
            last,
            rows: String::from("day,lineage,heads,births,deaths,caps_kg_per_head,myc_kg_per_head,on_myc_share,under_troop_share,flora_resid_rel,fauna_resid_rel\n"),
        }
    }

    fn read(fauna: &Fauna, f: Founder) -> (usize, u64, f64, f64) {
        let l = &fauna.view().ledger;
        let heads = fauna.animals().iter().filter(|a| a.founder == Some(f)).count();
        let deaths: u64 = l.deaths_by_founder_cause[f.index()].iter().sum();
        let myc = l.eaten_mycelium_by_founder[f.index()];
        let caps = l.eaten_by_founder_food[f.index()][Food::CapTissue.index()] - myc;
        (heads, deaths, caps, myc)
    }

    fn row(&mut self, day: f64, world: &World, flora: &Flora, fauna: &Fauna) {
        let r = cubarium_voxel_sim::staged::Residuals::of(world, flora, fauna);
        let v = flora.view();
        for (k, &f) in self.founders.iter().enumerate() {
            let now = Self::read(fauna, f);
            let (h0, d0, c0, m0) = self.last[k];
            let deaths = now.1 - d0;
            let births = (now.0 + deaths as usize).saturating_sub(h0);
            let per = now.0.max(1) as f64;
            let (mut on_myc, mut under) = (0usize, 0usize);
            for a in fauna.animals().iter().filter(|a| a.founder == Some(f)) {
                on_myc += usize::from(v.ground_at(a.site).is_some_and(|g| g.myc > 0.0));
                under += usize::from(v.troop_at(a.site).is_some());
            }
            let _ = writeln!(
                self.rows,
                "{day:.2},{f:?},{},{births},{deaths},{:.6},{:.6},{:.3},{:.3},{:.3e},{:.3e}",
                now.0,
                (now.2 - c0) / per,
                (now.3 - m0) / per,
                on_myc as f64 / per,
                under as f64 / per,
                r.flora[0],
                r.fauna[0],
            );
            self.last[k] = now;
        }
    }
}

/// `--small --animals`: the small world's three networks (strip, log, cave) under the whole sim
/// for `days`, with `heads` capgnawers introduced over the littered strip, the soil wet; the
/// animal rows only (the plant-layer story is `--small` alone).
fn run_small_animals(out: Option<PathBuf>, threads: usize, days: f64, heads: u32) -> Result<()> {
    use cubarium_voxel_sim::{Sim, SimConfig};
    let world = small_world();
    let mut flora = small_flora(&world);
    for s in [Site { x: 3, y: 2, z: 12 }, Site { x: 32, y: 2, z: 8 }, Site { x: 44, y: 2, z: 8 }] {
        flora.found_network(&world, s).context("a small-world network founds")?;
    }
    let mut fauna = Fauna::new(cubarium_voxel_fauna::FaunaConfig::default());
    cubarium_voxel_sim::habitat::install_heuristics(&mut fauna);
    let mut placed = 0;
    for i in 0..heads {
        let ok = fauna.apply(
            &world,
            cubarium_voxel_fauna::Command::IntroduceFounder {
                x: 2 + 3 * i64::from(i),
                z: 12,
                founder: Founder::Capgnawer,
                stores: cubarium_voxel_fauna::StartingStores::FULL,
                heading_rad: 0.0,
            },
        );
        // Driven as a founded one is: its own lineage's heuristic.
        let ok = ok && fauna.install_founder_controller(fauna.view().ledger.births - 1, Founder::Capgnawer);
        placed += usize::from(ok);
    }
    let mut sim = Sim::ambient(world, flora, fauna, SimConfig::with_threads(threads));
    let day = cubarium_voxel::weather::EcologyClocks::DEFAULT.day_s;
    let quarter = (day / 4.0 / DT).round() as u64;
    let mut eaters = Eaters::new(sim.fauna());
    let t = Instant::now();
    for k in 1..=(days * 4.0).round() as u64 {
        for _ in 0..quarter {
            sim.step();
        }
        eaters.row(k as f64 / 4.0, sim.world(), sim.flora(), sim.fauna());
    }
    print!("small world, {placed} of {heads} capgnawers placed, {days} days in {:.1} s\n{}", t.elapsed().as_secs_f64(), eaters.rows);
    if let Some(out) = out {
        std::fs::create_dir_all(&out)?;
        std::fs::write(out.join("animals.csv"), &eaters.rows)?;
    }
    Ok(())
}

// ------------------------------------------------------------------------------ small

fn small_world() -> World {
    let (w, h, d) = (72u32, 12u32, 24u32);
    let mut world = World::empty(WorldConfig {
        width: w,
        height: h,
        depth: d,
        voxel_m: V,
        seed: 29,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..WorldConfig::default()
    });
    let m = world.config().materials.clone();
    let fc = m.field_capacity(Material::Soil) * m.pore_capacity(Material::Soil) * world.config().voxel_volume();
    for z in 0..d {
        for x in 0..i64::from(w) {
            world.apply(WorldCommand::SetMaterial { x, y: 0, z, material: Material::Bedrock });
            for y in 1..=2 {
                world.apply(WorldCommand::AddWater { x, y, z, volume_m3: fc });
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
            // The cave: a bedrock block over x 38..=49 with a sealed cavity x 39..=48,
            // z 3..=13, y 3..=4.
            if (38..=49).contains(&x) {
                for y in 3..h - 1 {
                    let cavity = (39..=48).contains(&x) && (3..=13).contains(&z) && y <= 4;
                    if !cavity {
                        world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Bedrock });
                    }
                }
            }
            // The overhang: a slab three rows up over x 60..=71, z 0..=9.
            if (60..=71).contains(&x) && z <= 9 {
                world.apply(WorldCommand::SetMaterial { x, y: 6, z, material: Material::Bedrock });
            }
        }
    }
    world
}

fn small_flora(world: &World) -> Flora {
    let mut c = FloraConfig::for_voxel_size(V);
    c.step_every = 40;
    c.step_every_2x = 40;
    c.step_every_3x = 40;
    c.plant_slices = 4;
    let mut f = Flora::in_world(world, c);
    let litter = |f: &mut Flora, x: u32, z: u32, kind: DepositKind, kg: f64| {
        let ok = f.deposit(Site { x, y: 2, z }, Deposit { kind, organic: kg, mineral: 0.02 * kg, energy: 2.0 * kg });
        assert!(ok, "deposit at ({x}, {z})");
    };
    for z in 0..24 {
        for x in 0..72u32 {
            let open_litter = x < 30 || (52..72).contains(&x);
            if open_litter {
                litter(&mut f, x, z, DepositKind::Litter, 0.003);
            }
            if (30..36).contains(&x) && (6..=10).contains(&z) {
                litter(&mut f, x, z, DepositKind::Litter, 0.003);
                litter(&mut f, x, z, DepositKind::DeadWood, 0.2);
            }
        }
    }
    f
}

fn run_small(out: Option<PathBuf>, threads: usize) -> Result<()> {
    let wet_days = 4.0;
    let dry_days = 2.5;
    let mut world = small_world();
    let mut flora = small_flora(&world);
    let day = cubarium_voxel::weather::EcologyClocks::DEFAULT.day_s;
    let c = flora.config().mycelium.clone();
    let sc = flora.config().species(Species::Glowcap).clone();
    let view_sky = |w: &World, s: Site| w.view().sky_visibility(i64::from(s.x), s.y, s.z);
    let strip = Site { x: 3, y: 2, z: 12 };
    let log = Site { x: 32, y: 2, z: 8 };
    let cave = Site { x: 44, y: 2, z: 8 };
    let a = flora.found_network(&world, strip).context("strip founds")?;
    let l = flora.found_network(&world, log).context("log founds")?;
    let k = flora.found_network(&world, cave).context("cave founds")?;
    let mut text = String::new();
    writeln!(text, "small world 72 x 24 x 12 at {V} m, day {day} s, plant step 40 ticks in 4 slices, {threads} threads")?;
    for (name, s, id) in [("strip", strip, a), ("log", log, l), ("cave", cave, k)] {
        let sky = view_sky(&world, s);
        let dark = sc.darkness(sky);
        let (n, m) = net_mass(&flora, id);
        writeln!(
            text,
            "founded {name} net {id} at {s:?}: sky {sky:.3} darkness {dark:.2} wetness {:.3}, {n} faces, {:.2} g, store {:.2} g",
            face_wetness(&world.view(), &sc, s, dark),
            1e3 * m,
            1e3 * flora.view().network(id).unwrap().store.organic
        )?;
    }
    let r0 = residuals(&flora);
    let mut rows = String::from("day,phase,net,faces,mass_g,store_g,troop_caps_g,wet_s,front_m\n");
    let mut events = String::new();
    let mut troops: std::collections::BTreeMap<u32, (f64, f64)> = Default::default();
    let quarter = (day / 4.0 / DT).round() as u64;
    let ticks_wet = (wet_days * day / DT).round() as u64;
    let ticks_all = ((wet_days + dry_days) * day / DT).round() as u64;
    let mut fronts: Vec<(f64, f64)> = Vec::new();
    let mut fronts_txt = String::new();
    let mut loss: Vec<(&str, Site, f64, f64, Option<f64>, Option<f64>)> = Vec::new();
    let t0 = Instant::now();
    for t in 1..=ticks_all {
        if t == ticks_wet + 1 {
            // The dry season: every soil cell's water withdrawn; two networks founded on dry
            // ground, one in the open, one under the overhang.
            let cfg = world.config().clone();
            for z in 0..cfg.depth {
                for x in 0..i64::from(cfg.width) {
                    for y in 1..=2 {
                        world.apply(WorldCommand::WithdrawPore { x, y, z, volume_m3: cfg.voxel_volume() });
                    }
                }
            }
            // The two dry faces watched: the strip's founding face in the open and the
            // strip network's most shaded face by the overhang that is not dark (darkness
            // would hold it damp: rule 0's `dark_damp`). Dry, nothing grows or
            // spreads, so each face loses on its own clock.
            let shaded = flora
                .view()
                .ground
                .iter()
                .filter(|g| g.net == a && g.site.x >= 60 && g.site.y == 2 && g.myc >= 0.5 * c.k_litter * g.litter)
                .map(|g| (g, view_sky(&world, g.site)))
                .filter(|(_, sky)| sc.darkness(*sky) == 0.0)
                .min_by(|p, q| p.1.total_cmp(&q.1))
                .map(|(g, _)| g)
                .map(|g| g.site)
                .context("the strip network under the overhang")?;
            for (name, s) in [("sunny", strip), ("shaded", shaded)] {
                let sky = view_sky(&world, s);
                let w = face_wetness(&world.view(), &sc, s, sc.darkness(sky));
                writeln!(text, "dry season at day {wet_days}: watching {name} face {s:?}: sky {sky:.3} darkness {:.2} wetness {w:.3}, {:.3} g", sc.darkness(sky), 1e3 * myc_at(&flora, s))?;
                loss.push((name, s, myc_at(&flora, s), sky, None, None));
            }
        }
        world.advance_tick();
        flora.step_clocked(&mut world, threads);
        let now = t as f64 * DT;
        // Troop events.
        let v = flora.view();
        for (id, tr) in v.troops() {
            if !troops.contains_key(&id) {
                writeln!(events, "  {:.3} d: net {id} flush {} at {:?}, peak {:.2} g (store cap {:.2} g)", now / day, v.network(id).unwrap().flushes, tr.site, 1e3 * tr.peak, 1e3 * c.store_cap(v.network_sums(id).map_or(0.0, |s| s.mass)))?;
                troops.insert(id, (now, tr.peak));
            }
        }
        let gone: Vec<u32> = troops.keys().copied().filter(|id| v.network(*id).is_none_or(|n| n.troop.is_none())).collect();
        for id in gone {
            let (start, peak) = troops.remove(&id).unwrap();
            writeln!(events, "  {:.3} d: net {id} troop gone after {:.3} d (peak {:.2} g)", now / day, (now - start) / day, 1e3 * peak)?;
        }
        // Loss clocks on the dry faces.
        for e in &mut loss {
            let m = myc_at(&flora, e.1);
            if e.4.is_none() && m <= 0.5 * e.2 {
                e.4 = Some(now - ticks_wet as f64 * DT);
            }
            if e.5.is_none() && m <= 0.0 {
                e.5 = Some(now - ticks_wet as f64 * DT);
            }
        }
        if t % quarter == 0 {
            let phase = if t <= ticks_wet { "wet" } else { "dry" };
            // The strip's front: the farthest face east of its founding column.
            let floor = c.gone_per_m2 * V * V;
            let reach = |ok: &dyn Fn(&cubarium_voxel_flora::Ground) -> bool| {
                v.ground.iter().filter(|g| g.net == a && ok(g) && g.site.z == strip.z && g.x_east(strip) < 27).map(|g| g.x_east(strip)).max().map_or(0.0, |dx| dx as f64 * V)
            };
            let front = reach(&|g| g.myc >= 0.5 * c.k_litter * g.litter);
            if t <= ticks_wet {
                fronts.push((now / day, front));
                writeln!(fronts_txt, "  day {:.2}: half-full front {front:.3} m, over the floor {:.3} m, any trace {:.3} m", now / day, reach(&|g| g.myc >= floor), reach(&|g| g.myc > 0.0))?;
            }
            for id in v.network_ids() {
                let n = v.network(id).unwrap();
                let (faces, mass) = net_mass(&flora, id);
                writeln!(
                    rows,
                    "{:.2},{phase},{id},{faces},{:.4},{:.4},{:.4},{:.0},{}",
                    now / day,
                    1e3 * mass,
                    1e3 * n.store.organic,
                    1e3 * n.troop.as_ref().map_or(0.0, |t| t.caps.organic),
                    n.wet_s,
                    if id == a { format!("{front:.3}") } else { String::new() }
                )?;
            }
        }
    }
    let wall = t0.elapsed().as_secs_f64();
    let r1 = residuals(&flora);
    // Front speed: a least-squares line over the wet days after the first.
    let pts: Vec<(f64, f64)> = fronts.iter().copied().filter(|p| p.0 >= 1.0).collect();
    let n = pts.len() as f64;
    let (sx, sy) = pts.iter().fold((0.0, 0.0), |a, p| (a.0 + p.0, a.1 + p.1));
    let (mx, my) = (sx / n, sy / n);
    let (num, den) = pts.iter().fold((0.0, 0.0), |a, p| (a.0 + (p.0 - mx) * (p.1 - my), a.1 + (p.0 - mx) * (p.0 - mx)));
    writeln!(text, "\nfront of the strip network: {:.3} m/day over wet days 1..{wet_days} (plan: about 0.37); at day 1 {:.3} m, day {wet_days} {:.3} m", num / den, pts.first().map_or(0.0, |p| p.1), pts.last().map_or(0.0, |p| p.1))?;
    writeln!(text, "strip network's reach east along z = {} (litter only east to 3.4 m):\n{fronts_txt}", strip.z)?;
    writeln!(text, "\ndry faces (w = 0 after the withdrawal), loss of the founding face:")?;
    for (name, s, m0, sky, half, gone) in &loss {
        let sun = *sky; // no canopy, day clock off: sun = sky
        let knob = c.dry_death_per_s + c.sun_death_per_s * sun;
        let all = knob + c.upkeep_per_s;
        let floor = c.gone_per_m2 * V * V;
        writeln!(
            text,
            "  {name} at {s:?} (sun {sun:.3}): half in {} s, gone in {} s; knobs alone (dry + sun death) half {:.0} s; with the unpaid upkeep half {:.0} s, gone at the {:.1} mg floor {:.0} s",
            half.map_or("-".into(), |v| format!("{v:.0}")),
            gone.map_or("-".into(), |v| format!("{v:.0}")),
            std::f64::consts::LN_2 / knob,
            std::f64::consts::LN_2 / all,
            1e6 * floor,
            (m0 / floor).ln() / all,
        )?;
    }
    if let (Some((_, _, _, sky_a, Some(ha), _)), Some((_, _, _, sky_b, Some(hb), _))) = (loss.first(), loss.get(1)) {
        let ka = c.dry_death_per_s + c.sun_death_per_s * sky_a + c.upkeep_per_s;
        let kb = c.dry_death_per_s + c.sun_death_per_s * sky_b + c.upkeep_per_s;
        writeln!(text, "  shaded outlasts sunny by {:.3}x measured, {:.3}x by the knobs", hb / ha, ka / kb)?;
    }
    writeln!(text, "\nflushes and troops:\n{events}")?;
    let lg = &flora.view().ledger;
    writeln!(
        text,
        "ledger: grown {:.2} g, food litter {:.2} g wood {:.2} g seep {:.2} g, respired {:.2} g, to litter {:.2} g, fruited {:.2} g, caps built {:.2} g, caps to litter {:.2} g, spored {:.4} g, store to litter {:.2} g",
        1e3 * lg.myc_grown, 1e3 * lg.myc_uptake_by_pool[0], 1e3 * lg.myc_uptake_by_pool[1], 1e3 * lg.myc_uptake_by_pool[2],
        1e3 * lg.myc_respired, 1e3 * lg.myc_to_litter, 1e3 * lg.myc_fruited, 1e3 * lg.caps_built, 1e3 * lg.caps_to_litter, 1e3 * lg.caps_spored, 1e3 * lg.store_to_litter
    )?;
    let v = flora.view();
    writeln!(
        text,
        "books: residual change organic {:.3e} mineral {:.3e} energy {:.3e} (stocks {:.3} / {:.3} / {:.3})",
        r1[0] - r0[0], r1[1] - r0[1], r1[2] - r0[2], v.organic(), v.mineral(), v.energy()
    )?;
    writeln!(text, "networks at the end: {}; wall {wall:.1} s", v.network_ids().count())?;
    print!("{text}");
    if let Some(out) = out {
        std::fs::create_dir_all(&out)?;
        std::fs::write(out.join("small.txt"), &text)?;
        std::fs::write(out.join("small.csv"), &rows)?;
    }
    Ok(())
}

trait East {
    fn x_east(&self, from: Site) -> i64;
}

impl East for cubarium_voxel_flora::Ground {
    /// Columns east of `from` on the 72-wide ring, `0..72`.
    fn x_east(&self, from: Site) -> i64 {
        (i64::from(self.site.x) - i64::from(from.x)).rem_euclid(72)
    }
}

// ------------------------------------------------------------------------------ save

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Habitat {
    Dark,
    Floor,
    Open,
}

fn habitat(flora: &Flora, world: &World, g: &cubarium_voxel_flora::Ground) -> Habitat {
    let sc = flora.config().species(Species::Glowcap);
    let sky = world.view().sky_visibility(i64::from(g.site.x), g.site.y, g.site.z);
    if sc.darkness(sky) > 0.0 {
        Habitat::Dark
    } else if g.litter + g.dead_wood >= 0.001 {
        Habitat::Floor
    } else {
        Habitat::Open
    }
}

fn run_save(cfg_path: PathBuf, save: PathBuf, out: PathBuf, days: f64, threads: usize, force: bool, animals: bool) -> Result<()> {
    use cubarium_voxel_sim::{Sim, SimConfig};
    std::fs::create_dir_all(&out)?;
    let cfg: cubarium::voxel::VoxelConfig = toml::from_str(&std::fs::read_to_string(&cfg_path)?)?;
    let prepared = cubarium_session::prepare_loaded(&cfg.sim, &save).map_err(anyhow::Error::msg)?;
    let (world, flora, fauna) = (prepared.world, prepared.flora, prepared.fauna);
    let c = flora.config().mycelium.clone();
    let sc = flora.config().species(Species::Glowcap).clone();
    let area = world.config().voxel_m * world.config().voxel_m;
    let day = world.config().day.day_s();

    // ---- t = 0: wetness by habitat
    let mut by: std::collections::BTreeMap<Habitat, Vec<f64>> = Default::default();
    {
        let view = world.view();
        for g in flora.view().ground {
            if !view.is_support(i64::from(g.site.x), g.site.y, g.site.z) {
                continue;
            }
            let h = habitat(&flora, &world, g);
            let sky = view.sky_visibility(i64::from(g.site.x), g.site.y, g.site.z);
            by.entry(h).or_default().push(face_wetness(&view, &sc, g.site, sc.darkness(sky)));
        }
    }
    let mut t0 = String::new();
    writeln!(t0, "t = 0 at tick {}, dry season {}, raining {}", world.tick(), world.config().climate.in_dry_season(&world.config().day, world.config().seed, world.tick()), world.view().is_raining())?;
    let mut floor_median = 1.0;
    for (h, ws) in &mut by {
        ws.sort_by(f64::total_cmp);
        let n = ws.len();
        let med = ws[n / 2];
        let mean = ws.iter().sum::<f64>() / n as f64;
        let wet = ws.iter().filter(|&&w| w >= c.dry_below).count();
        let flush = ws.iter().filter(|&&w| w >= c.flush_wet).count();
        writeln!(t0, "{h:?}: {n} faces, {:.0} m2; wetness mean {mean:.3} median {med:.3}; {:.1} % at or over dry_below {}, {:.1} % at or over flush_wet {}", n as f64 * area, 100.0 * wet as f64 / n as f64, c.dry_below, 100.0 * flush as f64 / n as f64, c.flush_wet)?;
        if *h == Habitat::Floor {
            floor_median = med;
        }
    }
    print!("{t0}");
    std::fs::write(out.join("t0.txt"), &t0)?;
    if floor_median < c.dry_below && !force {
        let msg = format!("STOP: the littered floor's median wetness {floor_median:.3} is under dry_below {} (the soil regression); rerun with --force to go on\n", c.dry_below);
        print!("{msg}");
        std::fs::write(out.join("summary.txt"), msg)?;
        return Ok(());
    }

    // ---- before: a quarter day as saved, animals off unless `--animals` (the save's own)
    let fauna = if animals { fauna } else { Fauna::new(fauna.config().clone()) };
    let mut sim = Sim::ambient(world, flora, fauna, SimConfig::with_threads(threads));
    let quarter = (day / 4.0 / DT).round() as u64;
    let t = Instant::now();
    for _ in 0..quarter {
        sim.step();
    }
    let before_s = t.elapsed().as_secs_f64();
    let stands_before = sim.flora().view().stands.len();

    // ---- networks: the save's own, or founded when it holds none
    let held = sim.flora().view().ground.iter().any(|g| g.net != 0);
    let founded = if held {
        0
    } else {
        let w = sim.world().clone();
        sim.flora_mut().found_mycelium(&w)
    };
    let r0 = residuals(sim.flora());
    let mut summary = String::new();
    writeln!(summary, "first quarter day: {stands_before} stands, {quarter} ticks in {before_s:.1} s")?;
    writeln!(summary, "networks: {}", if held { "the save's own".to_string() } else { format!("none saved, founded {founded}") })?;

    // ---- after
    let mut q = String::from("day,raining,dry,networks,myc_faces,myc_kg,myc_dark_kg,myc_floor_kg,myc_open_kg,troops_dark,troops_floor,troops_open,caps_kg,store_kg,litter_eaten_kg,resid_org,resid_min,resid_energy,wall_s\n");
    let quarters = (days * 4.0).round() as u64;
    let mut eaten0 = sim.flora().view().ledger.myc_uptake_by_pool[0] + sim.flora().view().ledger.myc_uptake_by_pool[1];
    let mut step_s = Vec::new();
    let mut eaters = animals.then(|| Eaters::new(sim.fauna()));
    for k in 1..=quarters {
        let t = Instant::now();
        for _ in 0..quarter {
            sim.step();
        }
        let wall = t.elapsed().as_secs_f64();
        step_s.push(wall);
        let (world, flora) = (sim.world(), sim.flora());
        let v = flora.view();
        let mut m = [0.0f64; 3];
        let mut faces = 0usize;
        for g in v.ground.iter().filter(|g| g.myc > 0.0) {
            faces += 1;
            m[habitat(flora, world, g) as usize] += g.myc;
        }
        let mut tr = [0usize; 3];
        let mut caps = 0.0;
        for (_, t) in v.troops() {
            caps += t.caps.organic;
            if let Some(g) = v.ground_at(t.site) {
                tr[habitat(flora, world, g) as usize] += 1;
            }
        }
        let store: f64 = v.network_ids().filter_map(|id| v.network(id)).map(|n| n.store.organic).sum();
        let eaten = v.ledger.myc_uptake_by_pool[0] + v.ledger.myc_uptake_by_pool[1];
        let r = residuals(flora);
        writeln!(
            q,
            "{:.2},{},{},{},{faces},{:.4},{:.4},{:.4},{:.4},{},{},{},{:.4},{:.4},{:.4},{:.3e},{:.3e},{:.3e},{wall:.1}",
            k as f64 / 4.0,
            world.view().is_raining(),
            world.config().climate.in_dry_season(&world.config().day, world.config().seed, world.tick()),
            v.network_ids().count(),
            m.iter().sum::<f64>(), m[0], m[1], m[2], tr[0], tr[1], tr[2], caps, store, eaten - eaten0,
            r[0] - r0[0], r[1] - r0[1], r[2] - r0[2]
        )?;
        eaten0 = eaten;
        std::fs::write(out.join("quarters.csv"), &q)?;
        if let Some(e) = eaters.as_mut() {
            e.row(k as f64 / 4.0, sim.world(), sim.flora(), sim.fauna());
            std::fs::write(out.join("animals.csv"), &e.rows)?;
        }
    }
    let v = sim.flora().view();
    let mut nets = String::from("net,faces,mass_g,capacity_g,mean_wet,store_g,flushes,troop_caps_g\n");
    let mut sizes = Vec::new();
    for id in v.network_ids() {
        let s = v.network_sums(id).unwrap_or_default();
        let n = v.network(id).unwrap();
        sizes.push(s.faces as f64 * area);
        writeln!(nets, "{id},{},{:.3},{:.3},{:.3},{:.3},{},{:.3}", s.faces, 1e3 * s.mass, 1e3 * s.capacity, s.mean_wet(), 1e3 * n.store.organic, n.flushes, 1e3 * n.troop.as_ref().map_or(0.0, |t| t.caps.organic))?;
    }
    sizes.sort_by(f64::total_cmp);
    let pct = |p: f64| sizes.get(((sizes.len() as f64 - 1.0) * p).round() as usize).copied().unwrap_or(0.0);
    writeln!(summary, "after: {} networks; territory m2 p10 {:.2} median {:.2} p90 {:.2} max {:.2}", sizes.len(), pct(0.1), pct(0.5), pct(0.9), pct(1.0))?;
    let mean_after = step_s.iter().sum::<f64>() / step_s.len().max(1) as f64;
    writeln!(summary, "timing: a quarter day {before_s:.1} s before, {mean_after:.1} s after on average; stands {stands_before} -> {}", v.stands.len())?;
    std::fs::write(out.join("networks.csv"), nets)?;
    std::fs::write(out.join("summary.txt"), &summary)?;
    print!("{summary}");
    Ok(())
}

fn main() -> Result<()> {
    let mut config = PathBuf::from("config/desktop/terrarium-512.toml");
    let (mut save, mut out) = (None::<PathBuf>, None::<PathBuf>);
    let (mut days, mut threads, mut force, mut small, mut animals) = (6.5f64, 8usize, false, false, false);
    let mut heads = 6u32;
    let mut it = std::env::args().skip(1);
    while let Some(k) = it.next() {
        match k.as_str() {
            "--small" => small = true,
            "--config" => config = it.next().context("--config FILE")?.into(),
            "--save" => save = Some(it.next().context("--save DIR")?.into()),
            "--out" => out = Some(it.next().context("--out DIR")?.into()),
            "--days" => days = it.next().context("--days N")?.parse()?,
            "--threads" => threads = it.next().context("--threads N")?.parse()?,
            "--force" => force = true,
            "--animals" => animals = true,
            "--heads" => heads = it.next().context("--heads N")?.parse()?,
            _ => anyhow::bail!("unknown argument {k}"),
        }
    }
    if small && animals {
        return run_small_animals(out, threads, days, heads);
    }
    if small {
        return run_small(out, threads);
    }
    run_save(config, save.context("--save DIR or --small")?, out.context("--out DIR")?, days, threads, force, animals)
}
