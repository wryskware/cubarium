//! Package D at the tick and water-commit boundaries. Static ticks isolate withdrawals
//! from evaporation and flow, so the cells, atmosphere, and bodies are separate oracles.

use super::{EAST, V, Z, animal, arena, booked, introduce, make_thirsty, pond, volume};
use cubarium_voxel::{Command as Edit, DT, Material};
use cubarium_voxel_colony as colony;
use cubarium_voxel_fauna::{
    Actions, Activity, Animal, Command, Diet, FaunaConfig, Food, Founder, Scripted, StartingStores,
    State, Steer, apply_hit, heuristic, maps::drinking::DrinkRoute,
};
use cubarium_voxel_flora::{Deposit, DepositKind, Site};
use cubarium_voxel_sim::{ScheduleMode, Sim, edit::At};

const GRAZER: Founder = Founder::Browser;
const STRIDER: Founder = Founder::Loftstrider;
const HOUND: Founder = Founder::Chorister;
const BANK: u32 = 9;
const WATER: u32 = BANK + 1;
const NEED: f64 = 0.004;
const SEEK: f64 = 0.25;
const WEAK: f64 = 1.0;
const LETHAL: f64 = 2.0;

fn fixture(hour: f64, configure: impl FnOnce(&mut FaunaConfig)) -> Sim {
    let mut sim = arena(1, hour);
    let mut cfg = sim.fauna().config().clone();
    cfg.wild_thirst.on = true;
    cfg.wild_thirst.stop_days = 0.05;
    cfg.wild_thirst.seek_days = SEEK;
    cfg.wild_thirst.weak_days = WEAK;
    cfg.wild_thirst.lethal_days = LETHAL;
    for f in [GRAZER, STRIDER, HOUND] {
        let p = &mut cfg.founders[f.index()];
        p.water_need_m3_per_day = NEED;
        p.drink_days_per_s = 0.125 / DT;
        p.gut.s0 = 0.0;
        p.core.maintenance_per_s = 0.0;
        p.motor_respiration_per_s = 0.0;
    }
    cfg.founders[HOUND.index()].active = Activity::Always;
    configure(&mut cfg);
    sim.fauna_mut().replace_config(cfg).unwrap();
    sim
}

fn close(actual: f64, expected: f64, what: &str) {
    // Allow rounding from cell-fill conversions and summing the short, tick-sized fluxes.
    assert!((actual - expected).abs() < 1e-12, "{what}: {actual} m³ vs {expected} m³");
}

fn decision_ticks(f: Founder) -> u64 {
    f.manifest().cadence_ticks()
}

#[test]
fn herd_leaves_the_near_bank_with_water_below_the_default_depth() {
    let mut sim = fixture(12.0, |c| {
        // A sip is half the configured minimum volume for this one-cell pond.
        let min_m3 = c.maps.min_drink_depth_m * V * V;
        c.founders[GRAZER.index()].drink_days_per_s = 0.5 * min_m3 / (NEED * DT);
    });
    let minimum = sim.fauna().config().maps.min_drink_depth_m * V * V;
    assert!(minimum > 0.0, "this case requires a positive default drink depth");
    let near = 1.75 * minimum;
    let far = 16;
    let far_start = 0.012;
    pond(&mut sim, WATER, 2, near);
    pond(&mut sim, far, 2, far_start);
    let herd = [(BANK, Z), (WATER, Z - 1), (WATER, Z + 1)].map(|(x, z)| {
        let id = introduce(&mut sim, GRAZER, x, z);
        make_thirsty(&mut sim, id, 0.85);
        id
    });

    let mut shallow = None;
    let mut reached_far = [false; 3];
    for tick in 0..240 {
        let before = herd.map(|id| animal(&sim, id).thirst_m3);
        sim.step();
        let water = volume(&sim, WATER, 2);
        if water < minimum {
            let dry_since = *shallow.get_or_insert(tick);
            for (i, id) in herd.into_iter().enumerate() {
                let a = animal(&sim, id);
                if tick > dry_since + decision_ticks(GRAZER) {
                    assert_ne!(a.drink_goal, Some(DrinkRoute::Drink { cell: [WATER, 2, Z] }),
                        "grazer {id} kept sipping at the shallows past a decision");
                }
                if a.drink_goal == Some(DrinkRoute::Drink { cell: [far, 2, Z] })
                    && a.thirst_m3 < before[i]
                {
                    reached_far[i] = true;
                }
            }
        }
        if reached_far.into_iter().all(|reached| reached) {
            break;
        }
    }
    assert!(shallow.is_some(), "the herd must first drink the near pond below the minimum");
    assert!(reached_far.into_iter().all(|reached| reached), "each grazer must drink at the far pond: {reached_far:?}");
    close(volume(&sim, WATER, 2), 0.75 * minimum, "two half-minimum sips, then stop");
    assert!(volume(&sim, far, 2) < far_start);
}

