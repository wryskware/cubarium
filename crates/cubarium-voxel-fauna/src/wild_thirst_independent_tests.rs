use crate::{Actions, Activity, Animal, Command, Departure, Fauna, FaunaConfig, Food, Founder, Scripted, StartingStores};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as WorldConfig, DT, Material, World};
use cubarium_voxel_flora::{Command as FloraCommand, Flora, FloraConfig, Site, Species, SpeciesConfig, Taken};

const GRAZER: Founder = Founder::Browser;
const HOUND: Founder = Founder::Chorister;
const NEED: f64 = 1.0 / 32.0;
const DAYS_PER_TICK: f64 = 1.0 / 256.0;
const DAY_S: f64 = DT / DAYS_PER_TICK;
const HOME: Site = Site { x: 5, y: 2, z: 3 };
const EAST: f64 = std::f64::consts::FRAC_PI_2;

fn plain() -> World {
    let mut world = World::empty(WorldConfig {
        width: 12,
        height: 8,
        depth: 7,
        voxel_m: 1.0,
        seed: 82,
        day: DayClock { mode: DayMode::Off, length_min: DAY_S / 60.0, ..DayClock::default() },
        ..WorldConfig::default()
    });
    for x in 0..12 {
        for z in 0..7 {
            world.apply(WorldCommand::SetMaterial { x, y: HOME.y, z, material: Material::Soil });
        }
    }
    world
}

fn config(founder: Founder, wild_on: bool, need: f64) -> FaunaConfig {
    let mut cfg = crate::rhythm::fixed_config();
    let phys = &mut cfg.founders[founder.index()];
    phys.active = Activity::Always;
    phys.core.maintenance_per_s = 0.0;
    phys.core.lifespan_median_s = 0.0;
    phys.motor_respiration_per_s = 0.0;
    phys.gut.s0 = 0.0;
    phys.water_need_m3_per_day = need;
    cfg.wild_thirst.on = wild_on;
    cfg.wild_thirst.stop_days = DAYS_PER_TICK;
    cfg.wild_thirst.seek_days = 2.0 * DAYS_PER_TICK;
    cfg.wild_thirst.weak_days = 2.0 * DAYS_PER_TICK;
    cfg.wild_thirst.lethal_days = 4.0 * DAYS_PER_TICK;
    cfg.wild_thirst.weak_slow = 0.5;
    cfg
}

fn introduce(fauna: &mut Fauna, world: &World, founder: Founder, action: Actions) -> u64 {
    assert!(fauna.apply(world, Command::IntroduceFounder {
        x: HOME.x.into(), z: HOME.z, founder,
        stores: StartingStores { body: 1.0, reserve: 0.5 }, heading_rad: EAST,
    }));
    let id = fauna.animals().last().unwrap().id;
    assert!(fauna.set_controller(id, Box::new(Scripted::new(vec![action]))));
    id
}

fn animal(fauna: &Fauna, id: u64) -> Animal {
    *fauna.view().animal(id).expect("body still alive")
}

fn near(actual: f64, expected: f64, what: &str) {
    // The comparisons subtract two shortfalls or positions and sum at most a few ticks.
    assert!((actual - expected).abs() <= 1e-12, "{what}: got {actual}, expected {expected}");
}

fn turf(world: &mut World, cured: bool) -> Flora {
    let mut cfg = FloraConfig {
        groundcover_field: true,
        groundcover_founder_cover: 0.5,
        plant_slices: 1,
        step_every: 1,
        ..FloraConfig::default()
    };
    let turf = &mut cfg.springturf;
    turf.wood_max = 1.0;
    turf.profile = SpeciesConfig::one_stage(vec![SpeciesConfig::mat_layer([0.0, 1.0], 1.0, 1.0, 0.5)]);
    turf.crown_height_m = [0.25; 2];
    turf.crown_radius_m = [0.5; 2];
    turf.graze_refuge = 0.0;
    turf.defence_per_bite = 0.0;
    turf.maintenance = 0.0;
    turf.senescence = 0.0;
    turf.assimilation = 0.0;
    turf.propagule_rate = 0.0;
    // One plant update cures the dry patch. The control disables curing and a zero
    // shed fraction gives the grazer the same amount of leaf to choose from.
    turf.cure_after_s = if cured { DT } else { 0.0 };
    turf.cure_water = 0.65;
    turf.cure_resume_water = 0.75;
    turf.cure_shed = 0.0;
    turf.cure_max_s = 0.0;
    let mut flora = Flora::new(cfg);
    for x in HOME.x..=HOME.x + 2 {
        let site = Site { x, ..HOME };
        assert!(flora.apply(world, FloraCommand::SeedOnFace { site, species: Species::Springturf, wood: 1.0 }));
    }
    flora.step(world);
    assert!(flora.view().stands.is_empty(), "the leaf must come from the field");
    for x in HOME.x..=HOME.x + 2 {
        let site = Site { x, ..HOME };
        assert_eq!(flora.view().field.cell_at(site).unwrap().stock(Species::Springturf).unwrap().cured, cured);
    }
    flora
}

