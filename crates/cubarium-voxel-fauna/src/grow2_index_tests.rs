//! **FAUNA-GROW-2, independent: the stand queries answer as the scans they replaced.** A
//! child of `step`, sharing the predation fixture (a 48 × 12 soil plain at 0.25 m: a 12 m
//! ring, 3 m deep).
//!
//! The fruit query's oracle is the old loop over every stand
//! ([`crate::flight::fruit_in_reach_among`] over `fv.stands`, the diff's literal old body)
//! plus a hand-derived tie. The whole-sim case runs the oracles the branch ships (`profile`,
//! `cubarium_voxel::profile::oracle`) over a small mixed world and asks for zero
//! disagreements. No tuned number is asserted.
//!
//! FAUNA-GROW-4 dropped the body window (the loom, the lures and the grazer's mates went back
//! to their scans), and with it the tests of that window.

use super::predation_fixture::*;
use crate::Bloom;
#[cfg(feature = "profile")]
use crate::{Command, Fauna, FaunaConfig, Founder, Pose, StartingStores, State};
use cubarium_voxel::{Command as WorldCommand, Material, World};
use cubarium_voxel_flora::{Command as FloraCommand, Flora, FloraConfig, Species as Plant};

#[cfg(feature = "profile")]
const BW: Founder = Founder::Bellwing;
const RING_M: f64 = 48.0 * VOXEL_M;
/// Hungry enough to forage rather than lie down sated (a fixture value).
#[cfg(feature = "profile")]
const HUNGRY: StartingStores = StartingStores { body: 1.0, reserve: 0.4 };

/// A soil plain at noon, watered to field capacity (lanternberries hang fruit).
fn fruit_world() -> World {
    watered(at_hour(12.0, 606))
}

/// `w`'s soil watered to field capacity.
fn watered(mut w: World) -> World {
    let c = w.config().clone();
    let m = cubarium_voxel::Materials::DEFAULT;
    let fc = m.field_capacity(Material::Soil);
    let cap = m.pore_capacity(Material::Soil) * c.voxel_volume();
    for z in 0..c.depth {
        for x in 0..i64::from(c.width) {
            for y in 1..=SURFACE_Y {
                w.apply(WorldCommand::AddWater { x, y, z, volume_m3: fc * cap });
            }
        }
    }
    w
}

fn fruit_flora() -> FloraConfig {
    let mut c = FloraConfig::default();
    c.lanternberry.fruit_per_s = 1e-3;
    // FRUIT-RAIN off: this fixture's root water is not its question.
    c.lanternberry.fruit_dry_water = 0.0;
    c.lanternberry.fruit_wet_water = 0.0;
    c.lanternberry.fruit_cap = 2e-3;
    c.lanternberry.fruit_drop_s = 1e9;
    c.lanternberry.propagule_rate = 0.0;
    c.lanternberry.flower_s = 0.0;
    c.lanternberry.fruit_rest_s = 0.0;
    c
}

/// **The fruit query equals the scan of every stand: across the seam, along band edges and
/// for each stand restriction; equal stands go to the first in site order.** Full-grown
/// lanternberries on columns 0 and 47 (either side of the seam, mirror images about
/// `x = 0`), 12 and 30 (mid-ring), all hanging fruit. A point at `x = 0` between the seam
/// pair is equally near both: the old scan's first, column 0, wins.
#[test]
fn fruit_in_reach_equals_the_scan_across_the_seam_and_breaks_ties_in_site_order() {
    let mut world = fruit_world();
    let mut flora = Flora::new(fruit_flora());
    let z = 6u32;
    let mut sites = Vec::new();
    for x in [0i64, 47, 12, 30] {
        let wood = flora.config().species(Plant::Lanternberry).wood_max;
        assert!(flora.apply(&world, FloraCommand::Seed { x, z, species: Plant::Lanternberry, wood }));
        sites.push(flora.view().stands.iter().find(|s| i64::from(s.site.x) == x && s.site.z == z).expect("the stand").site);
    }
    for _ in 0..60 {
        flora.step(&mut world);
    }
    let view = world.view();
    let fv = flora.view();
    for &s in &sites {
        assert!(fv.stand_at(s).is_some_and(|st| st.fruit > 0.0), "fixture: {s:?} hangs fruit");
    }
    let crown_mid = {
        let l: Vec<i64> = fv.layers_at(sites[0]).filter(|l| l.foliage_index.is_some()).map(|l| l.cell).collect();
        let (lo, hi) = (*l.iter().min().expect("a crown"), *l.iter().max().expect("a crown"));
        0.5 * (lo + hi + 1) as f64 * VOXEL_M
    };
    let zc = (f64::from(z) + 0.5) * VOXEL_M;

    // The tie at the seam.
    let p = (0.0, crown_mid, zc);
    let scan = crate::flight::fruit_in_reach_among(&view, &fv, p, 1.0, Some(None), fv.stands.iter());
    let got = crate::flight::fruit_in_reach(&view, &fv, p, 1.0, Some(None));
    assert!(matches!(scan, Some((Bloom::Stand(s), _)) if s == sites[0]), "fixture: the scan's tie goes to column 0: {scan:?}");
    assert_eq!(got, scan, "the seam tie");

    // A sweep along the ring and across z, every restriction, two reaches.
    let mut found = 0;
    let mut k = 0.0;
    while k < RING_M {
        for &pz in &[0.2, zc, 2.8] {
            for &reach in &[0.3, 1.2] {
                let p = (k, crown_mid, pz);
                for only in [None, Some(None), Some(Some(sites[1])), Some(Some(sites[2]))] {
                    let scan = crate::flight::fruit_in_reach_among(&view, &fv, p, reach, only, fv.stands.iter());
                    let got = crate::flight::fruit_in_reach(&view, &fv, p, reach, only);
                    found += usize::from(scan.is_some());
                    assert_eq!(got, scan, "p {p:?}, reach {reach}, stands {only:?}");
                }
            }
        }
        k += 0.37;
    }
    assert!(found >= 20, "fixture: the sweep finds fruit often ({found})");
}