#[test]
fn a_hit_after_the_live_sip_is_claimed_cancels_the_withdrawal() {
    for (damage, should_drink) in [(0.0, true), (0.1, false), (1.0, false)] {
        let mut sim = fixture(12.0, |_| {});
        let id = introduce(&mut sim, GRAZER, BANK, Z);
        make_thirsty(&mut sim, id, 0.9);
        pond(&mut sim, WATER, 2, 0.01);
        for _ in 0..=decision_ticks(GRAZER) + 1 {
            sim.step();
            if booked(&sim, GRAZER) > 0.0 {
                break;
            }
        }
        assert!(booked(&sim, GRAZER) > 0.0 && animal(&sim, id).drinking, "fixture: a drink in progress");

        let before = (volume(&sim, WATER, 2), sim.world().atmosphere_m3(), booked(&sim, GRAZER));
        sim.with_layers_mut(|world, flora, fauna| {
            // Run the real fauna stage. Land the hit in the gap before the real commit.
            fauna.step_with(world, flora, 1);
            assert!(fauna.has_drink_claims(), "fixture: this tick actually queued a sip");
            if damage > 0.0 {
                apply_hit(fauna, flora, id, damage, HOUND);
            }
            cubarium_voxel_fauna::ecs::commit_wild_drinks(fauna.ecs_mut(), world, &Default::default());
            assert!(!fauna.has_drink_claims());
        });
        assert_eq!(sim.fauna().view().animal(id).is_some(), damage < 1.0);
        let took = booked(&sim, GRAZER) - before.2;
        if should_drink {
            assert!(took > 0.0, "the same claim without a hit must spend real water");
        } else {
            assert_eq!(took, 0.0, "a hit of {damage} must cancel the booked sip");
        }
        close(before.0 - volume(&sim, WATER, 2), took, "live cell withdrawal");
        close(sim.world().atmosphere_m3() - before.1, took, "air credit");
    }
}

#[test]
fn a_newly_seen_predator_stops_the_sip_between_decisions() {
    let mut sim = fixture(12.0, |c| {
        c.perception.remote_hz = 1.0 / DT;
        c.predation.still_threat_near_m = 1.5;
        let grazer = &mut c.founders[GRAZER.index()];
        grazer.hunker.enabled = false;
        grazer.vigilance.mode = cubarium_voxel_fauna::VigilMode::Herd;
        grazer.vigilance.group_min = 1;
        grazer.vigilance.flee_start_m = 1.5;
    });
    let grazer = introduce(&mut sim, GRAZER, BANK, Z);
    make_thirsty(&mut sim, grazer, 0.9);
    pond(&mut sim, WATER, 2, 0.01);
    for _ in 0..=decision_ticks(GRAZER) + 1 {
        sim.step();
        if booked(&sim, GRAZER) > 0.0
            && (animal(&sim, grazer).age_ticks + 1) % decision_ticks(GRAZER) != 0
        {
            break;
        }
    }
    let a = animal(&sim, grazer);
    assert!(matches!(a.drink_goal, Some(DrinkRoute::Drink { .. })));
    assert_ne!((a.age_ticks + 1) % decision_ticks(GRAZER), 0, "fixture: between regular decisions");

    let predator = introduce(&mut sim, HOUND, WATER + 1, Z);
    let before = volume(&sim, WATER, 2);
    let drank = booked(&sim, GRAZER);
    sim.step();

    let p = sim.fauna().percept(grazer).and_then(|p| p.track(predator)).expect("the grazer sees the predator this tick");
    assert_ne!(p.modes & cubarium_voxel_fauna::perception::SIGHT, 0);
    assert_eq!(sim.fauna().steer_of(grazer), Some(Steer::Flee), "a sighting must interrupt the held drink this tick");
    let fled = animal(&sim, grazer);
    assert!(fled.drink_goal.is_none());
    assert!(fled.pose.heading_rad.sin() < a.pose.heading_rad.sin(), "the grazer starts turning away on the sighting tick");
    assert_eq!(booked(&sim, GRAZER), drank);
    assert_eq!(volume(&sim, WATER, 2), before);
}

