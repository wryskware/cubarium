//! **VH-MEND tests** (Wrysk 2026-10-28, "yeah go ahead with C"; design/veilhound.md,
//! "Hunting and feeding": "The pack
//! feeds a wounded hound"): a Veilhound lying up with its wound walks home by its route and
//! lies up at its den whatever its reserve; packmates at the den feed it as they feed pups
//! (pups first; a lean giver keeps its food); healed it hunts again; and starving
//! `desperate_s` lying up, hunger gets it up: it commits despite the wound and its wound gives
//! no chase up, until fed out of the emergency.
//!
//! Mechanisms on hand-built fixtures. Every threshold a case relies on is read from the config
//! or set by the case; no tuned default, ratio or verdict is asserted.

#[path = "predation_fixture.rs"]
#[allow(dead_code)]
mod fixture;

use super::*;
use crate::perception::{Percept, SIGHT, Track, class, posture};
use crate::{Activity, Fauna, FaunaConfig, Food, Founder, StartingStores};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Flora, FloraConfig, Site, Taken};
use fixture::{EAST, SURFACE_Y, VOXEL_M, WEST, animal, animal_mut, drive, hunting_config, introduce, place};

const CH: Founder = Founder::Chorister;
const LS: Founder = Founder::Loftstrider;

/// Arena columns and rows (0.25 m voxels): 32 m around the ring, 16 m deep.
const W: u32 = 128;
const D: u32 = 64;
const RING: f64 = W as f64 * VOXEL_M;
const MID_Z: f64 = D as f64 * VOXEL_M / 2.0;

