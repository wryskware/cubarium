//! **PLANT-SPREAD, independent pass: the animals' side.** A child of `step`, sharing the
//! predation fixture (a 48 × 12 soil plain at 0.25 m).
//!
//! - The beacons' grid index ([`crate::beacon_grid::BeaconGrid`]) answers as a brute-force
//!   search where answers tie: beacons and query points on a lattice, shares from two values,
//!   so many sources are exactly equally strong and the strongest must go to the lowest
//!   index; on a ring and on a torus; and an empty index, filled and emptied by patches, is
//!   the one a build makes.
//! - A small mixed world on a **spread** plant clock (7 slices, tiles of 4), stepped with the
//!   branch's oracles on: every patched structure (crowns, beacons, forage index, the grid's
//!   listed ground) equals its rebuild on every check, and the checks ran.
//!
//! No tuned number is asserted.

use crate::beacon_grid::{Agg, BeaconGrid};
use crate::light::{Beacon, BeaconKind};

/// A small deterministic stream (test inputs, not ecology).
struct Lcg(u64);
impl Lcg {
    fn below(&mut self, n: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 33) % n.max(1)
    }
}

const W: u32 = 24;
const D: u32 = 16;
const V: f64 = 1.0;

fn lattice_beacon(r: &mut Lcg) -> (Beacon, f64) {
    let kind = if r.below(5) == 0 { BeaconKind::Glowcap } else { BeaconKind::Flower };
    let b = Beacon {
        kind,
        x: r.below(u64::from(W)) as f64 * V,
        z: r.below(u64::from(D)) as f64 * V,
        y_m: r.below(3) as f64,
        sky: 1.0,
        power: 1.0,
        moving: false,
        body: 0,
    };
    (b, if r.below(2) == 0 { 0.5 } else { 1.0 })
}

/// Distance on `ring` (x always wraps; z wraps when `z_m > 0`), worked by hand.
fn dist(ring: cubarium_voxel::WrapM, p: (f64, f64, f64), b: &Beacon) -> f64 {
    let fold = |d: f64, per: f64| {
        let m = d.rem_euclid(per);
        m.min(per - m)
    };
    let dx = fold(b.x - p.0, ring.x_m);
    let dz = if ring.z_m > 0.0 { fold(b.z - p.2, ring.z_m) } else { (b.z - p.2).abs() };
    let dy = b.y_m - p.1;
    (dx * dx + dy * dy + dz * dz).sqrt()
}

/// **Ties go to the lowest index, and every query is the brute force's, on a lattice
/// full of ties.** For a ring and a torus: 260 lattice beacons, 150 lattice query points
/// (the seam's columns among them), limits 1–8. `strongest` must be the exact top by a
/// decreasing kernel of distance with ties by index; `within` a superset of the beacons in
/// the radius.
#[test]
fn the_beacon_grid_answers_as_brute_force_where_answers_tie() {
    for ring in [
        cubarium_voxel::WrapM { x_m: f64::from(W) * V, z_m: f64::from(D) * V, depth_m: f64::from(D) * V },
        cubarium_voxel::WrapM { x_m: f64::from(W) * V, z_m: 0.0, depth_m: f64::from(D) * V },
    ] {
        let mut r = Lcg(7 + ring.z_m as u64);
        let (list, scent): (Vec<Beacon>, Vec<f64>) = (0..260).map(|_| lattice_beacon(&mut r)).unzip();
        let g = BeaconGrid::build(&list, &scent, W, D, V);
        let level = |share: f64, d: f64| share / (1.0 + d * d);
        let mut ties = 0;
        for q in 0..150 {
            let x = if q % 10 == 0 { 0.0 } else if q % 10 == 1 { f64::from(W - 1) } else { r.below(u64::from(W)) as f64 };
            let p = (x * V, r.below(3) as f64, r.below(u64::from(D)) as f64 * V);
            let score = |i: usize| if list[i].kind == BeaconKind::Flower { level(scent[i], dist(ring, p, &list[i])) } else { 0.0 };
            let threshold = 0.02;
            let mut all: Vec<(f64, usize)> = (0..list.len()).map(|i| (score(i), i)).filter(|s| s.0 > threshold).collect();
            all.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
            ties += all.windows(2).filter(|w| w[0].0 == w[1].0).count();
            for limit in 1..=8 {
                let mut out = Vec::new();
                g.strongest(&|a: &Agg| level(a.max_share, a.distance(p, ring)), &score, threshold, limit, &mut out);
                let want: Vec<(f64, usize)> = all.iter().copied().take(limit).collect();
                assert_eq!(out, want, "ring {ring:?} point {p:?} limit {limit}");
            }
            let radius = r.below(6) as f64;
            let mut got = Vec::new();
            g.within(p, ring, radius, &mut got);
            for (i, b) in list.iter().enumerate() {
                if dist(ring, p, b) <= radius {
                    assert!(got.contains(&i), "ring {ring:?} point {p:?}: within {radius} misses {i}");
                }
            }
        }
        assert!(ties > 100, "fixture: the lattice makes ties ({ties})");
    }
}

