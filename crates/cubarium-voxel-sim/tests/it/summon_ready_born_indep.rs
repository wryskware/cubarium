//! SUMMON-GROWN-TESTS (independent pass on d27b6162 + 71d792c1): colonists wait until at least
//! `born_share` of the world's huntable bodies were born in the world rather than placed
//! (Wrysk, 2026-10-25). The rule as given: the share is over every huntable body in the world;
//! an empty herd has share 0; a share of 0 turns the gate off; the menu's reason names the
//! shortfall in plain words.
//!
//! Bodies come from the real paths only: placements and dev calves from `Sim::edit`, live births
//! and hatchings from stepping the sim. No test sets `reproduction.native` or `mother` by hand,
//! so a placement that marked bodies born, or a rule that read `mother` instead of birth, shows.
//!
//! Every knob the rule reads is set here; `days` is 0 (no food need) except where a test asks
//! for a food shortfall, so the birth gate is seen on its own.

use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony::readiness::{self, Part, Readiness};
use cubarium_voxel_fauna::{Activity, BodySpec, BodyStage, Fauna, FaunaConfig, Food, Founder, Placed, DT};
use cubarium_voxel_flora::{Deposit, DepositKind, Flora, FloraConfig, Site};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::{ScheduleMode, Sim, SimConfig};

const V: f64 = 0.25;
const TOP: u32 = 2;
const W: u32 = 32;
const D: u32 = 12;
const PARTY: u32 = 3;

