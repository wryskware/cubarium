//! **BONDS-CARRIER tests** (Wrysk 2026-12-04, "packmates should feed the carrier"): a giver
//! home at its den feeds a hungry grown packmate carrying a litter there, by the provisioning
//! paths that feed pups and the wounded (regurgitation, then the reserve fallback), after the
//! begging pups; a sated carrier, a carrier of no tie, and a carrier with the switch off are not
//! fed; the matter the carrier gains is the matter the giver loses.
//!
//! Mechanisms on hand-built fixtures. Every threshold a case relies on is read from the config
//! or set by the case; no tuned default is asserted.

#[path = "predation_fixture.rs"]
#[allow(dead_code)]
mod fixture;

use crate::{Activity, Fauna, FaunaConfig, Food, Founder, StartingStores};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Site, Taken};
use fixture::{SURFACE_Y, VOXEL_M, animal, animal_mut, hunting_config};

const CH: Founder = Founder::Chorister;
const W: u32 = 128;
const D: u32 = 64;

fn arena() -> World {
    let mut w = World::empty(VoxelConfig {
        width: W,
        height: 10,
        depth: D,
        voxel_m: VOXEL_M,
        seed: 5,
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
    c
}

fn den() -> Site {
    Site { x: 4, y: SURFACE_Y, z: D / 2 }
}

/// A founded pack of `adults` (ties at founding strength, one den) and a litter of `young`, all
/// at the den's centre with empty stomachs and latches off; the ration never binds and the
/// fallback passes whole (`provision_efficiency` 1). Grown ids lowest first, then the pups.
fn den_scene(adults: usize, young: u32) -> (World, Fauna, Vec<u64>, Vec<u64>) {
    let w = arena();
    let mut c = config();
    let mut p = c.founders[CH.index()].pack.expect("the Veilhound is a pack lineage");
    p.provision_rate_per_s = 1.0e6;
    p.provision_efficiency = 1.0;
    p.pack_size = adults;
    c.founders[CH.index()].pack = Some(p);
    let mut f = Fauna::new(c);
    f.set_births_enabled(false);
    assert!(f.apply(&w, crate::Command::FoundPack { den: den(), founder: CH, stores: StartingStores::FULL, heading_rad: 0.0 }));
    let breeder = crate::test_social::carrier(&f).expect("a breeder");
    let mut grown: Vec<u64> = f.animals().iter().filter(|a| crate::test_social::hound(a)).map(|a| a.id).collect();
    grown.sort_unstable();
    let pups = if young > 0 { f.whelp(&w.view(), breeder, young).expect("fixture: the breeder pays") } else { Vec::new() };
    let (cx, cz) = crate::pack::centre(den(), VOXEL_M);
    for id in grown.iter().chain(pups.iter()) {
        let mut a = animal_mut(&mut f, *id);
        a.pose.x = cx;
        a.pose.z = cz;
        a.site = den();
        a.stomach = crate::Stomach::default();
        a.eating = false;
    }
    (w, f, grown, pups)
}

fn cap(f: &Fauna, id: u64) -> f64 {
    let a = animal(f, id);
    crate::body::effective_config(&f.config, &a).reserve_of(a.body)
}

fn capacity(f: &Fauna, id: u64) -> f64 {
    f.config.founder(CH).gut.capacity(animal(f, id).body)
}

/// Carrion worth `organic` in `id`'s stomach.
fn meal_in(f: &mut Fauna, id: u64, organic: f64) {
    animal_mut(f, id).stomach.pools[Food::Carrion.index()] = Taken { organic, mineral: 0.01 * organic, energy: 2.0 * organic };
}

/// Body `id` carrying a litter of two, nothing paid yet; its reserve emptied, its latch off
/// (hungry by its empty stomach alone).
fn carrying(f: &mut Fauna, id: u64) {
    let mut a = animal_mut(f, id);
    a.reproduction.escrow = Some(crate::Escrow { young: 2, ..crate::Escrow::default() });
    a.reserve = 0.0;
    a.eating = false;
}

/// A giver able to regurgitate (at both floors) with a meal of a tenth of its stomach.
fn giver_with_meal(f: &mut Fauna, g: u64) -> f64 {
    let pk = f.config.founder(CH).pack.unwrap();
    animal_mut(f, g).reserve = pk.regurgitate_reserve_fraction.max(pk.provision_reserve_fraction) * cap(f, g);
    let meal = 0.1 * capacity(f, g);
    meal_in(f, g, meal);
    meal
}

fn provision_once(f: &mut Fauna, w: &World) {
    f.lane(|cx| crate::pack::provision(cx, &w.view()));
}

/// **A giver home with a meal feeds a hungry carrier, and the carrier gains what it loses**: a
/// carrier with an empty stomach and its latch off (hungry by its stomach) takes raw food from
/// a packmate's meal; the giver's stomach falls by exactly what the carrier's rises, every food
/// class alike, and the ledger books one carrier feeding of that organic matter.
#[test]
fn a_giver_regurgitates_to_a_hungry_carrier_and_the_matter_moves_whole() {
    let (w, mut f, grown, _) = den_scene(2, 0);
    let (c, g) = (grown[0], grown[1]);
    let meal = giver_with_meal(&mut f, g);
    carrying(&mut f, c);
    assert!(crate::pack::hungry(&f.config, &animal(&f, c)), "fixture: the carrier is hungry by its stomach");
    let (gs, cs) = (animal(&f, g).stomach, animal(&f, c).stomach);
    provision_once(&mut f, &w);
    let got = animal(&f, c).stomach.organic() - cs.organic();
    let lost = gs.organic() - animal(&f, g).stomach.organic();
    assert!(got > 0.0, "the carrier is fed");
    assert!(lost <= meal);
    assert!((got - lost).abs() <= 1e-12 * meal, "what the carrier gains the giver loses: {got} vs {lost}");
    let (gm, cm) = (animal(&f, g).stomach.pools[Food::Carrion.index()], animal(&f, c).stomach.pools[Food::Carrion.index()]);
    assert!((gs.pools[Food::Carrion.index()].mineral - gm.mineral - cm.mineral).abs() <= 1e-12, "mineral conserved");
    assert!((gs.pools[Food::Carrion.index()].energy - gm.energy - cm.energy).abs() <= 1e-12, "energy conserved");
    assert_eq!(f.ledger.carrier_feeds, 1, "one carrier feeding booked");
    assert!((f.ledger.carrier_fed_organic - got).abs() <= 1e-12 * meal, "the organic booked is what moved");
}

/// **Only a hungry packmate carrier, and only with the switch on**: a sated carrier (its stomach
/// at the full line, latch off), a carrier of another odour (BONDS-ODOUR: not the giver's
/// pack; this was "one the giver holds no tie to"), and a hungry carrier under
/// a giver whose lineage has `feed_carrier` off are not fed, and the giver keeps its meal.
#[test]
fn a_sated_carrier_a_stranger_and_the_switch_off_get_nothing() {
    // Sated.
    let (w, mut f, grown, _) = den_scene(2, 0);
    let (c, g) = (grown[0], grown[1]);
    let meal = giver_with_meal(&mut f, g);
    carrying(&mut f, c);
    let full = f.config.founder(CH).gut.full_tolerance * capacity(&f, c);
    meal_in(&mut f, c, full);
    assert!(!crate::pack::hungry(&f.config, &animal(&f, c)), "fixture: sated");
    provision_once(&mut f, &w);
    assert_eq!(animal(&f, g).stomach.organic(), meal, "a sated carrier takes nothing");
    assert_eq!(f.ledger.carrier_feeds, 0);

    // Another odour, and no tie: the giver's slots emptied, so the carrier is a stranger to it.
    let (w, mut f, grown, _) = den_scene(2, 0);
    let (c, g) = (grown[0], grown[1]);
    let meal = giver_with_meal(&mut f, g);
    carrying(&mut f, c);
    f.lane(|cx| {
        cx.side.bonds.remove(&g);
    });
    // Not `FOUNDING_GROUP_TAG | c`: the founded group's key is its first member's label, and
    // `c` is that member, so that is the giver's own odour.
    let other = crate::FOUNDING_GROUP_TAG | 999_999;
    assert_ne!(f.odour_of(g).and_then(|o| o.key()), Some(other), "fixture: a key the group does not carry");
    crate::test_social::set_odour(&mut f, c, other);
    assert!(!crate::pack::packmate(&f, g, c), "fixture: another odour");
    provision_once(&mut f, &w);
    assert_eq!(animal(&f, g).stomach.organic(), meal, "a stranger carrier takes nothing");

    // The switch off.
    let (w, mut f, grown, _) = den_scene(2, 0);
    let (c, g) = (grown[0], grown[1]);
    f.config_mut().founders[CH.index()].pack.as_mut().unwrap().tactics.feed_carrier = false;
    let meal = giver_with_meal(&mut f, g);
    carrying(&mut f, c);
    provision_once(&mut f, &w);
    assert_eq!(animal(&f, g).stomach.organic(), meal, "switch off: the giver keeps its meal");
    assert_eq!(animal(&f, c).stomach.organic(), 0.0);
}

/// **Begging pups first**: with a begging pup and a hungry carrier at the den and a ration the
/// pup's stomach takes whole, the pup takes it and the carrier none; with the pup full, the
/// next tick's ration goes to the carrier.
#[test]
fn the_begging_pups_are_fed_before_the_carrier() {
    let (w, mut f, grown, pups) = den_scene(2, 1);
    let (c, g, pup) = (grown[0], grown[1], pups[0]);
    let pk = f.config.founder(CH).pack.unwrap();
    animal_mut(&mut f, g).reserve = pk.regurgitate_reserve_fraction.max(pk.provision_reserve_fraction) * cap(&f, g);
    let gb = animal(&f, g).body;
    let big = 0.5 * capacity(&f, g);
    meal_in(&mut f, g, big);
    let pup_room = capacity(&f, pup);
    assert!(pup_room < big, "fixture: the meal is more than the pup can take");
    f.config_mut().founders[CH.index()].pack.as_mut().unwrap().provision_rate_per_s = pup_room / (gb * crate::DT);
    animal_mut(&mut f, pup).eating = true;
    carrying(&mut f, c);
    provision_once(&mut f, &w);
    let got = animal(&f, pup).stomach.organic();
    assert!((got - pup_room).abs() <= 1e-9 * pup_room, "the pup takes the ration: {got} of {pup_room}");
    assert_eq!(animal(&f, c).stomach.organic(), 0.0, "the carrier waits behind the begging pup");
    provision_once(&mut f, &w);
    assert!(animal(&f, c).stomach.organic() > 0.0, "the pup full, the carrier is fed");
}

/// **The reserve fallback feeds a carrier, above the giver's floor only**: a giver with an
/// empty stomach above `provision_reserve_fraction` passes reserve to the hungry carrier,
/// never going under its floor, and the carrier's reserve rises by what the giver's falls (the
/// fixture's efficiency is 1); one under its floor passes none.
#[test]
fn the_reserve_fallback_feeds_a_carrier_above_the_givers_floor() {
    let (w, mut f, grown, _) = den_scene(2, 0);
    let (c, g) = (grown[0], grown[1]);
    let pk = f.config.founder(CH).pack.unwrap();
    let r = (pk.provision_reserve_fraction + 0.5 * (1.0 - pk.provision_reserve_fraction)) * cap(&f, g);
    animal_mut(&mut f, g).reserve = r;
    carrying(&mut f, c);
    provision_once(&mut f, &w);
    let got = animal(&f, c).reserve;
    let lost = r - animal(&f, g).reserve;
    assert!(got > 0.0, "the carrier takes reserve");
    assert!((got - lost).abs() <= 1e-12 * r, "efficiency 1: what it gains the giver loses ({got} vs {lost})");
    assert!(animal(&f, g).reserve >= pk.provision_reserve_fraction * cap(&f, g) - 1e-9, "never below the giver's floor");
    assert_eq!(f.ledger.carrier_feeds, 1);
    assert!((f.ledger.carrier_fed_organic - got).abs() <= 1e-12 * r);

    let (w, mut f, grown, _) = den_scene(2, 0);
    let (c, g) = (grown[0], grown[1]);
    animal_mut(&mut f, g).reserve = (1.0 - 1e-9) * pk.provision_reserve_fraction * cap(&f, g);
    carrying(&mut f, c);
    provision_once(&mut f, &w);
    assert_eq!(animal(&f, c).reserve, 0.0, "a giver under its floor passes none");
    assert_eq!(f.ledger.carrier_feeds, 0);
}

/// **The scene: a fed packmate keeps a carrier's gestation paid** (whole ticks, births on): a
/// carrier at the den with a reserve of a ten-thousandth of its cap and an empty stomach, its
/// packmate beside it fed (reserve full, latch off). With `feed_carrier` off the gestation
/// fails within ten seconds (its reserve cannot pay an instalment); with it on, over the same
/// ten seconds, the packmate feeds it, every instalment is paid (the escrow's ticks advance one
/// a tick) and no gestation fails. The fixture's ration never binds: the mechanism, not a rate.
#[test]
fn a_fed_packmate_keeps_a_carriers_gestation_paid() {
    let run = |feed: bool| {
        let (w, mut f, grown, _) = den_scene(2, 0);
        let mut flora = cubarium_voxel_flora::Flora::new(cubarium_voxel_flora::FloraConfig::default());
        f.config_mut().founders[CH.index()].pack.as_mut().unwrap().tactics.feed_carrier = feed;
        f.set_births_enabled(true);
        let teachers = f.config.teachers;
        for &id in &grown {
            f.controllers.set(id, crate::controller::heuristic(CH, teachers));
        }
        let (c, g) = (grown[0], grown[1]);
        carrying(&mut f, c);
        animal_mut(&mut f, c).reserve = 1e-4 * cap(&f, c);
        animal_mut(&mut f, g).reserve = cap(&f, g);
        let failed0 = f.ledger.gestations_failed;
        let n = 10 * u64::from(crate::TICK_HZ);
        let mut failed_at = None;
        for k in 1..=n {
            f.step(&w, &mut flora);
            if failed_at.is_none() && f.ledger.gestations_failed > failed0 {
                failed_at = Some(k);
            }
        }
        let escrow = f.animals().iter().find(|a| a.id == c).and_then(|a| a.reproduction.escrow);
        (failed_at, escrow, f.ledger.carrier_feeds, n)
    };
    let (failed_at, _, feeds, _) = run(false);
    eprintln!("feed_carrier off: failed at tick {failed_at:?}, carrier feedings {feeds}");
    assert!(failed_at.is_some(), "fixture: unfed, the carrier's gestation fails within ten seconds");
    assert_eq!(feeds, 0);
    let (failed_at, escrow, feeds, n) = run(true);
    assert_eq!(failed_at, None, "fed, no gestation fails");
    let e = escrow.expect("the gestation runs on");
    eprintln!("feed_carrier on: {n} ticks, escrow ticks {} paid {:.6}, carrier feedings {feeds}", e.ticks, e.organic);
    assert_eq!(e.ticks, n, "an instalment every tick");
    assert!(feeds > 0, "the packmate fed it: {feeds} feedings");
}

// ------------------------------------------------------------------ BONDS-STAY: the nursing mother

/// The den scene with one newborn: the grown ids, the mother (the pup's own) and a packmate
/// giver, the pup sated (latch off, so it does not beg) and the mother hungry by her empty
/// stomach with her reserve emptied.
fn nursing_scene() -> (World, Fauna, u64, u64, u64) {
    let (w, mut f, grown, pups) = den_scene(2, 1);
    let pup = pups[0];
    let m = animal(&f, pup).mother.expect("fixture: the pup's mother");
    let g = *grown.iter().find(|&&id| id != m).expect("fixture: a packmate");
    let mut a = animal_mut(&mut f, m);
    a.reserve = 0.0;
    a.eating = false;
    a.reproduction.escrow = None;
    drop(a);
    (w, f, m, g, pup)
}

fn nursing(f: &mut Fauna, id: u64) -> bool {
    let a = animal(f, id);
    f.lane(|cx| crate::pack::nursing(&*cx, &a))
}

/// **A nursing mother is fed like a carrier** (BONDS-STAY, Wrysk 2026-12-05: "she stays and is
/// fed like wolves do": near term and while nursing she relies on her packmates): a mother with
/// a newborn of her own at the den, hungry (empty stomach) and leaner than the giver, takes raw
/// food from a packmate's meal; the giver's stomach falls by what hers rises, and one feeding is
/// booked with the carriers'.
#[test]
fn a_nursing_mother_is_fed_like_a_carrier() {
    let (w, mut f, m, g, _) = nursing_scene();
    let meal = giver_with_meal(&mut f, g);
    assert!(nursing(&mut f, m), "fixture: she nurses a pup under the travel age");
    assert!(crate::pack::hungry(&f.config, &animal(&f, m)), "fixture: hungry by her stomach");
    let (gs, ms) = (animal(&f, g).stomach.organic(), animal(&f, m).stomach.organic());
    provision_once(&mut f, &w);
    let got = animal(&f, m).stomach.organic() - ms;
    let lost = gs - animal(&f, g).stomach.organic();
    assert!(got > 0.0, "the mother is fed");
    assert!(lost <= meal);
    assert!((got - lost).abs() <= 1e-12 * meal, "what she gains the giver loses: {got} vs {lost}");
    assert_eq!(f.ledger.carrier_feeds, 1, "one feeding booked with the carriers'");
    assert!((f.ledger.carrier_fed_organic - got).abs() <= 1e-12 * meal);
}

/// **Not a nursing mother, not fed**: her pup aged to the travel age (she no longer nurses);
/// or her reserve fraction at the giver's own (not leaner); or the giver's `feed_carrier` off:
/// the giver keeps its meal and nothing is booked.
#[test]
fn a_mother_whose_pup_travels_a_fatter_mother_and_the_switch_off_get_nothing() {
    let pk = Fauna::new(config()).config.founder(CH).pack.unwrap();
    let travel_ticks = (pk.pup_travel_age_fraction * pk.independence_age_s / crate::DT).ceil() as u64;
    assert!(travel_ticks as f64 * crate::DT < pk.independence_age_s, "fixture: the travel age inside dependence");
    for case in ["travels", "fatter", "switch off"] {
        let (w, mut f, m, g, pup) = nursing_scene();
        let meal = giver_with_meal(&mut f, g);
        match case {
            "travels" => {
                animal_mut(&mut f, pup).age_ticks = travel_ticks;
                assert!(!nursing(&mut f, m), "fixture: her pup travels");
            }
            "fatter" => {
                let share = animal(&f, g).reserve / cap(&f, g);
                let c = cap(&f, m);
                animal_mut(&mut f, m).reserve = share * c;
            }
            _ => f.config_mut().founders[CH.index()].pack.as_mut().unwrap().tactics.feed_carrier = false,
        }
        assert!(crate::pack::hungry(&f.config, &animal(&f, m)), "{case}: fixture: hungry");
        provision_once(&mut f, &w);
        assert_eq!(animal(&f, g).stomach.organic(), meal, "{case}: the giver keeps its meal");
        assert_eq!(f.ledger.carrier_feeds, 0, "{case}: nothing booked");
    }
}

// ------------------------------------------------------------------ BONDS-STAY: the order at the den

/// **The mother before the wounded** (BONDS-STAY, Wrysk 2026-12-05, "1, pups then the mother
/// then wounded"): a pack of three at the den with a newborn not begging (latch off); a giver
/// with a meal smaller than either receiver's empty stomach (the ration does not bind, so the
/// first in the order takes it all); the pup's mother hungry by her empty stomach with a tenth
/// of her reserve cap (leaner than the giver); a third hound lying up with its wound, begging,
/// its reserve empty (leaner than the mother, so an order by leanness alone would feed it
/// first). The mother takes the meal and the wounded none. With the mother not leaner than the
/// giver (her reserve fraction at the giver's), or sated (her stomach at the full line, latch
/// off; her reserve still a tenth), the wounded takes it and the mother none.
#[test]
fn a_giver_feeds_a_hungry_leaner_mother_before_the_wounded() {
    for case in ["mother first", "not leaner", "sated"] {
        let (w, mut f, grown, pups) = den_scene(3, 1);
        let pup = pups[0];
        let m = animal(&f, pup).mother.expect("fixture: the pup's mother");
        let others: Vec<u64> = grown.iter().copied().filter(|&id| id != m).collect();
        let (g, hurt) = (others[0], others[1]);
        let meal = giver_with_meal(&mut f, g);
        let tenth = 0.1 * cap(&f, m);
        {
            let mut a = animal_mut(&mut f, m);
            a.reproduction.escrow = None;
            a.reserve = tenth;
            a.eating = false;
        }
        {
            let lie_up = f.config.founder(CH).pack.unwrap().tactics.lie_up_wound;
            let mut a = animal_mut(&mut f, hurt);
            a.wound = lie_up;
            a.reserve = 0.0;
            a.eating = true;
        }
        f.side_mut(|s| {
            s.lying_up.insert(hurt, crate::side::On);
        });
        match case {
            "mother first" => {}
            "not leaner" => {
                let share = animal(&f, g).reserve / cap(&f, g);
                let c = cap(&f, m);
                animal_mut(&mut f, m).reserve = share * c;
            }
            _ => {
                let full = f.config.founder(CH).gut.full_tolerance * capacity(&f, m);
                meal_in(&mut f, m, full);
                assert!(!crate::pack::hungry(&f.config, &animal(&f, m)), "{case}: fixture: sated");
            }
        }
        assert!(nursing(&mut f, m), "{case}: fixture: she nurses a pup under the travel age");
        assert!(!animal(&f, pup).eating, "{case}: fixture: the pup does not beg");
        assert!(meal < capacity(&f, m) && meal < capacity(&f, hurt), "{case}: fixture: the meal fits either stomach");
        assert!(animal(&f, hurt).reserve / cap(&f, hurt) < animal(&f, m).reserve / cap(&f, m), "{case}: fixture: the wounded is the leaner");
        let ms = animal(&f, m).stomach.organic();
        provision_once(&mut f, &w);
        let (to_mother, to_hurt) = (animal(&f, m).stomach.organic() - ms, animal(&f, hurt).stomach.organic());
        if case == "mother first" {
            assert!(to_mother > 0.0, "{case}: the hungry leaner mother is fed");
            assert_eq!(to_hurt, 0.0, "{case}: the wounded waits behind her");
            assert_eq!(f.ledger.carrier_feeds, 1, "{case}: booked with the carriers'");
        } else {
            assert_eq!(to_mother, 0.0, "{case}: the mother takes nothing");
            assert!(to_hurt > 0.0, "{case}: the wounded is fed");
            assert_eq!(f.ledger.carrier_feeds, 0, "{case}: nothing booked with the carriers'");
        }
    }
}
