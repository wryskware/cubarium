//! THIRST-B (`crate::wild_thirst`): the wild thirst's clock, the water in food, the slowing and
//! the death, the switch, and the colonist left on its own thirst. Expectations from the rule:
//! credit = dry kg swallowed × L per kg / 1000, at most the shortfall; the clock rises at the
//! adult need × body / body_max per world day; days of need = shortfall / that need.

use crate::{Command, Departure, Fauna, FaunaConfig, Food, Founder, StartingStores};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Flora, FloraConfig, Taken};

/// A flat soil plain, one voxel deep, top face at y = 2, the day clock off.
fn plain(width: u32) -> World {
    let mut w = World::empty(VoxelConfig {
        width,
        height: 10,
        depth: 1,
        voxel_m: 1.0,
        seed: 5,
        day: cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() },
        ..VoxelConfig::default()
    });
    for x in 0..width as i64 {
        for y in 1..=2 {
            w.apply(WorldCommand::SetMaterial { x, y, z: 0, material: Material::Soil });
        }
    }
    w
}

/// No upkeep and an empty stomach on arrival; the wild thirst `on`.
fn config(on: bool) -> FaunaConfig {
    let mut c = FaunaConfig::default();
    for p in c.founders.iter_mut() {
        p.gut.s0 = 0.0;
        p.core.maintenance_per_s = 0.0;
    }
    c.wild_thirst.on = on;
    c
}

fn introduce(fauna: &mut Fauna, world: &World, founder: Founder, x: i64) -> u64 {
    assert!(fauna.apply(world, Command::IntroduceFounder { x, z: 0, founder, stores: StartingStores { body: 1.0, reserve: 0.5 }, heading_rad: 0.0 }));
    fauna.animals().last().expect("introduced").id
}

fn animal(fauna: &Fauna, id: u64) -> crate::Animal {
    *fauna.animals().iter().find(|a| a.id == id).expect("it stands")
}

/// `organic` dry kg of `food` swallowed by body `id` (leaf off a cured cell when `cured`).
fn swallow(fauna: &mut Fauna, id: u64, food: Food, organic: f64, cured: bool) {
    let t = Taken { organic, mineral: 0.02 * organic, energy: 2.0 * organic };
    fauna.ledger_mut().introduced_organic_in += t.organic;
    fauna.ledger_mut().introduced_mineral_in += t.mineral;
    fauna.ledger_mut().introduced_energy_in += t.energy;
    fauna.lane(|cx| {
        let i = cx.animals.binary_search_by_key(&id, |a| a.id).expect("a body");
        crate::step::swallow_cured(cx, i, food, t, cured);
    });
}

/// The adult need of `founder`, m³ a world day, and body `id`'s own (× body / body_max).
fn own_need(fauna: &Fauna, id: u64) -> f64 {
    let a = animal(fauna, id);
    let p = fauna.config().founder(a.founder.expect("a lineage"));
    p.water_need_m3_per_day * a.body / p.core.body_max
}