/// **An empty index answers nothing, and patched from empty to full and back it is the
/// index a build makes.** The beacons all arrive in one patch onto an empty grid, then all
/// leave in another.
#[test]
fn an_empty_beacon_grid_fills_and_empties_by_patches_as_a_build_does() {
    let ring = cubarium_voxel::WrapM { x_m: f64::from(W) * V, z_m: f64::from(D) * V, depth_m: f64::from(D) * V };
    let mut g = BeaconGrid::build(&[], &[], W, D, V);
    let p = (3.0, 1.0, 3.0);
    let mut out = Vec::new();
    g.within(p, ring, 100.0, &mut out);
    assert!(out.is_empty(), "within on nothing");
    let mut top = Vec::new();
    g.strongest(&|a: &Agg| a.max_share, &|_| 1.0, 0.0, 4, &mut top);
    assert!(top.is_empty(), "strongest of nothing");
    assert!(!g.reaches(&|a: &Agg| a.sum_share, &|_| 1.0, 0.0, 0.1), "nothing reaches a floor");
    let mut r = Lcg(99);
    let (list, scent): (Vec<Beacon>, Vec<f64>) = (0..120).map(|_| lattice_beacon(&mut r)).unzip();
    let added: Vec<u32> = (0..list.len() as u32).collect();
    g.patch(&list, &scent, Some(&[]), &added, &[]);
    assert!(g.same_as(&list, &scent, W, D, V), "every beacon added onto the empty grid");
    let gone = vec![u32::MAX; list.len()];
    g.patch(&[], &[], Some(&gone), &[], &[]);
    assert!(g.same_as(&[], &[], W, D, V), "every beacon gone");
}