#[test]
fn a_colonist_gets_its_drink_before_the_grazer_gets_the_last_water() {
    for mode in [ScheduleMode::Static, ScheduleMode::FrozenWater] {
        let mut sim = fixture(12.0, |c| {
            c.maps.min_drink_depth_m = 0.001;
            c.settlement.thirst.on = true;
            c.settlement.thirst.drink_m3_per_day = 0.002;
            c.settlement.thirst.drink_days = 0.1;
            c.settlement.sleep.go_below = 0.0;
        });
        sim.set_mode(mode);
        let grazer = introduce(&mut sim, GRAZER, BANK, Z);
        make_thirsty(&mut sim, grazer, 0.9);
        let person = sim.spawn_colonist(At::Face { x: WATER + 1, y: 1, z: Z }, -EAST).unwrap();
        pond(&mut sim, WATER, 2, 0.01);
        for _ in 0..=decision_ticks(GRAZER) + 1 {
            sim.step();
            if booked(&sim, GRAZER) > 0.0 {
                break;
            }
        }
        assert!(booked(&sim, GRAZER) > 0.0 && animal(&sim, grazer).drinking, "fixture: grazing sip primed");
        let colonist_shortfall = 0.001;
        let last = 0.0002;
        // The person's clock runs once before the commit.
        let accrual = 0.002 * DT / sim.world().config().day.day_s();
        let available = colonist_shortfall + accrual + last;
        let excess = volume(&sim, WATER, 2) - available;
        assert!(excess > 0.0);
        sim.world_mut().apply(Edit::RemoveWater { x: WATER.into(), y: 2, z: Z, volume_m3: excess });
        sim.fauna_mut().body_mut(person).thirst_m3 = colonist_shortfall;
        sim.set_colonist_job(person, colony::Job {
            kind: colony::JobKind::Drink,
            phase: colony::Phase::Travel,
            target: Some(colony::Target::Site([WATER, 2, Z])),
            ..colony::Job::default()
        }).unwrap();

        let before = booked(&sim, GRAZER);
        let air = sim.world().atmosphere_m3();
        sim.step();
        let human = colony::ledger(sim.fauna()).water_drunk_m3;
        let wild = booked(&sim, GRAZER) - before;
        close(human, colonist_shortfall + accrual, "the colonist's full drink");
        close(wild, last, "the grazer gets only the remainder of its 0.0005 m³ request");
        assert_eq!(volume(&sim, WATER, 2), 0.0, "{mode:?}: the contested cell ends empty");
        close(sim.world().atmosphere_m3() - air, available, "both drinks reach the atmosphere once");
    }
}