/// **Green against cured, the cap, the books**: the same 0.1 dry kg of leaf credits 0.1 × 2.0 L
/// green and 0.1 × 0.25 L cured off a large shortfall; a shortfall smaller than the water in a
/// meal is filled to 0 and no further; the books hold what was credited, and nothing else.
#[test]
fn leaf_credits_green_and_cured_water_capped_at_the_shortfall() {
    let world = plain(16);
    let mut fauna = Fauna::new(config(true));
    let (g, c, s) = (introduce(&mut fauna, &world, Founder::Browser, 2), introduce(&mut fauna, &world, Founder::Browser, 6), introduce(&mut fauna, &world, Founder::Browser, 10));
    for id in [g, c] {
        fauna.body_mut(id).thirst_m3 = 1.0;
    }
    fauna.body_mut(s).thirst_m3 = 1e-5;
    swallow(&mut fauna, g, Food::Foliage, 0.1, false);
    swallow(&mut fauna, c, Food::Foliage, 0.1, true);
    swallow(&mut fauna, s, Food::Foliage, 0.1, false);
    let (green, cured) = (1.0 - animal(&fauna, g).thirst_m3, 1.0 - animal(&fauna, c).thirst_m3);
    assert!((green - 0.1 * 2.0 / 1000.0).abs() < 1e-15, "green leaf credits 0.2 L: {green}");
    assert!((cured - 0.1 * 0.25 / 1000.0).abs() < 1e-15, "cured leaf credits 0.025 L: {cured}");
    assert_eq!(animal(&fauna, s).thirst_m3, 0.0, "a small shortfall is filled to 0");
    let booked = fauna.view().ledger.thirst.food_water_m3[Founder::Browser.index()];
    assert!((booked - (green + cured + 1e-5)).abs() < 1e-15, "books hold what was credited: {booked}");
    // Every other food class at its own value.
    for (food, l) in [(Food::Fruit, 4.0), (Food::Nectar, 4.0), (Food::Litter, 1.0), (Food::CapTissue, 5.5), (Food::Film, 5.5), (Food::Carrion, 2.33), (Food::Larva, 2.33)] {
        fauna.body_mut(g).thirst_m3 = 1.0;
        swallow(&mut fauna, g, food, 0.1, true);
        let got = 1.0 - animal(&fauna, g).thirst_m3;
        assert!((got - 0.1 * l / 1000.0).abs() < 1e-15, "{food:?}: {got} (cured changes only leaf)");
    }
    // A watered body takes nothing, and books nothing.
    fauna.body_mut(g).thirst_m3 = 0.0;
    let before = fauna.view().ledger.thirst;
    swallow(&mut fauna, g, Food::Foliage, 0.1, false);
    assert_eq!(animal(&fauna, g).thirst_m3, 0.0);
    assert_eq!(fauna.view().ledger.thirst, before);
}

/// **A carried load credits nothing until it is swallowed**: a skewgaze (given a need for the
/// case) taking a rimling into its bill for its nest is no less thirsty; eating one credits it.
#[test]
fn a_bill_load_credits_nothing_and_eating_it_does() {
    let world = plain(16);
    let mut flora = Flora::new(FloraConfig::default());
    let mut cfg = config(true);
    cfg.founders[Founder::Skewgaze.index()].water_need_m3_per_day = 1e-5;
    let mut fauna = Fauna::new(cfg);
    let bird = introduce(&mut fauna, &world, Founder::Skewgaze, 4);
    fauna.body_mut(bird).thirst_m3 = 1.0;
    let parcel = crate::pods::Parcel { organic: 1e-4, mineral: 0.0, energy: 0.0, dose: 0.0 };
    let view = world.view();
    fauna.lane(|cx| {
        let i = cx.animals.binary_search_by_key(&bird, |a| a.id).expect("a body");
        crate::skewgaze::deliver_catch(cx, &view, &mut flora, i, parcel, true);
    });
    assert!(animal(&fauna, bird).nesting.bill.is_some(), "fixture: it carries the load");
    assert_eq!(animal(&fauna, bird).thirst_m3, 1.0, "carried, not swallowed: no water");
    fauna.lane(|cx| {
        let i = cx.animals.binary_search_by_key(&bird, |a| a.id).expect("a body");
        crate::skewgaze::deliver_catch(cx, &view, &mut flora, i, parcel, true);
    });
    let got = 1.0 - animal(&fauna, bird).thirst_m3;
    assert!((got - 1e-4 * 2.33 / 1000.0).abs() < 1e-15, "with its bill full it eats the next: prey water, {got}");
}