/// **A small mixed world on a spread plant clock disagrees with its rebuilds nowhere.**
/// Lanternberries hanging fruit and bloomcrowns on the watered plain, grazers, a
/// lanternjaw, seedporters, a capgnawer and bellwings, the plant clock at 40 ticks over 7
/// slices of 4-column tiles, 200 world ticks with the oracles on (each compares the patched
/// structure with a full rebuild at that call). Zero disagreements, and the spread's own
/// checks (crowns, beacons, forage, the grid's listed ground) all ran.
#[cfg(feature = "profile")]
#[test]
fn a_mixed_world_on_a_spread_plant_clock_matches_its_rebuilds() {
    use super::predation_fixture::*;
    use crate::{Command, Fauna, Founder, Pose, StartingStores, State};
    use cubarium_voxel::profile::oracle::{self, Check};
    use cubarium_voxel::{Command as WorldCommand, Material};
    use cubarium_voxel_flora::{Command as FloraCommand, Flora, FloraConfig, Species as Plant};

    let mut world = at_hour(12.0, 606);
    {
        let c = world.config().clone();
        let m = cubarium_voxel::Materials::DEFAULT;
        let fc = m.field_capacity(Material::Soil) * m.pore_capacity(Material::Soil) * c.voxel_volume();
        for z in 0..c.depth {
            for x in 0..i64::from(c.width) {
                for y in 1..=SURFACE_Y {
                    world.apply(WorldCommand::AddWater { x, y, z, volume_m3: fc });
                }
            }
        }
    }
    let mut fc = FloraConfig { step_every: 40, plant_slices: 7, plant_slice_tile: 4, ..FloraConfig::default() };
    fc.lanternberry.fruit_per_s = 1e-3;
    fc.lanternberry.fruit_cap = 2e-3;
    fc.lanternberry.fruit_drop_s = 1e9;
    fc.lanternberry.flower_s = 0.0;
    fc.lanternberry.fruit_rest_s = 0.0;
    let mut flora = Flora::new(fc);
    for (x, z, species) in [(0i64, 6u32, Plant::Lanternberry), (20, 6, Plant::Lanternberry), (35, 6, Plant::Lanternberry), (9, 2, Plant::Bloomcrown), (27, 9, Plant::Bloomcrown), (44, 3, Plant::Bloomcrown)] {
        let wood = flora.config().species(species).wood_max;
        assert!(flora.apply(&world, FloraCommand::Seed { x, z, species, wood }), "{species:?} at {x}");
    }
    let mut config = crate::rhythm::fixed_config();
    for f in Founder::ALL {
        config.founders[f.index()].active = crate::Activity::Always;
    }
    config.perception.remote_hz = f64::from(crate::TICK_HZ);
    let mut fauna = Fauna::new(config);
    let hungry = StartingStores { body: 1.0, reserve: 0.4 };
    for (founder, x, z) in [
        (Founder::Browser, 1, 2),
        (Founder::Browser, 24, 9),
        (Founder::Lanternjaw, 40, 8),
        (Founder::Seedporter, 2, 6),
        (Founder::Seedporter, 33, 4),
        (Founder::Capgnawer, 12, 2),
    ] {
        assert!(fauna.apply(&world, Command::IntroduceFounder { x, z, founder, stores: hungry, heading_rad: 0.0 }), "{founder:?}");
    }
    for (x, z) in [(0.3, LANE_Z), (5.0, LANE_Z), (7.0, 2.0)] {
        assert!(fauna.apply(&world, Command::IntroduceAloft { pose: Pose { x, z, heading_rad: 0.0, y_m: SURFACE_M + 0.3 }, founder: Founder::Bellwing, stores: hungry }));
    }
    let ids: Vec<(u64, Founder)> = fauna.animals().iter().map(|a| (a.id, a.founder.expect("a founder"))).collect();
    let teachers = fauna.config().teachers;
    for (id, founder) in ids {
        assert!(fauna.set_controller(id, crate::controller::heuristic(founder, teachers)));
        let mut a = animal_mut(&mut fauna, id);
        a.state = State::Walking;
        a.rest = None;
        a.eating = true;
        a.still_ticks = 0;
    }
    let before: Vec<[u64; 2]> = Check::ALL.iter().map(|&c| oracle::read(c)).collect();
    oracle::set(true);
    for _ in 0..200 {
        world.step();
        flora.step_clocked(&mut world, 1);
        fauna.step(&world, &mut flora);
    }
    oracle::set(false);
    let delta: Vec<(&str, u64, u64)> = Check::ALL
        .iter()
        .zip(&before)
        .map(|(&c, b)| {
            let [n, d] = oracle::read(c);
            (c.name(), n - b[0], d - b[1])
        })
        .collect();
    eprintln!("oracle checks over the spread run: {delta:?}");
    let ran = |name: &str| delta.iter().find(|r| r.0 == name).map_or(0, |r| r.1);
    for name in ["crowns_splice", "beacons_splice", "forage_splice", "ground_listed"] {
        assert!(ran(name) > 0, "fixture: the spread's {name} check ran: {delta:?}");
    }
    assert!(delta.iter().all(|r| r.2 == 0), "a patched structure disagreed with its rebuild: {delta:?}");
}