#[test]
fn a_field_bite_credits_the_water_in_swallowed_green_or_cured_turf() {
    let mut swallowed = [0.0; 2];
    for (case, (cured, litres_per_kg)) in [(false, 3.0), (true, 0.5)].into_iter().enumerate() {
        let mut world = plain();
        let mut flora = turf(&mut world, cured);
        let mut cfg = config(GRAZER, true, NEED);
        cfg.wild_thirst.lethal_days = 2.0;
        cfg.wild_thirst.food_water.leaf = 3.0;
        cfg.wild_thirst.food_water.cured_leaf = 0.5;
        let phys = &mut cfg.founders[GRAZER.index()];
        phys.diet = crate::Diet::only(Food::Foliage);
        phys.bite_spill_fraction = 0.25;
        phys.gut.stomach_k = 0.001;
        phys.gut.bite_per_body_s = 1.0;
        let mut fauna = Fauna::new(cfg);
        let id = introduce(&mut fauna, &world, GRAZER, Actions { feed: 1.0, ..Actions::REST });
        let initial = 0.008;
        fauna.body_mut(id).thirst_m3 = initial;
        let f = GRAZER.index();
        let mut elapsed = 0;
        for _ in 0..=GRAZER.manifest().cadence_ticks() {
            fauna.step_with(&world, &mut flora, 1);
            elapsed += 1;
            if fauna.view().ledger.bites_by_founder[f] > 0 {
                break;
            }
        }
        let ledger = fauna.view().ledger;
        assert_eq!(ledger.foliage_bites_by_founder_plant[f][Species::Springturf.index()], 1);
        let fed = animal(&fauna, id);
        let dry_kg = fed.stomach.pools[Food::Foliage.index()].organic;
        let removed = ledger.eaten_by_founder_food[f][Food::Foliage.index()];
        assert!(0.0 < dry_kg && dry_kg < removed, "fixture must spill part of the bite");
        near(dry_kg, 0.001 * fed.body, "gut room limits the bite");
        let credit = dry_kg * litres_per_kg / 1000.0;
        near(ledger.thirst.food_water_m3[f], credit, "turf water booked once");
        near(fed.thirst_m3, initial + f64::from(elapsed) * NEED * DAYS_PER_TICK - credit, "turf water reaches the grazer");
        swallowed[case] = dry_kg;
    }
    near(swallowed[0], swallowed[1], "both bites swallow the same dry mass");
}

#[test]
fn regurgitated_food_credits_the_pup_when_it_swallows_its_share() {
    let world = plain();
    let mut cfg = config(HOUND, true, NEED);
    cfg.wild_thirst.food_water.prey = 3.0;
    let pack = cfg.founders[HOUND.index()].pack.as_mut().unwrap();
    pack.pack_size = 1;
    pack.den_radius_m = 2.0;
    pack.provision_rate_per_s = 10.0;
    pack.regurgitate_reserve_fraction = 0.0;
    let mut fauna = Fauna::new(cfg);
    fauna.set_births_enabled(false);
    assert!(fauna.apply(&world, Command::FoundPack {
        den: HOME, founder: HOUND, stores: StartingStores::FULL, heading_rad: EAST,
    }));
    let giver = fauna.animals()[0].id;
    let carrier = crate::test_social::carrier(&fauna).expect("pack has a carrier");
    let pup = fauna.whelp(&world.view(), carrier, 1).expect("carrier can pay for a pup")[0];
    let gut = fauna.config().founder(HOUND).gut;
    let ration = gut.capacity(animal(&fauna, pup).body);
    let meal = Taken { organic: 2.0 * ration, mineral: 0.02 * ration, energy: 2.0 * ration };
    let initial = 0.01;
    for id in [giver, pup] {
        let mut a = fauna.body_mut(id);
        a.site = HOME;
        a.pose.x = f64::from(HOME.x) + 0.5;
        a.pose.z = f64::from(HOME.z) + 0.5;
        a.stomach = crate::Stomach::default();
        a.thirst_m3 = initial;
        a.eating = false;
    }
    fauna.body_mut(giver).stomach.pools[Food::Carrion.index()] = meal;
    let provision = |fauna: &mut Fauna| fauna.lane(|cx| crate::pack::upkeep(cx, &world.view()));
    provision(&mut fauna);
    assert_eq!(animal(&fauna, giver).stomach.organic(), meal.organic);
    assert_eq!(animal(&fauna, giver).thirst_m3, initial);
    assert_eq!(fauna.view().ledger.thirst.food_water_m3[HOUND.index()], 0.0);

    fauna.body_mut(pup).eating = true;
    provision(&mut fauna);
    near(animal(&fauna, pup).stomach.organic(), ration, "the pup gets a stomachful");
    near(animal(&fauna, giver).stomach.organic(), ration, "the giver retains the other half");
    assert_eq!(animal(&fauna, giver).thirst_m3, initial);
    let credit = ration * 3.0 / 1000.0;
    near(animal(&fauna, pup).thirst_m3, initial - credit, "only the pup gets the water");
    near(fauna.view().ledger.thirst.food_water_m3[HOUND.index()], credit, "the transfer books one credit");
}

