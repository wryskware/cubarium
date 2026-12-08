//! **ECO-LJ-YOUNG** (Wrysk, 2026-11-30, design/fauna.md, "Young and growing up":
//! "also let hostless lanternjaw
//! young scavenge free instead of dying"). The rule is LJ-QUEST's, already on main: a young that
//! hatches with no host in contact looks for one, and past its give-up lives free on the
//! lanternjaw's own food, carrion, by its heuristic and the hunt layer's meal step. These cases
//! hold the decision on the real stepped rules, so a later change cannot quietly turn it into a
//! death:
//! - a hostless young, its quest given up, with a carcass in reach eats from it and lives past
//!   the tick its twin with no food starves; the carcass loses what its mouth took;
//! - with no food in reach it starves (`Starved`), as before;
//! - a young hatched onto a host rides it and takes nothing off the ground;
//! - the free young's life is the same at 1, 2 and 8 threads, and a save taken mid-meal loads
//!   and steps as the world never saved.
//! (A young that finds a host while it still looks: `lj_quest_independent_tests`'
//! `ordinary_ticks_walk_the_hatchling_to_contact_and_book_a_first_rider`; one past its give-up
//! stays free: `timeout_is_not_early_and_leaves_a_living_free_juvenile_permanently`.)
//!
//! **The pace.** A lanternjaw's reserve and gut run on game hours (a hatchling's spare reserve
//! lasts about half a game day; a meal digests over about 20 game minutes), too long to step
//! here. [`config`] runs its metabolism [`PACE`] times faster, every part alike (upkeep, motor
//! cost, bite, digestion time), so the gut still yields the same multiple of upkeep and every
//! comparison is the shipped rule's, on a shorter clock. No expectation reads a tuned number:
//! each case compares a twin with a twin, or the rule's own conservation.