/// **The clock** rises at the body's own need (adult need × body / body_max) over the world's
/// day, on a drinker only, and only with the switch on; the latch sets at `seek_days` and clears
/// at `stop_days`.
#[test]
fn the_clock_rises_at_the_need_on_drinkers_only() {
    let world = plain(16);
    let day_s = crate::thirst::day_s(&world.view());
    let mut fauna = Fauna::new(config(true));
    let (grazer, porter) = (introduce(&mut fauna, &world, Founder::Browser, 2), introduce(&mut fauna, &world, Founder::Seedporter, 8));
    let cfg = fauna.config().clone();
    let need = own_need(&fauna, grazer);
    assert!(need > 0.0 && fauna.config().founder(Founder::Seedporter).water_need_m3_per_day == 0.0, "fixture: one drinker, one not");
    let n = 1000;
    let mut a = animal(&fauna, grazer);
    let mut half = a;
    half.body = 0.5 * a.body;
    let mut p = animal(&fauna, porter);
    for _ in 0..n {
        crate::thirst::tick(&cfg, day_s, &mut a);
        crate::thirst::tick(&cfg, day_s, &mut half);
        crate::thirst::tick(&cfg, day_s, &mut p);
    }
    let want = need / day_s * crate::DT * f64::from(n);
    assert!((a.thirst_m3 - want).abs() <= 1e-12 * want, "{} vs {want}", a.thirst_m3);
    assert!((half.thirst_m3 - 0.5 * want).abs() <= 1e-12 * want, "half the body, half the rate: {}", half.thirst_m3);
    assert_eq!(p.thirst_m3, 0.0, "a lineage with no need has no clock");
    // Off: nothing rises.
    let mut off = cfg.clone();
    off.wild_thirst.on = false;
    let mut b = animal(&fauna, grazer);
    for _ in 0..n {
        crate::thirst::tick(&off, day_s, &mut b);
    }
    assert_eq!(b.thirst_m3, 0.0);
    // The latch: on at seek_days, held until stop_days.
    let k = cfg.wild_thirst;
    let full = need; // the adult body's own need, a.body unchanged
    let mut c = animal(&fauna, grazer);
    c.thirst_m3 = (k.seek_days - 0.01) * full;
    crate::thirst::tick(&cfg, day_s, &mut c);
    assert!(!c.drinking, "not yet at seek_days");
    c.thirst_m3 = k.seek_days * full;
    crate::thirst::tick(&cfg, day_s, &mut c);
    assert!(c.drinking, "set at seek_days");
    c.thirst_m3 = 0.5 * (k.seek_days + k.stop_days) * full;
    crate::thirst::tick(&cfg, day_s, &mut c);
    assert!(c.drinking, "held between the thresholds");
    let mut fauna2 = Fauna::new(cfg.clone());
    let id = introduce(&mut fauna2, &world, Founder::Browser, 2);
    fauna2.body_mut(id).thirst_m3 = 0.5 * (k.seek_days + k.stop_days) * full;
    fauna2.body_mut(id).drinking = true;
    swallow(&mut fauna2, id, Food::Foliage, 1.0, false);
    assert!(!animal(&fauna2, id).drinking, "a meal that fills it clears the latch");
}

/// **Slowing and death at the thresholds**: full speed to `weak_days`, linear to `1 − weak_slow`
/// at `lethal_days`; lethal at `lethal_days` and not before. Through `crate::thirst`'s dispatch.
#[test]
fn slowing_and_death_follow_the_thresholds() {
    let world = plain(16);
    let mut fauna = Fauna::new(config(true));
    let id = introduce(&mut fauna, &world, Founder::Browser, 2);
    let cfg = fauna.config().clone();
    let k = cfg.wild_thirst;
    assert_eq!((k.weak_days, k.lethal_days, k.weak_slow), (1.0, 2.5, 0.5), "fixture: the brief's thresholds");
    let need = own_need(&fauna, id);
    let at = |days: f64| {
        let mut a = animal(&fauna, id);
        a.thirst_m3 = days * need;
        (crate::thirst::speed_factor(&cfg, &a), crate::thirst::lethal(&cfg, &a))
    };
    assert_eq!(at(0.99), (1.0, false));
    let (mid, dead) = at(1.75);
    assert!((mid - 0.75).abs() < 1e-9 && !dead, "halfway: 3/4 speed, {mid}");
    assert!(!at(2.499).1);
    let (end, dead) = at(2.5 + 1e-9);
    assert!((end - 0.5).abs() < 1e-6 && dead, "at the lethal point: half speed, dead");
}

/// **A death of thirst in the step**: a grazer at the lethal point departs `Desiccation`, booked
/// in the thirst's books, and leaves an ordinary carcass; one also below `body_min` starves.
#[test]
fn a_grazer_dies_of_thirst_and_starvation_comes_first() {
    let world = plain(16);
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(config(true));
    let (dry, starved) = (introduce(&mut fauna, &world, Founder::Browser, 2), introduce(&mut fauna, &world, Founder::Browser, 10));
    let lethal = fauna.config().wild_thirst.lethal_days;
    for id in [dry, starved] {
        let n = own_need(&fauna, id);
        fauna.body_mut(id).thirst_m3 = lethal * n * 1.001;
    }
    let min = fauna.config().founder(Founder::Browser).core.body_min;
    fauna.body_mut(starved).body = 0.5 * min;
    fauna.step(&world, &mut flora);
    let l = fauna.view().ledger;
    assert_eq!(l.departed_founder(Founder::Browser, Departure::Desiccation), 1);
    assert_eq!(l.departed_founder(Founder::Browser, Departure::Starved), 1);
    assert_eq!(l.thirst.deaths[Founder::Browser.index()], 1, "the starved one is not a thirst death");
    assert!(fauna.animals().iter().all(|a| a.id != dry && a.id != starved));
    assert!(fauna.view().remains.iter().any(|r| r.lineage == Some(Founder::Browser)), "a carcass where it fell");
}