#[test]
fn a_latched_grazer_keeps_its_shortfall_and_latch_across_a_save() {
    use ciborium::Value;
    use cubarium_voxel::statecodec;

    let world = plain();
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(config(GRAZER, true, NEED));
    let id = introduce(&mut fauna, &world, GRAZER, Actions::REST);
    for _ in 0..2 {
        fauna.step_with(&world, &mut flora, 1);
    }
    assert!(animal(&fauna, id).drinking, "the live grazer crossed the seek threshold");
    // Between stop and seek, the shortfall alone cannot tell the loader the latch's value.
    let shortfall = 1.5 * NEED * DAYS_PER_TICK;
    fauna.body_mut(id).thirst_m3 = shortfall;
    let save = fauna.save();
    let loaded = Fauna::load(&save).expect("fauna save loads");
    assert_eq!(animal(&loaded, id).thirst_m3, shortfall);
    assert!(animal(&loaded, id).drinking);

    // Remove the fields from the named body record, as in a save from before thirst.
    let mut old: Value = statecodec::decode(&save).expect("named save envelope");
    let (_, bodies) = old.as_map_mut().unwrap().iter_mut()
        .find(|(name, _)| name.as_text() == Some("bodies")).expect("saved bodies");
    let body = &mut bodies.as_array_mut().unwrap()[0].as_array_mut().unwrap()[0];
    let fields = body.as_map_mut().expect("named body fields");
    let field_count = fields.len();
    fields.retain(|(name, _)| !matches!(name.as_text(), Some("thirst_m3" | "drinking")));
    assert_eq!(field_count - fields.len(), 2);
    let loaded_old = Fauna::load(&statecodec::encode(&old)).expect("missing thirst fields default");
    assert_eq!(animal(&loaded_old, id).thirst_m3, 0.0);
    assert!(!animal(&loaded_old, id).drinking);
}

#[test]
fn a_switched_off_drinker_walks_and_survives_like_a_body_with_no_clock() {
    let world = plain();
    let walk = Actions { forward: 0.5, ..Actions::REST };
    let mut distances = [0.0; 2];
    for (i, (on, need)) in [(false, NEED), (true, 0.0)].into_iter().enumerate() {
        let mut fauna = Fauna::new(config(GRAZER, on, need));
        let mut flora = Flora::new(FloraConfig::default());
        let id = introduce(&mut fauna, &world, GRAZER, walk);
        fauna.step_with(&world, &mut flora, 1);
        assert_eq!(animal(&fauna, id).thirst_m3, 0.0, "an unwatered tick starts no clock");
        let x = animal(&fauna, id).pose.x;
        fauna.body_mut(id).thirst_m3 = NEED;
        for _ in 0..4 {
            fauna.step_with(&world, &mut flora, 1);
        }
        let survived = animal(&fauna, id);
        assert_eq!(survived.thirst_m3, NEED, "an existing shortfall does not grow");
        assert!(!survived.drinking);
        distances[i] = survived.pose.x - x;
        assert!(distances[i] > 0.0, "the controller really walked");
        let ledger = fauna.view().ledger;
        assert_eq!(ledger.departed_founder(GRAZER, Departure::Desiccation), 0);
        assert_eq!(ledger.thirst, crate::wild_thirst::ThirstBooks::default());
    }
    near(distances[0], distances[1], "saved wild thirst does not slow the walk");
}