#[test]
fn a_latched_sleeper_wakes_on_the_tick_after_crossing_weakness() {
    let mut sim = fixture(0.0, |_| {});
    let id = introduce(&mut sim, GRAZER, BANK, Z);
    pond(&mut sim, WATER, 2, 0.01);
    make_thirsty(&mut sim, id, 0.6);
    for _ in 0..=decision_ticks(GRAZER) {
        sim.step();
        assert_eq!(animal(&sim, id).state, State::Asleep);
    }
    assert!(animal(&sim, id).drinking, "fixture: a set thirst latch while sleeping");
    assert_eq!(booked(&sim, GRAZER), 0.0);

    let days_per_tick = DT / sim.world().config().day.day_s();
    make_thirsty(&mut sim, id, WEAK - 0.5 * days_per_tick);
    sim.step();
    assert_eq!(animal(&sim, id).state, State::Asleep, "still below weakness at the wake check");
    sim.step();
    assert_ne!(animal(&sim, id).state, State::Asleep, "weakness wakes before the next controller opportunity");
    for _ in 0..=decision_ticks(GRAZER) {
        if booked(&sim, GRAZER) > 0.0 {
            break;
        }
        sim.step();
    }
    assert!(booked(&sim, GRAZER) > 0.0, "it woke for water");
}

#[test]
fn a_veilhound_keeps_its_chase_then_drinks_when_idle() {
    let mut sim = fixture(12.0, |c| {
        let p = &mut c.founders[HOUND.index()];
        p.intent.subject_lost_s = 0.5;
        let tactics = &mut p.pack.as_mut().unwrap().tactics;
        tactics.commit_value = 0.0;
        tactics.give_up_value = 0.0;
        tactics.give_up_stall_s = 10.0;
    });
    let hound = introduce(&mut sim, HOUND, BANK, Z);
    let prey = introduce(&mut sim, GRAZER, BANK + 8, Z);
    sim.fauna_mut().set_reserve_fraction(hound, 0.45);
    assert!(sim.fauna_mut().set_controller(prey, Box::new(Scripted::new(vec![Actions::REST]))));
    for _ in 0..=2 * decision_ticks(HOUND) {
        sim.step();
        if sim.fauna().hound(hound).is_some_and(|h| h.committed && h.target == Some(prey)) {
            break;
        }
    }
    let committed = |sim: &Sim| sim.fauna().hound(hound).is_some_and(|h| h.committed && h.target == Some(prey));
    assert!(committed(&sim), "fixture: a live committed chase");
    let at = animal(&sim, hound).site;
    // Keep the water beside the chase line so the hound never has to wade to reach it.
    let pool = [at.x + 1, 2, Z - 1];
    close(sim.world_mut().apply(Edit::AddWater {
        x: pool[0].into(), y: pool[1], z: pool[2], volume_m3: 0.006,
    }), 0.006, "chase pool fill");
    make_thirsty(&mut sim, hound, 0.75);
    let route = |sim: &Sim| {
        sim.fauna().drinking_field(HOUND)?.route(animal(sim, hound).site)
    };
    for _ in 0..=decision_ticks(HOUND) + 1 {
        sim.step();
        assert!(committed(&sim), "routine thirst must preserve the live chase");
        assert_ne!(sim.fauna().steer_of(hound), Some(Steer::Drink));
        assert!(route(&sim).is_some(), "fixture: water remains reachable during the chase");
    }
    assert!(animal(&sim, hound).drinking);
    assert_eq!(booked(&sim, HOUND), 0.0);

    let p = animal(&sim, prey).site;
    sim.with_layers_mut(|w, _, fa| assert!(fa.apply(w, Command::Remove { x: p.x.into(), z: p.z })));
    sim.fauna_mut().set_reserve_fraction(hound, 1.0);
    for _ in 0..180 {
        sim.step();
        if booked(&sim, HOUND) > 0.0 {
            break;
        }
    }
    assert!(sim.fauna().hound(hound).is_none_or(|h| h.target.is_none()));
    let a = animal(&sim, hound);
    assert!(booked(&sim, HOUND) > 0.0,
        "the same thirsty hound drinks after its chase: site {:?}, route {:?}, goal {:?}, held {:?}",
        a.site, route(&sim), a.drink_goal, sim.fauna().hound_held(hound));
}