fn arena(seed: u64) -> World {
    let mut w = World::empty(VoxelConfig {
        width: W,
        height: 10,
        depth: D,
        voxel_m: VOXEL_M,
        seed,
        day: cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() },
        ..VoxelConfig::default()
    });
    for z in 0..D {
        for x in 0..i64::from(W) {
            for y in 1..=SURFACE_Y {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

fn config() -> FaunaConfig {
    let mut c = hunting_config();
    for f in Founder::ALL {
        c.founders[f.index()].active = Activity::Always;
    }
    c.founders[LS.index()].agility = 0.0;
    c.founders[LS.index()].vigilance.mode = crate::VigilMode::None;
    c
}

fn den() -> Site {
    Site { x: 4, y: SURFACE_Y, z: D / 2 }
}

fn tac(f: &Fauna) -> Tactics {
    f.config.founder(CH).pack.expect("the Veilhound's pack table").tactics
}

fn edit_tac(f: &mut Fauna, edit: impl FnOnce(&mut Tactics)) {
    edit(&mut f.config_mut().founders[CH.index()].pack.as_mut().expect("the pack table").tactics);
}

/// A Veilhound pack of `n` founded on the arena, its den at the west end, every member under
/// its heuristic and hungry. The hounds' ids, lowest first.
fn pack_of(f: &mut Fauna, w: &World, n: usize) -> Vec<u64> {
    f.found_group(w, den(), CH, fixture::HUNTING, 0.0, n).first().copied().expect("a Veilhound pack");
    f.set_births_enabled(false);
    f.world_geometry = Some((RING, VOXEL_M));
    let teachers = f.config.teachers;
    let mut ids: Vec<u64> = f.animals().iter().filter(|a| a.founder == Some(CH) && crate::test_social::founded_hound(a)).map(|a| a.id).collect();
    ids.sort_unstable();
    for &id in &ids {
        f.controllers.set(id, crate::controller::heuristic(CH, teachers));
        animal_mut(f, id).eating = true;
    }
    ids
}

/// A loftstrider calf (a fifth of the grown body) standing at `(x, z)`.
fn calf(f: &mut Fauna, w: &World, x: f64, z: f64) -> u64 {
    let id = introduce(f, w, LS, StartingStores::FULL);
    let max = f.config.founder(LS).core.body_max;
    animal_mut(f, id).body = 0.2 * max;
    place(f, id, x, z, EAST);
    drive(f, id, 0.0, false);
    id
}

fn index(f: &Fauna, id: u64) -> usize {
    f.animals().iter().position(|a| a.id == id).expect("a live body")
}

/// Hound `me` sees exactly `bodies` now, as prey, as they stand.
fn sees(f: &mut Fauna, me: u64, bodies: &[u64]) {
    let m = animal(f, me);
    let tracks: Vec<Track> = bodies
        .iter()
        .map(|&id| {
            let o = animal(f, id);
            let (dx, dz) = crate::pose::wrapped_delta(m.pose.x, m.pose.z, o.pose.x, o.pose.z, cubarium_voxel::WrapM::ring(RING, f64::INFINITY));
            Track {
                known: true,
                id,
                lineage: o.founder.expect("a lineage").index() as u8,
                class: class::PREY,
                modes: SIGHT,
                x: o.pose.x,
                z: o.pose.z,
                y_m: o.pose.y_m,
                site: (o.site.x, o.site.y, o.site.z),
                grounded: true,
                d_m: (dx * dx + dz * dz).sqrt(),
                size_m: crate::body_of(&f.config, &o).expect("a body").length_m,
                tick: f.tick,
                heading: o.pose.heading_rad,
                posture: posture::ACTIVE,
                ..Track::default()
            }
        })
        .collect();
    let mut p = Percept::default();
    p.tracks[..tracks.len()].copy_from_slice(&tracks);
    p.n = tracks.len() as u8;
    p.tick = f.tick;
    f.side_mut(|s| {
        s.percepts.insert(me, p);
    });
}

/// One sample of hound `me`'s tactic.
fn decide(f: &mut Fauna, w: &World, flora: &Flora, me: u64) -> Actions {
    let i = index(f, me);
    f.lane(|cx| tactic(cx, i, &w.view(), &flora.view(), false, 1.0, Actions::REST, None)).expect("a pack body samples")
}

/// Hound `id` starving: reserve spent, stomach empty, both latches on.
fn starve(f: &mut Fauna, id: u64) {
    let mut a = animal_mut(f, id);
    a.reserve = 0.0;
    a.stomach = crate::Stomach::default();
    a.eating = true;
    a.emergency = true;
}

fn den_distance(f: &Fauna, id: u64) -> f64 {
    let a = animal(f, id);
    let (cx, cz) = crate::pack::centre(den(), VOXEL_M);
    let (dx, dz) = crate::pose::wrapped_delta(a.pose.x, a.pose.z, cx, cz, cubarium_voxel::WrapM::ring(RING, f64::INFINITY));
    (dx * dx + dz * dz).sqrt()
}

// ------------------------------------------------------------------ home to lie up, healed

/// **A wounded hound walks home and lies up at its den** whatever its reserve: lying up at
/// `lie_up_wound`, starving (no reserve, so the budgeted trip home refuses it: before VH-MEND
/// it lay where it stood), 8 m from its den, it walks home by its route within half a minute
/// and stays within the rest radius, still lying up. Healed under `hunt_again_wound` there, it
/// commits to a calf it senses.
#[test]
fn a_starving_hound_lying_up_walks_home_lies_up_at_the_den_and_hunts_again_healed() {
    let w = arena(3);
    let mut flora = Flora::new(FloraConfig::default());
    let mut f = Fauna::new(config());
    let h = pack_of(&mut f, &w, 1)[0];
    edit_tac(&mut f, |t| t.desperate_s = f64::INFINITY);
    let (cx, _) = crate::pack::centre(den(), VOXEL_M);
    place(&mut f, h, cx + 8.0, MID_Z, WEST);
    animal_mut(&mut f, h).pose.y_m = crate::surface_m(SURFACE_Y, VOXEL_M);
    let t = tac(&f);
    animal_mut(&mut f, h).wound = 0.5 * (t.lie_up_wound + t.give_up_wound.max(t.lie_up_wound));
    starve(&mut f, h);
    let i = index(&f, h);
    let view = w.view();
    assert!(!f.lane(|cx| crate::pack::must_walk_home(cx, i, &view)), "fixture: the budgeted trip home refuses a starving hound");
    let pk = f.config.founder(CH).pack.unwrap();
    let home_r = pk.rest_radius_m.min(pk.den_radius_m);
    let mut arrived = None;
    for k in 0..30 * u64::from(crate::TICK_HZ) {
        f.step(&w, &mut flora);
        if arrived.is_none() && den_distance(&f, h) <= home_r {
            arrived = Some(k);
        }
    }
    let a = animal(&f, h);
    assert!(arrived.is_some(), "it walked home: ended {:.2} m from the den at ({:.2}, {:.2})", den_distance(&f, h), a.pose.x, a.pose.z);
    assert!(den_distance(&f, h) <= pk.den_radius_m, "it lies up at the den: {:.2} m off", den_distance(&f, h));
    assert!(f.side().lying_up.contains_key(&h), "still lying up (unhealed, unfed)");
    assert_eq!(f.side().hounds.get(&h).and_then(|m| m.target), None, "no hunt while lying up");

    // Healed under the resume wound at the den, it hunts the calf it senses.
    let c = calf(&mut f, &w, a.pose.x + 6.0, a.pose.z);
    animal_mut(&mut f, h).wound = t.hunt_again_wound - 1e-6;
    f.tick += 1;
    sees(&mut f, h, &[c]);
    decide(&mut f, &w, &flora, h);
    let m = f.side().hounds[&h];
    assert!(m.committed && m.target == Some(c), "healed: it commits to the calf: {m:?}");
}

// ------------------------------------------------------------------ fed like a pup

/// A pack of `adults` and a litter of `young` at the den, everyone at its centre with an empty
/// stomach and no latch; the provisioning ration never binds and passes whole.
fn den_scene(adults: usize, young: u32) -> (World, Fauna, Vec<u64>, Vec<u64>) {
    let w = arena(5);
    let mut c = config();
    let mut p = c.founders[CH.index()].pack.expect("the Veilhound is a pack lineage");
    p.provision_rate_per_s = 1.0e6;
    p.provision_efficiency = 1.0;
    p.pack_size = adults;
    c.founders[CH.index()].pack = Some(p);
    let mut f = Fauna::new(c);
    f.set_births_enabled(false);
    assert!(f.apply(&w, crate::Command::FoundPack { den: den(), founder: CH, stores: StartingStores::FULL, heading_rad: 0.0 }));
    let pack = crate::test_social::carrier(&f).expect("a carrier");
    let mut adults: Vec<u64> = f.animals().iter().filter(|a| crate::test_social::hound(a)).map(|a| a.id).collect();
    adults.sort_unstable();
    let pups = if young > 0 { f.whelp(&w.view(), pack, young).expect("fixture: the breeder pays") } else { Vec::new() };
    let (cx, cz) = crate::pack::centre(den(), VOXEL_M);
    for id in adults.iter().chain(pups.iter()) {
        let mut a = animal_mut(&mut f, *id);
        a.pose.x = cx;
        a.pose.z = cz;
        a.site = den();
        a.stomach = crate::Stomach::default();
        a.eating = false;
    }
    (w, f, adults, pups)
}

fn cap(f: &Fauna, id: u64) -> f64 {
    let a = animal(f, id);
    crate::body::effective_config(&f.config, &a).reserve_of(a.body)
}

/// Carrion worth `organic` in `id`'s stomach.
fn meal_in(f: &mut Fauna, id: u64, organic: f64) {
    animal_mut(f, id).stomach.pools[Food::Carrion.index()] = Taken { organic, mineral: 0.01 * organic, energy: 2.0 * organic };
}

/// Body `id` lying up with its wound and begging.
fn wounded(f: &mut Fauna, id: u64) {
    let t = tac(f);
    animal_mut(f, id).wound = t.lie_up_wound;
    animal_mut(f, id).reserve = 0.0;
    animal_mut(f, id).eating = true;
    f.side_mut(|s| {
        s.lying_up.insert(id, crate::side::On);
    });
}

fn provision_once(f: &mut Fauna, w: &World) {
    f.lane(|cx| crate::pack::provision(cx, &w.view()));
}

/// **A packmate home with a meal feeds the wounded hound, pups first** (regurgitation): a
/// giver at its regurgitation floor with a meal feeds a begging wounded packmate lying up at
/// the den; with a begging pup too and a ration that fits the pup's room only, the pup takes
/// it all and the wounded none; a hungry grown packmate not lying up is never fed.
#[test]
fn a_giver_regurgitates_to_the_wounded_at_the_den_after_the_begging_pups() {
    // The wounded alone: fed.
    let (w, mut f, adults, _) = den_scene(2, 0);
    let (g, hurt) = (adults[0], adults[1]);
    let pk = f.config.founder(CH).pack.unwrap();
    animal_mut(&mut f, g).reserve = pk.regurgitate_reserve_fraction.max(pk.provision_reserve_fraction) * cap(&f, g);
    let meal = 0.1 * f.config.founder(CH).gut.capacity(animal(&f, g).body);
    meal_in(&mut f, g, meal);
    wounded(&mut f, hurt);
    provision_once(&mut f, &w);
    assert!(animal(&f, hurt).stomach.organic() > 0.0, "the wounded packmate is fed");
    assert!(animal(&f, g).stomach.organic() < meal, "from the giver's meal");

    // The same hungry packmate, not lying up: not fed.
    let (w, mut f, adults, _) = den_scene(2, 0);
    let (g, hungry) = (adults[0], adults[1]);
    animal_mut(&mut f, g).reserve = pk.regurgitate_reserve_fraction.max(pk.provision_reserve_fraction) * cap(&f, g);
    meal_in(&mut f, g, meal);
    animal_mut(&mut f, hungry).eating = true;
    animal_mut(&mut f, hungry).reserve = 0.0;
    provision_once(&mut f, &w);
    assert_eq!(animal(&f, hungry).stomach.organic(), 0.0, "a hungry adult not lying up is no receiver");
    assert_eq!(animal(&f, g).stomach.organic(), meal, "the giver keeps its meal");

    // A begging pup and the wounded, the ration the pup's room: the pup first, all of it.
    let (w, mut f, adults, pups) = den_scene(2, 1);
    let (g, hurt, pup) = (adults[0], adults[1], pups[0]);
    animal_mut(&mut f, g).reserve = pk.regurgitate_reserve_fraction.max(pk.provision_reserve_fraction) * cap(&f, g);
    let gb = animal(&f, g).body;
    let big = 0.5 * f.config.founder(CH).gut.capacity(gb);
    meal_in(&mut f, g, big);
    let pup_room = f.config.founder(CH).gut.capacity(animal(&f, pup).body);
    assert!(pup_room < big, "fixture: the meal is more than the pup can take");
    f.config_mut().founders[CH.index()].pack.as_mut().unwrap().provision_rate_per_s = pup_room / (gb * crate::DT);
    animal_mut(&mut f, pup).eating = true;
    wounded(&mut f, hurt);
    provision_once(&mut f, &w);
    let got = animal(&f, pup).stomach.organic();
    assert!((got - pup_room).abs() <= 1e-9 * pup_room, "the pup takes the ration: {got} of {pup_room}");
    assert_eq!(animal(&f, hurt).stomach.organic(), 0.0, "the wounded waits behind the begging pup");
    // Next tick, the pup full: the wounded takes the ration.
    provision_once(&mut f, &w);
    assert!(animal(&f, hurt).stomach.organic() > 0.0, "the pup full, the wounded is fed");
}

/// **The reserve fallback feeds the wounded too, and a lean giver keeps its food**: a giver
/// with an empty stomach above `provision_reserve_fraction` passes reserve to the wounded
/// packmate at the den; one under the floor passes none, and one with a meal under
/// `regurgitate_reserve_fraction` keeps the meal (and does not fall back on its reserve).
#[test]
fn the_reserve_fallback_feeds_the_wounded_and_a_lean_giver_keeps_its_food() {
    let pk = {
        let (_, f, _, _) = den_scene(2, 0);
        f.config.founder(CH).pack.unwrap()
    };
    // Above the floor, empty stomach: reserve passes.
    let (w, mut f, adults, _) = den_scene(2, 0);
    let (g, hurt) = (adults[0], adults[1]);
    let r = (pk.provision_reserve_fraction + 0.5 * (1.0 - pk.provision_reserve_fraction)) * cap(&f, g);
    animal_mut(&mut f, g).reserve = r;
    wounded(&mut f, hurt);
    provision_once(&mut f, &w);
    assert!(animal(&f, hurt).reserve > 0.0, "the wounded takes reserve");
    assert!(animal(&f, g).reserve >= pk.provision_reserve_fraction * cap(&f, g) - 1e-9, "never below the giver's floor");

    // Under the floor, empty stomach: none.
    let (w, mut f, adults, _) = den_scene(2, 0);
    let (g, hurt) = (adults[0], adults[1]);
    animal_mut(&mut f, g).reserve = (1.0 - 1e-9) * pk.provision_reserve_fraction * cap(&f, g);
    wounded(&mut f, hurt);
    provision_once(&mut f, &w);
    assert_eq!(animal(&f, hurt).reserve, 0.0, "a giver under its reserve floor passes none");

    // A meal, under the regurgitation floor: kept.
    let (w, mut f, adults, _) = den_scene(2, 0);
    let (g, hurt) = (adults[0], adults[1]);
    animal_mut(&mut f, g).reserve = (1.0 - 1e-9) * pk.regurgitate_reserve_fraction * cap(&f, g);
    let meal = 0.1 * f.config.founder(CH).gut.capacity(animal(&f, g).body);
    meal_in(&mut f, g, meal);
    wounded(&mut f, hurt);
    provision_once(&mut f, &w);
    assert_eq!((animal(&f, hurt).stomach.organic(), animal(&f, hurt).reserve), (0.0, 0.0), "a lean giver keeps its meal");
    assert_eq!(animal(&f, g).stomach.organic(), meal);
}

// ------------------------------------------------------------------ hunger gets it up

/// **A lone hound starving lying up gets up after `desperate_s`, not before**, and commits
/// despite its wound; on the chase its wound at `give_up_wound` does not give it up while it
/// is desperate; fed out of the emergency it lies up again and that wound gives the chase up.
/// A meal that builds reserve starts the clock again.
#[test]
fn a_loner_starving_lying_up_gets_up_after_desperate_s_and_hunts_despite_the_wound() {
    let w = arena(11);
    let flora = Flora::new(FloraConfig::default());
    let mut f = Fauna::new(config());
    let h = pack_of(&mut f, &w, 1)[0];
    let (cx, _) = crate::pack::centre(den(), VOXEL_M);
    place(&mut f, h, cx, MID_Z, EAST);
    let c = calf(&mut f, &w, cx + 6.0, MID_Z);
    let t = tac(&f);
    assert!(t.desperate_s.is_finite() && t.desperate_s > 0.0, "the case needs a finite clock");
    let clock = cubarium_voxel::ticks_at_least_one(t.desperate_s);
    animal_mut(&mut f, h).wound = t.lie_up_wound;
    starve(&mut f, h);

    // The clock starts at its first starving sample.
    sees(&mut f, h, &[c]);
    decide(&mut f, &w, &flora, h);
    let t0 = f.side().hounds[&h].starving_tick;
    assert!(t0 > 0, "the starving clock runs");
    assert_eq!(f.side().hounds[&h].target, None, "lying up: no hunt at once");

    // A tick short of `desperate_s`: still lying up.
    f.tick = t0 + clock - 1;
    sees(&mut f, h, &[c]);
    decide(&mut f, &w, &flora, h);
    assert_eq!(f.side().hounds[&h].target, None, "not before desperate_s");

    // A meal that builds its reserve starts the clock again (VH-CLOCK).
    animal_mut(&mut f, h).reserve += 2.0 * t.clock_reset_reserve * cap(&f, h);
    f.tick += 1;
    sees(&mut f, h, &[c]);
    decide(&mut f, &w, &flora, h);
    assert_eq!(f.side().hounds[&h].starving_tick, 0, "a meal that builds reserve resets the clock");
    meal_in(&mut f, h, 0.5);
    f.tick += 1;
    sees(&mut f, h, &[c]);
    decide(&mut f, &w, &flora, h);
    let t1 = f.side().hounds[&h].starving_tick;
    assert_eq!(t1, f.tick, "the latch still on: the clock starts afresh");
    assert_eq!(f.side().hounds[&h].target, None);

    // At `desperate_s`: it commits to the calf, wounded as it is.
    f.tick = t1 + clock;
    sees(&mut f, h, &[c]);
    decide(&mut f, &w, &flora, h);
    let m = f.side().hounds[&h];
    assert!(m.committed && m.target == Some(c), "desperate: it commits despite the wound: {m:?}");
    assert!(f.side().lying_up.contains_key(&h), "still lying up by the wound rule");

    // Its wound at `give_up_wound`: desperate, it hunts on.
    animal_mut(&mut f, h).wound = t.give_up_wound;
    f.tick += 1;
    sees(&mut f, h, &[c]);
    decide(&mut f, &w, &flora, h);
    assert_eq!(f.side().hounds[&h].target, Some(c), "the wound gives no desperate chase up");
    assert_eq!(f.ledger.hound_give_ups, 0);

    // Fed out of the emergency: lying up again, and the wound gives the chase up.
    animal_mut(&mut f, h).emergency = false;
    f.tick += 1;
    sees(&mut f, h, &[c]);
    decide(&mut f, &w, &flora, h);
    let m = f.side().hounds[&h];
    assert_eq!(m.target, None, "out of the emergency the wound ends the chase: {m:?}");
    assert_eq!((m.starving_tick, f.ledger.hound_give_ups), (0, 1));
}

#[path = "vh_mend_indep_tests.rs"]
mod vh_mend_indep_tests;

#[path = "vh_clock_tests.rs"]
mod vh_clock_tests;