#[test]
fn a_colonist_walks_slows_and_dies_the_same_with_the_wild_switch_either_way() {
    let world = plain();
    let colonist = Founder::Colonist;
    // The controller's first sample comes at its cadence. Let it walk at full speed
    // before shortening its stride, with three ticks between weakness and death.
    let first_walk = colonist.manifest().cadence_ticks();
    let mut distances = [[0.0; 3]; 2];
    for (i, on) in [false, true].into_iter().enumerate() {
        // A deliberately different wild rate and lethal point expose a wrong dispatch.
        let mut cfg = config(colonist, on, NEED * 2.0);
        cfg.wild_thirst.stop_days = 0.25 * DAYS_PER_TICK;
        cfg.wild_thirst.seek_days = 0.5 * DAYS_PER_TICK;
        cfg.wild_thirst.weak_days = 0.5 * DAYS_PER_TICK;
        cfg.wild_thirst.lethal_days = DAYS_PER_TICK;
        cfg.settlement.thirst = crate::ThirstKnobs {
            on: true, drink_m3_per_day: NEED, drink_days: DAYS_PER_TICK,
            weak_days: first_walk as f64 * DAYS_PER_TICK,
            lethal_days: (first_walk + 3) as f64 * DAYS_PER_TICK,
            weak_slow: 0.5,
        };
        let mut fauna = Fauna::new(cfg);
        let mut flora = Flora::new(FloraConfig::default());
        let id = introduce(&mut fauna, &world, colonist, Actions { forward: 0.5, ..Actions::REST });
        let mut previous_x = animal(&fauna, id).pose.x;
        for tick in 1..=first_walk + 2 {
            fauna.step_with(&world, &mut flora, 1);
            let a = animal(&fauna, id);
            near(a.thirst_m3, tick as f64 * NEED * DAYS_PER_TICK, "colonist's own clock");
            assert!(!a.drinking, "the wild latch belongs to wild bodies");
            if tick >= first_walk {
                distances[i][(tick - first_walk) as usize] = a.pose.x - previous_x;
            }
            previous_x = a.pose.x;
        }
        let [full, _, weak] = distances[i];
        assert!(full > 0.0, "fixture: the colonist walks after its first controller sample");
        near(weak, full * 5.0 / 6.0, "one tick into the three-tick slowdown interval");
        fauna.step_with(&world, &mut flora, 1);
        let view = fauna.view();
        assert!(view.animal(id).is_none(), "dies on reaching its own lethal point");
        assert_eq!(view.ledger.departed_founder(colonist, Departure::Desiccation), 1);
        assert_eq!(view.ledger.thirst, crate::wild_thirst::ThirstBooks::default());
    }
    for (off, on) in distances[0].into_iter().zip(distances[1]) {
        near(off, on, "walking distance at equal colonist thirst");
    }
}

#[test]
fn a_grazer_in_a_dry_empty_world_crosses_the_lethal_point_once() {
    let world = plain();
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(config(GRAZER, true, NEED));
    let id = introduce(&mut fauna, &world, GRAZER, Actions::REST);
    assert_eq!(animal(&fauna, id).thirst_m3, 0.0);
    assert_eq!(world.pooled_m3(), 0.0);
    for elapsed in 1..4 {
        fauna.step_with(&world, &mut flora, 1);
        let a = animal(&fauna, id);
        near(a.thirst_m3, f64::from(elapsed) * NEED * DAYS_PER_TICK, "clock on an empty stomach");
        assert!(a.reserve > 0.0);
        assert_eq!(fauna.view().ledger.thirst.deaths[GRAZER.index()], 0);
    }
    fauna.step_with(&world, &mut flora, 1);
    let view = fauna.view();
    assert!(view.animal(id).is_none(), "tick four reaches the lethal point");
    assert_eq!(view.ledger.departed_founder(GRAZER, Departure::Starved), 0);
    assert_eq!(view.ledger.departed_founder(GRAZER, Departure::Desiccation), 1);
    assert_eq!(view.ledger.thirst.deaths[GRAZER.index()], 1);
    assert_eq!(view.ledger.thirst.food_water_m3[GRAZER.index()], 0.0);
    assert_eq!(view.remains.len(), 1);
    let carcass = &view.remains[0];
    assert_eq!((carcass.id, carcass.lineage, carcass.cause), (id, Some(GRAZER), Departure::Desiccation));
    assert_eq!(carcass.site, HOME);
    assert!(carcass.held.organic > 0.0, "the body leaves edible matter");
    fauna.step_with(&world, &mut flora, 1);
    assert_eq!(fauna.view().ledger.thirst.deaths[GRAZER.index()], 1, "a further tick cannot book the same death again");
}