#[test]
fn a_mother_stays_at_the_den_until_thirst_makes_her_weak() {
    let mut sim = fixture(12.0, |c| {
        let pack = c.founders[HOUND.index()].pack.as_mut().unwrap();
        pack.whelp_at_den = true;
        pack.independence_age_s = 120.0;
        pack.pup_travel_age_fraction = 0.5;
    });
    let den = Site { x: BANK, y: 1, z: Z };
    let (mother, pup) = sim.with_layers_mut(|world, _, fauna| {
        let mother = fauna.found_group(world, den, HOUND, StartingStores::FULL, EAST, 1)[0];
        assert!(fauna.set_controller(mother, heuristic(HOUND, fauna.config().teachers)));
        let pup = fauna.whelp(&world.view(), mother, 1).unwrap()[0];
        (mother, pup)
    });
    assert_eq!(animal(&sim, pup).mother, Some(mother));
    assert_eq!(sim.fauna().den_of(mother), Some(den));
    make_thirsty(&mut sim, mother, 0.75);
    pond(&mut sim, WATER + 2, 2, 0.01);
    for _ in 0..=2 * decision_ticks(HOUND) {
        sim.step();
        assert_eq!(animal(&sim, mother).site, den);
        assert_eq!(animal(&sim, mother).drink_goal, None);
    }
    assert!(animal(&sim, mother).drinking);
    assert_eq!(booked(&sim, HOUND), 0.0);
    make_thirsty(&mut sim, mother, WEAK + 0.1);
    for _ in 0..80 {
        sim.step();
        if booked(&sim, HOUND) > 0.0 {
            break;
        }
    }
    assert!(booked(&sim, HOUND) > 0.0, "weakness takes her from a den she still holds");
    assert_ne!(animal(&sim, mother).site, den);
    assert_eq!(animal(&sim, pup).thirst_m3, 0.0);
}

#[test]
fn a_loftstrider_walks_to_a_lower_lake_shelf_and_drinks_with_dry_feet() {
    let mut sim = fixture(12.0, |c| c.founders[STRIDER.index()].wade_height_fraction = 0.0);
    let start = BANK - 3;
    let id = introduce(&mut sim, STRIDER, start, Z);
    make_thirsty(&mut sim, id, 0.8);
    // Cut a shelf one voxel below the rock shore. Its surface is below the feet and
    // therefore below even a browsing mouth with a zero relative floor.
    let mut lake = Vec::new();
    for z in Z - 2..=Z + 2 {
        for x in WATER..=WATER + 3 {
            sim.world_mut().apply(Edit::SetMaterial { x: x.into(), y: 0, z, material: Material::Rock });
            sim.world_mut().apply(Edit::SetMaterial { x: x.into(), y: 1, z, material: Material::Air });
            close(sim.world_mut().apply(Edit::AddWater { x: x.into(), y: 1, z, volume_m3: 0.01 }), 0.01, "shelf fill");
            lake.push((x, z));
        }
    }
    let dry = |sim: &Sim| {
        let site = animal(sim, id).site;
        sim.world().view().water_depth_m(site.x.into(), site.y, site.z) == 0.0
    };
    let stored = sim.world().view().stored_m3();
    for _ in 0..120 {
        sim.step();
        assert!(dry(&sim), "the loftstrider stays on dry standing faces");
        if booked(&sim, STRIDER) > 0.0 {
            break;
        }
    }
    let a = animal(&sim, id);
    assert_eq!(a.site.x, BANK, "the loftstrider walks to the shore");
    let Some(DrinkRoute::Drink { cell: [x, y, z] }) = a.drink_goal else {
        panic!("the loftstrider must reach a drinking face");
    };
    assert!(y == 1 && lake.contains(&(x, z)));
    let drank = booked(&sim, STRIDER);
    assert!(drank > 0.0);
    close(stored - sim.world().view().stored_m3(), drank, "the lower shelf supplies the drink");
}