/// **Off, nothing changes**: with the switch off a grazer's clock stays 0 over steps, a meal
/// credits nothing, a saved shortfall neither slows nor kills it, and the books stay empty.
#[test]
fn with_the_switch_off_nothing_changes() {
    let world = plain(16);
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(config(false));
    let id = introduce(&mut fauna, &world, Founder::Browser, 2);
    for _ in 0..50 {
        fauna.step(&world, &mut flora);
    }
    assert_eq!(animal(&fauna, id).thirst_m3, 0.0);
    fauna.body_mut(id).thirst_m3 = 1.0;
    swallow(&mut fauna, id, Food::Foliage, 0.1, false);
    let a = animal(&fauna, id);
    assert_eq!(a.thirst_m3, 1.0, "no credit");
    assert_eq!(crate::thirst::speed_factor(fauna.config(), &a), 1.0);
    assert!(!crate::thirst::lethal(fauna.config(), &a));
    fauna.step(&world, &mut flora);
    assert!(fauna.animals().iter().any(|a| a.id == id), "it lives");
    assert_eq!(fauna.view().ledger.thirst, crate::wild_thirst::ThirstBooks::default());
}

/// **The colonist keeps its own thirst**: with the wild thirst on and its thresholds moved, a
/// colonist's clock rises at `settlement.thirst.drink_m3_per_day`, food credits it nothing, and
/// its slowing and death read `settlement.thirst` as before.
#[test]
fn a_colonist_keeps_its_own_thirst() {
    let world = plain(16);
    let day_s = crate::thirst::day_s(&world.view());
    let mut cfg = config(true);
    cfg.wild_thirst.lethal_days = 0.01;
    cfg.wild_thirst.weak_days = 0.0;
    cfg.founders[Founder::Colonist.index()].water_need_m3_per_day = 1.0;
    let mut fauna = Fauna::new(cfg);
    let id = introduce(&mut fauna, &world, Founder::Colonist, 2);
    let cfg = fauna.config().clone();
    let t = cfg.settlement.thirst;
    let mut a = animal(&fauna, id);
    for _ in 0..100 {
        crate::thirst::tick(&cfg, day_s, &mut a);
    }
    let want = t.drink_m3_per_day / day_s * crate::DT * 100.0;
    assert!((a.thirst_m3 - want).abs() <= 1e-12 * want, "{} vs {want}", a.thirst_m3);
    assert!(!a.drinking, "the wild latch is not the colonist's");
    let days = 0.5 * (t.weak_days + t.lethal_days);
    a.thirst_m3 = days * t.drink_m3_per_day;
    assert_eq!(crate::thirst::speed_factor(&cfg, &a), t.speed_factor(days));
    assert!(!crate::thirst::lethal(&cfg, &a));
    a.thirst_m3 = t.lethal_days * t.drink_m3_per_day;
    assert!(crate::thirst::lethal(&cfg, &a));
    fauna.body_mut(id).thirst_m3 = 1e-3;
    swallow(&mut fauna, id, Food::Fruit, 0.1, false);
    assert_eq!(animal(&fauna, id).thirst_m3, 1e-3, "a colonist's food credits no water");
    assert_eq!(fauna.view().ledger.thirst, crate::wild_thirst::ThirstBooks::default());
}