/// A small mixed world — grazers, lanternjaws, seedporters, a capgnawer, a shredder and
/// bellwings on the plain (some across the seam), lanternberries hanging fruit — stepped 150
/// ticks with the branch's oracles on, under `config` changed by `tweak`; per check, `(name,
/// calls, disagreements)` over the run. Each oracle compares the index with the old scan on
/// the reader's own state at that call, so zero disagreements means every read was the scan's.
#[cfg(feature = "profile")]
fn oracle_run(mut world: World, stands: &[i64], tweak: impl Fn(&mut FaunaConfig)) -> Vec<(&'static str, u64, u64)> {
    use cubarium_voxel::profile::oracle::{self, Check};
    let mut flora = Flora::new(fruit_flora());
    for &x in stands {
        let wood = flora.config().species(Plant::Lanternberry).wood_max;
        assert!(flora.apply(&world, FloraCommand::Seed { x, z: 6, species: Plant::Lanternberry, wood }));
    }
    // Everyone awake at every hour (the on/off rhythms, all on) and the remote senses read
    // every tick, so the window's readers run often in a short run.
    let mut config = crate::rhythm::fixed_config();
    for f in Founder::ALL {
        config.founders[f.index()].active = crate::Activity::Always;
    }
    config.perception.remote_hz = f64::from(crate::TICK_HZ);
    tweak(&mut config);
    let mut fauna = Fauna::new(config);
    // The lanternjaws before the seedporters in body order.
    let ground = [
        (Founder::Browser, 1, 2),
        (Founder::Browser, 46, 3),
        (Founder::Browser, 24, 9),
        (Founder::Lanternjaw, 4, 5),
        (Founder::Lanternjaw, 40, 8),
        (Founder::Seedporter, 2, 6),
        (Founder::Seedporter, 33, 4),
        (Founder::Seedporter, 6, 5),
        (Founder::Capgnawer, 12, 2),
        (Founder::Blind, 47, 10),
    ];
    for (founder, x, z) in ground {
        assert!(fauna.apply(&world, Command::IntroduceFounder { x, z, founder, stores: HUNGRY, heading_rad: 0.0 }), "{founder:?}");
    }
    for (x, z) in [(0.3, LANE_Z), (5.0, LANE_Z), (RING_M - 0.4, LANE_Z), (1.2, 1.0), (10.0, 2.0)] {
        assert!(fauna.apply(
            &world,
            Command::IntroduceAloft { pose: Pose { x, z, heading_rad: 0.0, y_m: SURFACE_M + 0.3 }, founder: BW, stores: HUNGRY },
        ));
    }
    // Each on its lineage's heuristic, out of the introduction's rest, foraging.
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
    for _ in 0..150 {
        flora.step(&mut world);
        fauna.step(&world, &mut flora);
    }
    oracle::set(false);
    Check::ALL
        .iter()
        .zip(&before)
        .map(|(&c, b)| {
            let [n, d] = oracle::read(c);
            (c.name(), n - b[0], d - b[1])
        })
        .collect()
}

#[cfg(feature = "profile")]
fn checked(delta: &[(&str, u64, u64)], name: &str) -> u64 {
    delta.iter().find(|r| r.0 == name).map_or(0, |r| r.1)
}

/// **The mixed world under its default senses: every indexed answer equals its scan** (the
/// whole-sim check: zero disagreements over the run is the same decisions as the scan path).
#[cfg(feature = "profile")]
#[test]
fn a_small_world_stepped_with_the_oracles_on_disagrees_nowhere() {
    let delta = oracle_run(fruit_world(), &[0, 20, 35], |_| {});
    eprintln!("oracle checks over the run: {delta:?}");
    assert!(checked(&delta, "fruit_reach") > 0, "fixture: the seedporters read the fruit query: {delta:?}");
    assert!(delta.iter().all(|r| r.2 == 0), "an index disagreed with its scan: {delta:?}");
}