#[test]
fn stepped_world_closes_the_water_and_body_books_with_feeding_and_a_death() {
    let mut sim = fixture(12.0, |c| {
        let p = &mut c.founders[GRAZER.index()];
        p.diet = Diet::only(Food::Litter);
        p.bite_spill_fraction = 0.0;
        p.gut.bite_per_body_s = 0.1;
        c.wild_thirst.food_water.litter = 3.0;
    });
    let drinkers = [(BANK, Z), (WATER, Z + 1)].map(|(x, z)| introduce(&mut sim, GRAZER, x, z));
    let feeder = introduce(&mut sim, GRAZER, 20, Z);
    let dries = introduce(&mut sim, GRAZER, 24, Z);
    pond(&mut sim, WATER, 2, 0.012);
    let meal = Deposit { kind: DepositKind::Litter, organic: 0.03, mineral: 0.001, energy: 0.3 };
    let food_site = animal(&sim, feeder).site;
    assert!(sim.flora_mut().deposit(food_site, meal));
    assert!(sim.fauna_mut().set_controller(feeder, Box::new(Scripted::new(vec![Actions {
        feed: 1.0, ..Actions::REST
    }]))));

    for id in drinkers {
        make_thirsty(&mut sim, id, 0.85);
    }
    make_thirsty(&mut sim, feeder, 0.15);
    let days_per_tick = DT / sim.world().config().day.day_s();
    make_thirsty(&mut sim, dries, LETHAL - 0.5 * days_per_tick);

    let ids = [drinkers[0], drinkers[1], feeder, dries];
    let initial = ids.map(|id| animal(&sim, id).thirst_m3).into_iter().sum::<f64>();
    let stored = sim.world().view().stored_m3();
    let air = sim.world().atmosphere_m3();
    let p = *sim.fauna().config().founder(GRAZER);
    let daily_need = |a: Animal| NEED * a.body / p.core.body_max;
    // This grazer starts half a tick below lethal. No food, water or upkeep can reach it.
    let died_short = animal(&sim, dries).thirst_m3 + daily_need(animal(&sim, dries)) * days_per_tick;
    let mut accrued = 0.0;
    let mut drank = [false; 2];
    let f = GRAZER.index();

    for tick in 0..=2 * decision_ticks(GRAZER) + 12 {
        let before = drinkers.map(|id| animal(&sim, id).thirst_m3);
        let live_need: f64 = sim.fauna().animals().iter().copied().map(daily_need).sum();
        sim.step();
        accrued += live_need * days_per_tick;
        let books = sim.fauna().view().ledger.thirst;
        assert!(sim.fauna().view().animal(dries).is_none(), "the fixture crosses lethal on tick one");
        assert_eq!(books.deaths[f], 1, "one shortfall left with a desiccated body");

        let live_short: f64 = sim.fauna().animals().iter().map(|a| a.thirst_m3).sum();
        close(initial + accrued - books.food_water_m3[f] - books.drunk_m3[f],
            live_short + died_short, "shortfall balance including death");
        close(stored - sim.world().view().stored_m3(), books.drunk_m3[f], "free water lost");
        close(sim.world().atmosphere_m3() - air, books.drunk_m3[f], "atmosphere gained");
        for (i, id) in drinkers.into_iter().enumerate() {
            drank[i] |= animal(&sim, id).thirst_m3 < before[i];
        }
        if tick > 0 && drank.into_iter().all(|yes| yes) && books.food_water_m3[f] > 0.0 {
            break;
        }
    }
    assert_eq!(drank, [true, true], "both drinkers must draw water");
    let credit = sim.fauna().view().ledger.thirst.food_water_m3[f];
    assert!(credit > 0.0, "the feeder must swallow and book water");
    let flora = sim.flora().view();
    let litter_left = flora.ground.iter().find(|g| g.site == food_site).map_or(0.0, |g| g.litter);
    close(credit, (meal.organic - litter_left) * 3.0 / 1000.0, "water in the swallowed litter");
    assert!(animal(&sim, feeder).thirst_m3 < 0.15 * NEED, "food credit reaches the feeder's body");
}