/// **The need follows the metabolic clock** as upkeep does, and not the day's length.
#[test]
fn the_need_follows_the_metabolic_clock() {
    use cubarium_voxel::weather::EcologyClocks;
    let d = EcologyClocks::DEFAULT;
    let base = crate::wild_thirst::need_derived(Founder::Browser, d);
    assert_eq!(base, 0.0017);
    let fast = crate::wild_thirst::need_derived(Founder::Browser, EcologyClocks { k_metab_over_day: 2.0 * d.k_metab_over_day, ..d });
    assert!((fast - 2.0 * base).abs() < 1e-15);
    let long = crate::wild_thirst::need_derived(Founder::Browser, EcologyClocks { day_s: 2.0 * d.day_s, ..d });
    assert_eq!(long, base);
    assert_eq!(FaunaConfig::default().founder(Founder::Loftstrider).water_need_m3_per_day, 0.0076);
    assert_eq!(FaunaConfig::default().founder(Founder::Chorister).water_need_m3_per_day, 0.0019);
    for f in Founder::ALL {
        if !matches!(f, Founder::Browser | Founder::Loftstrider | Founder::Chorister) {
            assert_eq!(FaunaConfig::default().founder(f).water_need_m3_per_day, 0.0, "{f:?}");
        }
    }
    assert!(FaunaConfig::default().wild_thirst.on, "animals go to drink by default");
}

#[test]
fn milk_and_den_food_cover_the_dependent_young() {
    let w = plain(16);
    let mut cfg = config(true);
    // Nursing is configurable and off for loftstriders in the code defaults.
    cfg.founders[Founder::Loftstrider.index()].nursing = cfg.founder(Founder::Seedporter).nursing;
    assert!(cfg.founder(Founder::Loftstrider).nursing.on());
    for f in [Founder::Loftstrider, Founder::Chorister] {
        let mut fauna = Fauna::new(cfg.clone());
        let id = introduce(&mut fauna, &w, f, 2);
        let mut young = animal(&fauna, id);
        young.mother = Some(42);
        young.age_ticks = 0;
        crate::wild_thirst::tick(&cfg, 720.0, &mut young);
        assert_eq!(young.thirst_m3, 0.0);
        let phys = cfg.founder(f);
        let walks_at = phys.pack.map_or(phys.nursing.weaning_age_s, |pk| pk.independence_age_s * pk.pup_travel_age_fraction);
        young.age_ticks = (walks_at / cubarium_voxel::DT).ceil() as u64;
        crate::wild_thirst::tick(&cfg, 720.0, &mut young);
        assert!(young.thirst_m3 > 0.0);
    }
}

#[test]
fn old_saved_off_switch_moves_and_a_new_explicit_off_is_kept() {
    let base = config(true);
    let mut old = base.clone();
    old.wild_thirst.on = false;
    let reg = crate::registry();
    let (loaded, moved) = cubarium_voxel::savedoc::take_new_defaults(old.clone(), &base, reg).unwrap();
    assert!(loaded.wild_thirst.on && moved.iter().any(|m| m.path == "fauna.wild_thirst.on"));
    let explicit = cubarium_voxel::savedoc::explicit_retired(&old, &base, reg);
    let (loaded, _) = cubarium_voxel::savedoc::take_snapshot_defaults(old, &base, reg, &explicit).unwrap();
    assert!(!loaded.wild_thirst.on);
}

#[test]
fn a_saved_or_departed_claimant_cannot_spend_a_sip() {
    use crate::maps::drinking::DrinkRoute;
    let mut w = plain(16);
    let mut fauna = Fauna::new(config(true));
    let id = introduce(&mut fauna, &w, Founder::Browser, 4);
    let a = animal(&fauna, id);
    let cell = [a.site.x, a.site.y + 1, a.site.z];
    let volume = 0.01;
    w.apply(WorldCommand::AddWater { x: i64::from(cell[0]), y: cell[1], z: cell[2], volume_m3: volume });
    {
        let mut a = fauna.body_mut(id);
        a.thirst_m3 = 0.001;
        a.drinking = true;
        a.drink_goal = Some(DrinkRoute::Drink { cell });
    }
    let claim = crate::wild_thirst::sip(fauna.config(), &animal(&fauna, id)).unwrap();
    fauna.core_mut().drink_claims.push(claim);
    let loaded = Fauna::load(&fauna.save()).unwrap();
    assert!(animal(&loaded, id).drinking);
    assert!(animal(&loaded, id).drink_goal.is_none() && !loaded.has_drink_claims());

    // A nonlethal hit can land after the claim but before the water commit.
    let mut flora = Flora::new(FloraConfig::default());
    crate::apply_hit(&mut fauna, &mut flora, id, 0.1, Founder::Chorister);
    assert!(animal(&fauna, id).drink_goal.is_none());
    crate::ecs::commit_wild_drinks(fauna.ecs_mut(), &mut w, &Default::default());
    assert_eq!(fauna.view().ledger.thirst.drunk_m3[Founder::Browser.index()], 0.0);

    fauna.core_mut().drink_claims.push(claim);
    assert!(fauna.apply(&w, Command::Remove { x: i64::from(cell[0]), z: cell[2] }));
    crate::ecs::commit_wild_drinks(fauna.ecs_mut(), &mut w, &Default::default());
    assert!(!fauna.has_drink_claims());
    assert_eq!(w.view().free_at(i64::from(cell[0]), cell[1], cell[2]), volume);
    assert_eq!(fauna.view().ledger.thirst.drunk_m3[Founder::Browser.index()], 0.0);
}