fn world() -> World {
    let day = DayClock { mode: DayMode::Off, length_min: 10.0, ..Default::default() };
    let mut world = World::empty(VoxelConfig { width: W, height: 8, depth: D, voxel_m: V, seed: 5, day, ..VoxelConfig::default() });
    for z in 0..D {
        for x in 0..W {
            for y in 1..=TOP {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    world
}

/// The knobs: the reach covers the whole small world, no food need (`days` 0), no least prey
/// body, a half share born. Grazers conceive at once and carry four ticks; the shredder's eggs
/// hatch two ticks after they are laid, in any litter.
fn config() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    let l = &mut c.settlement.landing;
    l.party = PARTY;
    l.provisions_days = 1.0;
    l.ready.reach_m = 100.0;
    l.ready.days = 0.0;
    l.ready.prey_take = 0.5;
    l.ready.prey_share = 0.5;
    l.ready.fruit_share = 0.0;
    l.ready.born_share = 0.5;
    l.ready.site_step_m = 1.0;
    l.ready.pack_clear_m = 2.0;
    l.ready.prey_min_body_share = 0.0;
    c.settlement.store_organic = 1e9;
    for f in [Founder::Browser, Founder::Blind] {
        c.founders[f.index()].active = Activity::Always;
    }
    let b = &mut c.founders[Founder::Browser.index()].core;
    b.reserve_cap = 10.0;
    b.reproduction.surplus_hold_s = DT;
    b.reproduction.surplus_share = 1.0;
    b.reproduction.gestation_s = 4.0 * DT;
    let r = &mut c.founders[Founder::Blind.index()].core.reproduction;
    r.incubation_s = 2.0 * DT;
    r.litter_min = 0.0; // any litter takes its egg
    c
}

fn sim() -> Sim {
    let mut sim = Sim::new(world(), Flora::new(FloraConfig::default()), Fauna::new(config()), SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    sim.set_mode(ScheduleMode::Static);
    sim
}

fn place(s: &mut Sim, f: Founder, stage: BodyStage, x: u32, z: u32) -> Placed {
    s.edit(|e| e.place_animal(f, At::Face { x, y: TOP, z }, BodySpec { stage, fullness: Some(1.0), ..BodySpec::default() }))
        .unwrap_or_else(|e| panic!("fixture: a placed {f:?} {stage:?}: {e}"))
}

fn adult(s: &mut Sim, f: Founder, x: u32, z: u32) -> u64 {
    match place(s, f, BodyStage::Adult, x, z) {
        Placed::Body { id, .. } => id,
        other => panic!("fixture: an adult {f:?}: {other:?}"),
    }
}

fn set_ready(s: &mut Sim, f: impl FnOnce(&mut cubarium_voxel_fauna::ReadyKnobs)) {
    let mut c = s.fauna().config().clone();
    f(&mut c.settlement.landing.ready);
    s.fauna_mut().replace_config(c).expect("fixture: the knobs");
}

fn parts(r: &Readiness) -> Vec<Part> {
    r.short.iter().map(|s| s.part).collect()
}

fn ids(s: &Sim) -> Vec<u64> {
    s.fauna().view().animals.iter().map(|a| a.id).collect()
}

fn colonists(s: &Sim) -> usize {
    s.fauna().view().animals.iter().filter(|a| a.founder == Some(Founder::Colonist)).count()
}

/// Placed adults and dev-placed calves (whose `mother` is set) are not born here; young from a
/// real gestation are. Two placed grazers: 0 of 2. Their live births make 2 + b bodies with b
/// born, ready exactly when b ≥ (2 + b)/2, i.e. b ≥ 2. A calf placed beside each mother then
/// adds to the herd but not to the born. Newborns under the least prey body leave both counts.
#[test]
fn summon_ready_born_counts_live_births_and_never_placed_bodies_or_placed_calves() {
    let mut s = sim();
    let mothers = [adult(&mut s, Founder::Browser, 6, 6), adult(&mut s, Founder::Browser, 20, 6)];
    let r = s.readiness();
    assert_eq!((r.born_animals, r.huntable_animals), (0, 2), "placed adults are not born here: {r:?}");
    assert!(!r.ready && parts(&r) == vec![Part::Born], "{r:?}");
    assert!(r.why().contains("0 of 2 huntable animals born here") && r.why().contains("50%"), "the reason names the shortfall: {}", r.why());

    // Real live births.
    let before = ids(&s);
    let born_before = s.fauna().born_by_founder()[Founder::Browser.index()];
    for _ in 0..40 {
        s.step();
        if s.fauna().born_by_founder()[Founder::Browser.index()] >= born_before + 2 {
            break;
        }
    }
    let births = (s.fauna().born_by_founder()[Founder::Browser.index()] - born_before) as u32;
    assert!(births >= 1, "fixture: a grazer gave birth within 40 ticks");
    let young: Vec<u64> = ids(&s).into_iter().filter(|id| !before.contains(id)).collect();
    assert_eq!(young.len() as u32, births, "fixture: every newborn lives and nothing else arrived");
    assert!(mothers.iter().all(|&m| s.fauna().view().animal(m).is_some()), "fixture: the mothers live");
    let r = s.readiness();
    assert_eq!((r.born_animals, r.huntable_animals), (births, 2 + births), "{r:?}");
    assert_eq!(r.ready, 2 * births >= 2 + births, "born {births} of {}: {r:?}", 2 + births);
    if !r.ready {
        assert!(r.why().contains(&format!("{births} of {} huntable animals born here", 2 + births)), "{}", r.why());
    }

    // Newborns too small to hunt are neither born prey nor prey: only the two placed adults count.
    let newborn_body = young.iter().map(|&id| s.fauna().view().animal(id).unwrap().body).fold(0.0, f64::max);
    let adult_body = mothers.iter().map(|&id| s.fauna().view().animal(id).unwrap().body).fold(f64::INFINITY, f64::min);
    assert!(newborn_body < adult_body, "fixture: newborns are smaller than the adults");
    let colonist_body = s.fauna().config().founder(Founder::Colonist).core.body_max;
    set_ready(&mut s, |k| k.prey_min_body_share = 0.5 * (newborn_body + adult_body) / colonist_body);
    let r = s.readiness();
    assert_eq!((r.born_animals, r.huntable_animals), (0, 2), "small born bodies are not huntable, so not counted: {r:?}");
    assert!(!r.ready && parts(&r) == vec![Part::Born], "{r:?}");
    set_ready(&mut s, |k| k.prey_min_body_share = 0.0);

    // Dev calves: a mother on record, yet placed.
    let calved = s.edit(|e| e.calve(Founder::Browser, 1, 0.0, Some(1.0), None, None));
    assert!(calved.refused.is_empty(), "fixture: {:?}", calved.refused);
    assert!(!calved.calves.is_empty(), "fixture: calves placed");
    for &(calf, mother) in &calved.calves {
        assert_eq!(s.fauna().view().animal(calf).unwrap().mother, Some(mother), "fixture: the calf has its mother");
    }
    let c = calved.calves.len() as u32;
    let r = s.readiness();
    let herd = 2 + births + c;
    assert_eq!((r.born_animals, r.huntable_animals), (births, herd), "placed calves count in the herd, not as born: {r:?}");
    assert_eq!(r.ready, 2 * births >= herd, "born {births} of {herd}: {r:?}");
    if !r.ready {
        assert!(parts(&r) == vec![Part::Born] && r.why().contains(&format!("{births} of {herd} huntable animals born here")), "{}", r.why());
    }
}

/// A hatchling has no mother on record and is still born here. One placed grazer and one
/// shredder egg: before the hatch 0 of 1 (an egg is not a body); after it 1 of 2, which meets a
/// half exactly and fails just over it.
#[test]
fn summon_ready_born_counts_a_motherless_hatchling() {
    let mut s = sim();
    adult(&mut s, Founder::Browser, 6, 6);
    let bed = Site { x: 20, y: TOP, z: 6 };
    assert!(s.flora_mut().deposit_recycled(bed, Deposit { kind: DepositKind::Litter, organic: 1.0, mineral: 0.1, energy: 1.0 }), "fixture: a litter bed");
    assert!(matches!(place(&mut s, Founder::Blind, BodyStage::Egg, 20, 6), Placed::Eggs { eggs: 1, .. }), "fixture: one egg");
    let r = s.readiness();
    assert_eq!((r.born_animals, r.huntable_animals), (0, 1), "{r:?}");
    let before = ids(&s);
    for _ in 0..20 {
        s.step();
        if s.fauna().view().animals.len() > before.len() {
            break;
        }
    }
    let new: Vec<u64> = ids(&s).into_iter().filter(|id| !before.contains(id)).collect();
    assert_eq!(new.len(), 1, "fixture: the egg hatched within 20 ticks");
    let h = *s.fauna().view().animal(new[0]).unwrap();
    assert_eq!((h.founder, h.mother), (Some(Founder::Blind), None), "fixture: a motherless hatchling");
    assert!(readiness::huntable(s.fauna().config(), &h), "fixture: the hatchling is huntable prey");
    let r = s.readiness();
    assert_eq!((r.born_animals, r.huntable_animals), (1, 2), "{r:?}");
    assert!(r.ready && r.why().is_empty(), "1 of 2 meets a half: {r:?}");
    set_ready(&mut s, |k| k.born_share = 0.51);
    let r = s.readiness();
    assert!(!r.ready && parts(&r) == vec![Part::Born], "1 of 2 falls short of 0.51: {r:?}");
}

/// The gate is not dropped when food also falls short: both are named, the summon is refused
/// and lands nobody. With the share at 0 only food is left.
#[test]
fn summon_ready_born_shortfall_is_named_beside_a_food_shortfall() {
    let mut s = sim();
    let mut c = s.fauna().config().clone();
    c.settlement.landing.ready.days = 20.0;
    let p = &mut c.founders[Founder::Colonist.index()];
    p.core.maintenance_per_s = 1e-2; // a need far above two grazers' meat
    p.yield_by_food[Food::Carrion.index()] = 0.5;
    p.yield_by_food[Food::Fruit.index()] = 0.5;
    s.fauna_mut().replace_config(c).expect("fixture: the knobs");
    adult(&mut s, Founder::Browser, 6, 6);
    adult(&mut s, Founder::Browser, 20, 6);
    let r = s.readiness();
    let p = parts(&r);
    assert!(r.prey + r.fruit < r.need, "fixture: food falls short: {r:?}");
    assert!(p.contains(&Part::Born) && p.iter().any(|&q| q != Part::Born), "both food and birth are short: {p:?}");
    let why = r.why();
    assert!(why.contains("prey") || why.contains("food"), "{why}");
    assert!(why.contains("0 of 2 huntable animals born here"), "{why}");
    let err = s.summon().unwrap_err();
    assert!(err.contains("born here"), "the refusal gives the birth shortfall: {err}");
    assert_eq!(colonists(&s), 0);
    set_ready(&mut s, |k| k.born_share = 0.0);
    let r = s.readiness();
    assert!(!r.ready && !parts(&r).contains(&Part::Born), "0 turns the gate off, food still short: {r:?}");
}

/// With no dry land anywhere the report still names the birth shortfall of the world's herd
/// (it is world-wide, not a property of a site); with the share at 0, only the site.
#[test]
fn summon_ready_born_shortfall_is_named_when_there_is_no_dry_land() {
    let mut s = sim();
    adult(&mut s, Founder::Browser, 6, 6);
    adult(&mut s, Founder::Browser, 20, 6);
    for z in 0..D {
        for x in 0..W {
            assert!(s.world_mut().apply(WorldCommand::AddWater { x: i64::from(x), y: TOP + 1, z, volume_m3: V * V * V }) > 0.0, "fixture: water at ({x}, {z})");
        }
    }
    let r = s.readiness();
    assert!(r.site.is_none(), "fixture: no dry land: {r:?}");
    let mut p = parts(&r);
    p.sort_by_key(|q| format!("{q:?}"));
    assert_eq!(p, vec![Part::Born, Part::Site], "{r:?}");
    assert_eq!((r.born_animals, r.huntable_animals), (0, 2), "{r:?}");
    assert!(r.why().contains("no dry land") && r.why().contains("0 of 2 huntable animals born here"), "{}", r.why());
    set_ready(&mut s, |k| k.born_share = 0.0);
    assert_eq!(parts(&s.readiness()), vec![Part::Site]);
}