use super::births;
use super::predation_fixture::*;
use crate::{Clutch, Command, Departure, Dormancy, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::World;
use cubarium_voxel_flora::{Flora, FloraConfig, Site};

const LJ: Founder = Founder::Lanternjaw;
const START: u64 = 100;
/// The metabolism's time compression (module docs).
const PACE: f64 = 200.0;
/// The egg's face: 4 m along the plain's lane.
const EGG: Site = Site { x: 16, y: SURFACE_Y, z: 6 };
/// The hatchling's spare reserve, as a share of its body: what its egg held over `body_min`.
const SPARE: f64 = 0.2;
/// Ticks every free-life case may run: long past the no-food twin's starving (a hatchling's
/// spare reserve at the paced upkeep lasts about 100 s, 2,000 ticks).
const MAX_TICKS: u32 = 6_000;

/// The lanternjaw awake at every hour (the fixture's), hatching quests on with a 0.5 s give-up,
/// every dusk drawing, no adult block, eggs free of upkeep; its metabolism paced, and no
/// growth, so its body stays at `body_min` and starving is its reserve running out.
fn config() -> FaunaConfig {
    let mut c = hunting_config();
    c.hatch_quest = true;
    c.hatch_chance_per_dusk = 1.0;
    c.parasite_switch = true;
    c.parasite_switch_give_up_s = 0.5;
    c.predation.hatch_suppress = false;
    c.predation.egg_upkeep_per_s = 0.0;
    let p = &mut c.founders[LJ.index()];
    p.core.maintenance_per_s *= PACE;
    p.motor_respiration_per_s *= PACE;
    p.gut.bite_per_body_s *= PACE;
    for t in p.gut.digestion_s.iter_mut() {
        *t /= PACE;
    }
    p.core.growth_max_per_s = 0.0;
    c
}

/// The egg's centre, metres.
fn egg_m() -> (f64, f64) {
    ((f64::from(EGG.x) + 0.5) * VOXEL_M, (f64::from(EGG.z) + 0.5) * VOXEL_M)
}

/// One dormant lanternjaw egg on [`EGG`] holding `body_min · (1 + SPARE)`, its footfall met,
/// hatched at a dusk: the young's id. With a host in contact it rides; with none it sets out.
fn hatch(fauna: &mut Fauna, world: &World, flora: &mut Flora) -> u64 {
    fauna.tick = START;
    let organic = fauna.config().founder(LJ).core.body_min * (1.0 + SPARE);
    let mut d = Dormancy { threshold: 1, viable_until_tick: START + 1_000_000, heard: [(0, 0); crate::predation::FOOTFALL_SLOTS], serial: 1 };
    d.hear(1_000, START - 1);
    fauna.clutches.push(Clutch {
        site: EGG,
        count: 1,
        organic,
        mineral: organic * 0.125,
        energy: organic * 4.0,
        laid_tick: START - 1,
        lineage: LJ,
        dormancy: Some(d),
        wet_ticks: 0,
        dry_ticks: 0,
        face: None,
        temperament: None,
    });
    let young = fauna.lane(|cx| {
        let mut young = Vec::new();
        births::dormant_eggs(cx, &world.view(), flora, true, &mut young);
        let ids: Vec<u64> = young.iter().map(|a| a.id).collect();
        for a in young {
            cx.insert(a);
        }
        ids
    });
    assert_eq!(young.len(), 1, "the egg hatches at this dusk");
    let teachers = fauna.config().teachers;
    assert!(fauna.set_controller(young[0], crate::controller::heuristic(LJ, teachers)));
    young[0]
}

/// A carcass on the face under `(x_m, z_m)`: `organic` of carrion and its record, as a kill
/// lays them.
fn carcass_at(fauna: &mut Fauna, x_m: f64, z_m: f64, organic: f64) -> Site {
    let site = Site { x: (x_m / VOXEL_M).floor() as u32, y: SURFACE_Y, z: (z_m / VOXEL_M).floor() as u32 };
    // REMAINS: a dead body lying there, as a death leaves it.
    fauna.lay_remains(site, Founder::Blind, organic, 0.0, VOXEL_M).expect("a body is laid");
    site
}

/// REMAINS: the carrion the dead bodies hold.
fn carrion_total(fauna: &Fauna) -> f64 {
    fauna.view().remains.iter().map(|r| r.held.organic).sum()
}

fn eaten(fauna: &Fauna) -> f64 {
    fauna.ledger.eaten_carrion_by_founder[LJ.index()]
}

fn alive(fauna: &Fauna, id: u64) -> bool {
    fauna.view().animal(id).is_some()
}

/// A hostless young on the plain, its quest given up, with (`Some(d)`: a carcass of ample
/// carrion `d` metres ahead along the lane, within the hunt's carcass scan) or without food.
fn free_young(food_m: Option<f64>, threads: usize) -> (World, Flora, Fauna, u64) {
    let world = clock_off(31);
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(config());
    let id = hatch(&mut fauna, &world, &mut flora);
    assert!(fauna.side().hatch_quests.contains_key(&id), "no host in contact: it hatches free and looks for one");
    if let Some(d) = food_m {
        assert!(d <= fauna.config().hunt.carcass_scan_m * fauna.config().hatchling_carcass_range_fraction, "the case's carcass is within the scan");
        let (x, z) = egg_m();
        carcass_at(&mut fauna, x + d, z, 0.5);
    }
    // Its quest: no host anywhere, so it gives up after `parasite_switch_give_up_s`.
    let give_up = cubarium_voxel::ticks_at_least_one(fauna.config().parasite_switch_give_up_s) as u32;
    for _ in 0..give_up + 2 {
        if fauna.hatch_quests().gave_up == 1 {
            break;
        }
        fauna.step_with(&world, &mut flora, threads);
    }
    assert_eq!(fauna.hatch_quests().gave_up, 1, "the quest gave up: it lives free from here");
    assert_eq!(fauna.hatch_seekers(), 0);
    assert!(alive(&fauna, id) && fauna.view().animal(id).unwrap().attached.is_none());
    (world, flora, fauna, id)
}

/// The decision itself, twin against twin: without food the hostless young starves; with a
/// carcass in reach it eats from it and is alive when its twin died, and long after.
#[test]
fn a_hostless_young_lives_on_carrion_in_reach_and_starves_without_it() {
    // Without food: it starves, of its reserve running out (the cause `Starved`), and nothing
    // else took it.
    let (world, mut flora, mut fauna, id) = free_young(None, 1);
    let starved_at = step_until(&mut fauna, &world, &mut flora, MAX_TICKS, |f| !alive(f, id))
        .expect("a hostless young with no food in reach starves");
    eprintln!("the no-food twin starved {starved_at} ticks after its quest");
    assert_eq!(fauna.ledger.departed_founder(LJ, Departure::Starved), 1, "it starved, not another death");
    assert_eq!(eaten(&fauna), 0.0);

    // With a carcass one face ahead: the same young eats from it, and lives through its twin's
    // death to the end of the case.
    let (world, mut flora, mut fauna, id) = free_young(Some(VOXEL_M), 1);
    let carrion0 = carrion_total(&fauna);
    for t in 1..=MAX_TICKS {
        fauna.step_with(&world, &mut flora, 1);
        assert!(alive(&fauna, id), "the young with carrion in reach died at tick {t} (its twin starved at {starved_at})");
    }
    let a = animal(&fauna, id);
    assert!(a.attached.is_none(), "it lived free, never on a host");
    assert!(eaten(&fauna) > 0.0, "it ate carrion");
    // REMAINS: the body rots as it lies, booked apart from what was eaten.
    let lost = carrion0 - carrion_total(&fauna) - fauna.ledger.decomposed_organic_out;
    assert!((lost - eaten(&fauna)).abs() <= 1e-12 * carrion0.max(1.0), "the carcass lost {lost}, its mouth took {}", eaten(&fauna));
    assert!(carrion_total(&fauna) > 0.0, "the carcass outlasted the case: food was never what ran out");
    assert_eq!(fauna.ledger.departed_founder(LJ, Departure::Starved), 0);
    eprintln!("the fed twin ate {:.3e} of carrion over {MAX_TICKS} ticks", eaten(&fauna));
}

/// A young hatched with a host in contact rides it (the host route, unchanged): it is fed by
/// its host's take and takes nothing off the ground, a carcass under its egg included. On the
/// shipped metabolism (unpaced), so its take and its upkeep are the rule's own.
#[test]
fn a_young_hatched_on_a_host_rides_it_and_takes_no_ground_carrion() {
    let world = clock_off(32);
    let mut flora = Flora::new(FloraConfig::default());
    let mut c = config();
    c.founders[LJ.index()] = *FaunaConfig::default().founder(LJ);
    c.founders[LJ.index()].active = crate::Activity::Always;
    let mut fauna = Fauna::new(c);
    let (x, z) = egg_m();
    assert!(fauna.apply(&world, Command::IntroduceFounder { x: 8, z: 6, founder: Founder::Browser, stores: StartingStores::FULL, heading_rad: 0.0 }));
    let host = fauna.animals().last().unwrap().id;
    place(&mut fauna, host, x, z, EAST);
    drive(&mut fauna, host, 0.0, false);
    carcass_at(&mut fauna, x, z, 0.5);
    let id = hatch(&mut fauna, &world, &mut flora);
    assert_eq!(animal(&fauna, id).attached.map(|h| h.host), Some(host), "a host in contact takes the hatchling");
    let a0 = animal(&fauna, id);
    let mass0 = a0.body + a0.reserve;
    for _ in 0..600 {
        fauna.step_with(&world, &mut flora, 1);
        assert_eq!(animal(&fauna, id).attached.map(|h| h.host), Some(host), "it rides on");
    }
    assert_eq!(eaten(&fauna), 0.0, "a rider takes nothing off the ground");
    assert!(fauna.ledger.parasite_taken_organic > 0.0, "its host fed it");
    let a1 = animal(&fauna, id);
    assert!(a1.body + a1.reserve > mass0, "its stores grew on its host's take");
}

/// The compute pool with workers, for the thread cases.
fn pool_of_eight() {
    bevy_tasks::ComputeTaskPool::get_or_init(|| bevy_tasks::TaskPoolBuilder::new().num_threads(8).build());
    assert!(crate::par::pool_threads() >= 2, "the compute pool has workers");
}

/// The free young's life by its carcass is the same at 1, 2 and 8 threads, saved byte for byte.
#[test]
fn a_free_young_at_its_carcass_is_the_same_at_one_two_and_eight_threads() {
    pool_of_eight();
    let mut runs: Vec<(World, Flora, Fauna, u64)> = [1usize, 2, 8].into_iter().map(|n| free_young(Some(VOXEL_M), n)).collect();
    for t in 1..=3_000u32 {
        for (k, n) in [1usize, 2, 8].into_iter().enumerate() {
            let (world, flora, fauna, _) = &mut runs[k];
            fauna.step_with(world, flora, n);
        }
        if t % 100 == 0 {
            let one = runs[0].2.save();
            let plants = cubarium_voxel_flora::snapshot::encode(&runs[0].1);
            for k in 1..3 {
                assert!(runs[k].2.save() == one, "the animals differ at tick {t} ({} threads against 1)", [1, 2, 8][k]);
                assert!(cubarium_voxel_flora::snapshot::encode(&runs[k].1) == plants, "the plants differ at tick {t}");
            }
        }
    }
    let (_, _, fauna, id) = &runs[0];
    assert!(alive(fauna, *id) && eaten(fauna) > 0.0, "the case ran through a meal");
}

/// A save taken while the free young eats loads and steps as the world never saved (the young
/// it holds, its hunt memory and its heuristic's included).
#[test]
fn a_save_taken_mid_meal_loads_and_steps_as_the_world_never_saved() {
    let (world, mut flora, mut fauna, id) = free_young(Some(VOXEL_M), 1);
    step_until(&mut fauna, &world, &mut flora, MAX_TICKS, |f| eaten(f) > 0.0).expect("it reaches the carcass");
    for _ in 0..20 {
        fauna.step_with(&world, &mut flora, 1);
    }
    assert!(alive(&fauna, id) && animal(&fauna, id).attached.is_none());
    let mut loaded = Fauna::load(&fauna.save()).expect("the save loads");
    let mut loaded_flora = cubarium_voxel_flora::snapshot::decode_in_world(&cubarium_voxel_flora::snapshot::encode(&flora), &world).expect("plants load");
    let teachers = loaded.config().teachers;
    assert!(loaded.set_controller(id, crate::controller::heuristic(LJ, teachers)), "the young it held loads");
    for t in 1..=1_000u32 {
        fauna.step_with(&world, &mut flora, 1);
        loaded.step_with(&world, &mut loaded_flora, 1);
        if t % 50 == 0 {
            assert!(loaded.save() == fauna.save(), "the loaded world went its own way by tick {t}");
        }
    }
    assert!(alive(&loaded, id));
}

#[test]
fn growth_extends_the_carcass_scan_and_speeds_the_same_meal() {
    use crate::perception::{self, Want};
    use cubarium_voxel_flora::Taken;
    let world = clock_off(48);
    let mut c = config();
    c.hunt.carcass_scan_m = 4.0;
    c.hatchling_carcass_range_fraction = 0.25;
    c.hatchling_carrion_throughput_fraction = 0.5;
    c.hatchling_ramp_end_fraction = 1.0; // the ramp runs to breeding size (C's shape)
    let meat = crate::Food::Carrion.index();
    let p = &mut c.founders[LJ.index()];
    p.core.body_max = 2.1;
    p.core.birth_cost = 0.3;
    p.core.body_min = 0.125;
    p.core.birth_body = 0.625;
    p.core.reproduction.egg_organic = 0.15;
    p.gut.mass_exponent = 1.0;
    p.gut.digestion_s[meat] = 2.0;
    let mut fauna = Fauna::new(c);
    let (x, z) = egg_m();
    let near = carcass_at(&mut fauna, x + 0.75, z, 1.0);
    let far = carcass_at(&mut fauna, x + 2.0, z, 1.0);
    let id = introduce(&mut fauna, &world, LJ, StartingStores::FULL);
    place(&mut fauna, id, x, z, EAST);
    for (body, sees_far, throughput) in [(0.125, false, 0.5), (0.375, true, 0.75), (0.625, true, 1.0)] {
        {
            let mut a = fauna.body_mut(id);
            a.body = body;
            a.reserve = 0.0;
            a.stomach.pools[meat] = Taken { organic: 0.01, mineral: 0.001, energy: 0.02 };
        }
        fauna.lane(|cx| perception::refresh(cx, 0, &world.view(), None,
            Want { carcasses: true, ..Default::default() }));
        let seen: Vec<_> = fauna.percept(id).unwrap().carcass_ids().filter_map(|c| fauna.view().remains.iter().find(|r| r.id == c).map(|r| r.site)).collect();
        assert!(seen.contains(&near));
        assert_eq!(seen.contains(&far), sees_far);
        fauna.in_stage(|c, b| super::maintenance::digest(c, b, 1));
        let used = 0.01 - animal(&fauna, id).stomach.pools[meat].organic;
        assert!((used - 0.01 * crate::DT * throughput / 2.0).abs() < 1e-12);
    }
}

/// ECO-LJ-GROW: the carcass scan reaches the adult's at the ramp's end
/// (`hatchling_ramp_end_fraction` of `body_max`), not at breeding size: a young at that size
/// sees a carcass at three quarters of the adult scan, which C's ramp to breeding size hides.
#[test]
fn the_carcass_scan_is_the_adults_from_the_ramps_end() {
    use crate::perception::{self, Want};
    let world = clock_off(48);
    let (x, z) = egg_m();
    for (end, sees) in [(0.15, true), (1.0, false)] {
        let mut c = config();
        c.hunt.carcass_scan_m = 4.0;
        c.hatchling_carcass_range_fraction = 0.25;
        c.hatchling_ramp_end_fraction = end;
        let p = &mut c.founders[LJ.index()];
        p.core.body_max = 2.0;
        p.core.birth_cost = 0.3;
        p.core.body_min = 0.125;
        p.core.birth_body = 0.625;
        p.core.reproduction.egg_organic = 0.15;
        let mut fauna = Fauna::new(c);
        let far = carcass_at(&mut fauna, x + 3.0, z, 1.0);
        let id = introduce(&mut fauna, &world, LJ, StartingStores::FULL);
        place(&mut fauna, id, x, z, EAST);
        // At hatch both see a quarter of the scan (1 m); at 0.3 (end 0.15 x 2.0) the scan is the
        // adult's 4 m, where C's ramp gives 0.25 + 0.75 x 0.35 = 0.51 of it (2.05 m).
        for (body, want) in [(0.125, false), (0.3, sees)] {
            fauna.body_mut(id).body = body;
            fauna.lane(|cx| perception::refresh(cx, 0, &world.view(), None,
                Want { carcasses: true, ..Default::default() }));
            let seen = fauna.percept(id).unwrap().carcass_ids()
                .any(|c| fauna.view().remains.iter().any(|r| r.id == c && r.site == far));
            assert_eq!(seen, want, "end {end}, body {body}");
        }
    }
}