/// **Cured leaf eaten books swallowed dry kg with wild thirst on or off**: a cured turf bite
/// books the post-spill dry kg swallowed in `cured_leaf_eaten_by_founder` even in a thirst-off
/// control run, while green leaf and non-leaf foods leave it at 0.
#[test]
fn cured_leaf_eaten_books_swallowed_straw_with_thirst_on_or_off() {
    use cubarium_voxel_flora::{Command as FloraCommand, Site, Species, SpeciesConfig};
    for on in [false, true] {
        let mut world = plain(16);
        let mut fcfg = FloraConfig { groundcover_field: true, groundcover_founder_cover: 0.5, plant_slices: 1, step_every: 1, ..FloraConfig::default() };
        let turf = &mut fcfg.springturf;
        turf.wood_max = 1.0;
        turf.profile = SpeciesConfig::one_stage(vec![SpeciesConfig::mat_layer([0.0, 1.0], 1.0, 1.0, 0.5)]);
        turf.crown_height_m = [0.25; 2];
        turf.crown_radius_m = [0.5; 2];
        turf.graze_refuge = 0.0;
        turf.cure_after_s = crate::DT;
        turf.cure_water = 0.65;
        turf.cure_resume_water = 0.75;
        turf.cure_shed = 0.0;
        let mut flora = Flora::new(fcfg);
        assert!(flora.apply(&mut world, FloraCommand::SeedOnFace { site: Site { x: 4, y: 2, z: 0 }, species: Species::Springturf, wood: 1.0 }));
        flora.step(&mut world);
        assert!(flora.view().field.cell_at(Site { x: 4, y: 2, z: 0 }).unwrap().stock(Species::Springturf).unwrap().cured);

        let mut cfg = config(on);
        let phys = &mut cfg.founders[Founder::Browser.index()];
        phys.bite_spill_fraction = 0.25;
        phys.gut.stomach_k = 0.002;
        phys.gut.bite_per_body_s = 1.0;
        let mut fauna = Fauna::new(cfg);
        let id = introduce(&mut fauna, &world, Founder::Browser, 4);
        assert!(fauna.set_controller(id, Box::new(crate::Scripted::new(vec![crate::Actions { feed: 1.0, ..crate::Actions::REST }]))));
        let f = Founder::Browser.index();
        for _ in 0..=Founder::Browser.manifest().cadence_ticks() {
            fauna.step_with(&world, &mut flora, 1);
            if fauna.view().ledger.bites_by_founder[f] > 0 {
                break;
            }
        }
        let l = fauna.view().ledger;
        let swallowed_kg = animal(&fauna, id).stomach.pools[Food::Foliage.index()].organic;
        assert!(swallowed_kg > 0.0 && swallowed_kg < l.eaten_by_founder_food[f][Food::Foliage.index()]);
        assert!((l.cured_leaf_eaten_by_founder[f] - swallowed_kg).abs() < 1e-15, "on={on}: {}", l.cured_leaf_eaten_by_founder[f]);
        if !on {
            assert_eq!(l.thirst, crate::wild_thirst::ThirstBooks::default(), "thirst books stay 0 when off");
        }
        // Green foliage and non-leaf foods add nothing to cured_leaf_eaten_by_founder.
        swallow(&mut fauna, id, Food::Foliage, 0.1, false);
        swallow(&mut fauna, id, Food::Fruit, 0.1, true);
        assert!((fauna.view().ledger.cured_leaf_eaten_by_founder[f] - swallowed_kg).abs() < 1e-15);
    }
}
