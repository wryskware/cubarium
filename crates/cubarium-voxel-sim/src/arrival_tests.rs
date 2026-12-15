//! Arrival by capacity ([`crate::arrival`]): the readiness arithmetic by hand, the meter, and
//! a founding in each mode.

use cubarium_voxel_fauna::arrival::{ArrivalState, ProductionMeter};
use cubarium_voxel_fauna::{ArrivalMode, Diet, FaunaConfig, Food, Founder};

use crate::arrival::{self, Budget, Production, Readiness};

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * b.abs().max(1.0)
}

fn budget(spend: f64, young: f64, young_cost: f64, carcass: f64) -> Budget {
    Budget { spend, young, young_cost, per_event: 1.0, carcass }
}

/// One food: spend 9 and young 0.9 at yield 0.45 is 22 swallowed a year; a quarter spilt
/// makes 29.33 taken. Ten bodies take 293.3; 20 % of 1,000 kg is 200: not ready. At
/// 1,500 kg, 300 covers it.
#[test]
fn a_plant_eater_is_ready_when_its_share_of_production_covers_its_groups_take() {
    let mut phys = *FaunaConfig::default().founder(Founder::Browser);
    phys.diet = Diet::of(&[Food::Foliage]);
    phys.yield_by_food[Food::Foliage.index()] = 0.45;
    phys.bite_spill_fraction = 0.25;
    let b = budget(9.0, 0.0, 0.9, 1.0);
    let take = 22.0 / 0.75;
    let r = arrival::plant_eater_readiness(&phys, &b, 10.0, 0.2, &[(Food::Foliage, 1_000.0), (Food::Fruit, 5_000.0)]);
    assert!(close(r.supply, 200.0), "fruit it does not eat is not its supply: {r:?}");
    assert!(close(r.need, 10.0 * take), "{r:?}");
    assert!(!r.ready());
    let r = arrival::plant_eater_readiness(&phys, &b, 10.0, 0.2, &[(Food::Foliage, 1_500.0)]);
    assert!(r.ready(), "{r:?}");
}

/// Two foods at yields 0.5 and 0.25, 100 kg a year of each: the group can digest
/// `0.2 × (50 + 25) = 15` kg; at spend 10 one body is ready (10 ≤ 15) and two are not.
#[test]
fn several_foods_are_compared_at_their_production_weighted_yield() {
    let mut phys = *FaunaConfig::default().founder(Founder::Capgnawer);
    phys.diet = Diet::of(&[Food::CapTissue, Food::Litter]);
    phys.yield_by_food[Food::CapTissue.index()] = 0.5;
    phys.yield_by_food[Food::Litter.index()] = 0.25;
    phys.bite_spill_fraction = 0.0;
    let b = budget(10.0, 0.0, 0.0, 1.0);
    let foods = [(Food::CapTissue, 100.0), (Food::Litter, 100.0)];
    let one = arrival::plant_eater_readiness(&phys, &b, 1.0, 0.2, &foods);
    assert!(close(one.supply, 40.0));
    // Mean yield 0.375: the need is 10 / 0.375 = 26.67 kg of food, under 40.
    assert!(close(one.need, 10.0 / 0.375), "{one:?}");
    assert!(one.ready());
    assert!(!arrival::plant_eater_readiness(&phys, &b, 2.0, 0.2, &foods).ready());
}

/// No production at all is never ready, however small the need.
#[test]
fn nothing_produced_is_never_ready() {
    let phys = *FaunaConfig::default().founder(Founder::Browser);
    let b = budget(1e-9, 0.0, 0.0, 1.0);
    let r = arrival::plant_eater_readiness(&phys, &b, 1.0, 0.2, &[(Food::Foliage, 0.0)]);
    assert_eq!(r.supply, 0.0);
    assert!(!r.ready());
    assert!(!Readiness { supply: 0.0, need: 0.0 }.ready());
}

/// The pyramid's hunter case: a herd of 20 making 2 young a year grown to 6 kg yields
/// 240 kg; a quarter of it, 60, carries one hunter needing 60 a year and not two.
#[test]
fn a_hunter_is_ready_when_its_share_of_the_prey_yield_covers_its_group() {
    let mut phys = *FaunaConfig::default().founder(Founder::Chorister);
    phys.yield_by_food[Food::Carrion.index()] = 0.5;
    let hunter = budget(30.0, 0.0, 0.0, 9.0);
    let herd = budget(10.0, 2.0, 0.4, 6.0);
    let one = arrival::hunter_readiness(&phys, &hunter, 1.0, 0.25, &[(20.0, herd)]);
    assert!(close(one.supply, 60.0), "{one:?}");
    assert!(close(one.need, 60.0), "{one:?}");
    assert!(one.ready());
    assert!(!arrival::hunter_readiness(&phys, &hunter, 2.0, 0.25, &[(20.0, herd)]).ready());
    // No prey standing: nothing to take.
    assert!(!arrival::hunter_readiness(&phys, &hunter, 1.0, 0.25, &[(0.0, herd)]).ready());
}

/// The meter turns counters into a yearly rate over its interval: 3 kg of leaf built in a
/// 720 s day is 3 × 28,800 / 720 = 120 kg over an 8-hour year.
#[test]
fn production_is_the_counters_growth_scaled_to_a_year() {
    let mut a = ProductionMeter { at_s: 100.0, nectar: 1.0, ..ProductionMeter::default() };
    a.foliage_built[2] = 5.0;
    let mut b = ProductionMeter { at_s: 820.0, nectar: 1.5, film: 0.0, ..ProductionMeter::default() };
    b.foliage_built[2] = 8.0;
    let p = Production::between(&a, &b, 28_800.0);
    assert!(close(p.foliage[2], 120.0));
    assert!(close(p.nectar, 20.0));
    assert_eq!(p.film, 0.0);
    // An empty interval meters nothing rather than dividing by zero.
    assert_eq!(Production::between(&a, &a, 28_800.0).foliage[2], 0.0);
}

/// A larger group needs more: the group in bodies follows the founding mode. A pack that
/// arrives is its table's `arrival_size` adults (VH-PAIR), not the founding `pack_size`.
#[test]
fn a_group_counts_packs_and_clutches_in_bodies() {
    let mut cfg = FaunaConfig::default();
    cfg.founders[Founder::Chorister.index()].pack.as_mut().expect("a pack table").arrival_size = 3;
    let pack = cfg.founder(Founder::Chorister);
    let size = 3.0;
    let b = budget(1.0, 0.0, 0.0, 1.0);
    assert!(close(arrival::group_bodies(pack, &b, 2), 2.0 * size));
    let eggs = Budget { per_event: 6.0, ..b };
    assert!(close(arrival::group_bodies(cfg.founder(Founder::Lanternjaw), &eggs, 3), 18.0));
    assert!(close(arrival::group_bodies(cfg.founder(Founder::Browser), &b, 5), 5.0));
}

/// By capacity (the default) the founding places no body of a lineage it would have
/// placed and puts each on the pending roster with its group; at founding it places them
/// and opens no roster. The plants are the same in both.
#[test]
fn a_founding_by_capacity_places_no_animal_and_leaves_each_lineage_pending() {
    let mut at = FaunaConfig::default();
    at.founders[Founder::Browser.index()].founding_count = 3;
    at.founders[Founder::Blind.index()].founding_count = 2;
    // The group "0: the count the founding would have placed", by name (ARRIVAL-2 gave
    // both lineages an explicit smallest group).
    at.founders[Founder::Browser.index()].arrival_group = 0;
    at.founders[Founder::Blind.index()].arrival_group = 0;
    at.founding.arrival.mode = ArrivalMode::AtFounding;
    let mut by = at.clone();
    by.founding.arrival.mode = ArrivalMode::ByCapacity;
    let run = |fauna_cfg: FaunaConfig| {
        let mut world = crate::scene::authored(cubarium_voxel::Config { width: 64, height: 24, depth: 6, ..cubarium_voxel::Config::default() });
        let mut flora = cubarium_voxel_flora::Flora::new(Default::default());
        let mut fauna = cubarium_voxel_fauna::Fauna::new(fauna_cfg);
        let seeded = crate::habitat::seed(&mut world, &mut flora, &mut fauna);
        (seeded, fauna)
    };
    let (s_at, f_at) = run(at);
    let (s_by, f_by) = run(by);
    assert!(s_at.founders[Founder::Browser.index()] > 0, "the at-founding control places frondgrazers");
    assert!(!f_at.arrivals().on(), "at founding opens no roster");
    assert_eq!(s_at.pending, [0; Founder::COUNT]);
    assert_eq!(s_by.stands, s_at.stands, "the plants do not depend on the mode");
    for f in [Founder::Browser, Founder::Blind] {
        assert_eq!(s_by.founders[f.index()], 0, "{f:?} placed by capacity at founding");
        assert_eq!(f_by.view().animals.iter().filter(|a| a.founder == Some(f)).count(), 0);
        let r = f_by.arrivals().of(f);
        assert_eq!(r.state, ArrivalState::Pending, "{f:?}");
        assert_eq!(r.group, s_by.wanted[f.index()], "{f:?}: the group is the count the founding would have placed");
        assert_eq!(s_by.pending[f.index()], r.group);
    }
    for f in [Founder::Rimling, Founder::Skewgaze] {
        assert_eq!(f_by.arrivals().of(f).state, ArrivalState::Pending);
        assert!(s_by.pending[f.index()] > 0, "default {f:?} on the roster");
    }
    assert!(s_by.acceptance.accepted, "a pending lineage is not a shortfall: {}", s_by.acceptance.reasons());
    assert!(f_by.arrivals().next_check_s.is_some(), "a check is due");
}

/// A check that finds a plant-eater ready brings its group in, fed, by the founding's own
/// placement (sustain 0: the first ready check). A hunter with no prey standing stays
/// pending, with its supply and need recorded. The check is not due again until the next
/// interval. The plants grow for ten seconds and the check is then made due by hand: the
/// meter reads those seconds' leaf. The frondgrazer's costs are cut a thousandfold so that
/// ten seconds of a young world's leaf carries it whatever the tuned rates are.
#[test]
fn a_ready_lineage_arrives_fed_and_a_hunter_without_prey_stays_pending() {
    let mut cfg = FaunaConfig::default();
    cfg.founders[Founder::Browser.index()].founding_count = 2;
    cfg.founders[Founder::Chorister.index()].founding_count = 1;
    cfg.founding.arrival.sustain_days = 0.0;
    cfg.founding.arrival.plant_take_share = 1.0;
    let grazer = &mut cfg.founders[Founder::Browser.index()];
    grazer.core.maintenance_per_s *= 1e-3;
    grazer.motor_respiration_per_s *= 1e-3;
    grazer.core.reproduction.breeds = false;
    let mut world = crate::scene::authored(cubarium_voxel::Config { width: 64, height: 24, depth: 6, ..cubarium_voxel::Config::default() });
    let mut flora = cubarium_voxel_flora::Flora::new(Default::default());
    let mut fauna = cubarium_voxel_fauna::Fauna::new(cfg);
    crate::habitat::seed(&mut world, &mut flora, &mut fauna);
    assert_eq!(fauna.arrivals().of(Founder::Browser).state, ArrivalState::Pending);
    let mut sim = crate::Sim::ambient(world, flora, fauna, crate::SimConfig::with_threads(1));
    for _ in 0..200 {
        sim.step();
    }
    assert!(sim.fauna().view().animals.iter().all(|a| a.founder != Some(Founder::Browser)), "nothing arrives before a check");
    sim.with_layers_mut(|world, flora, fauna| {
        let now = arrival::now_s(world);
        let day = world.config().ecology_clocks().day_s;
        // Not due before its interval.
        assert!(arrival::check(world, flora, fauna).arrived.is_empty());
        assert_eq!(fauna.arrivals().of(Founder::Browser).checks, 0);
        let built: f64 = flora.view().ledger.foliage_built.iter().sum();
        assert!(built > 0.0, "the plants built leaf: {built}");
        fauna.arrivals_mut().next_check_s = Some(now);
        let out = arrival::check(world, flora, fauna);
        let browser = *fauna.arrivals().of(Founder::Browser);
        assert!(browser.supply_kg_yr > 0.0 && browser.need_kg_yr > 0.0, "{browser:?}");
        assert_eq!(browser.state, ArrivalState::Arrived, "{browser:?}");
        assert_eq!(browser.arrived_s, Some(now));
        let bodies: Vec<_> = fauna.view().animals.iter().filter(|a| a.founder == Some(Founder::Browser)).map(|a| a.id).collect();
        assert_eq!(bodies.len(), browser.group, "the whole group arrives");
        assert!(out.arrived.contains(&(Founder::Browser, bodies.len())), "{:?}", out.arrived);
        for id in &bodies {
            let a = fauna.view().animals.iter().find(|a| a.id == *id).unwrap();
            assert!(a.stomach.organic() > 0.0, "an arriving body is fed");
        }
        let hound = fauna.arrivals().of(Founder::Chorister);
        assert_eq!(hound.state, ArrivalState::Pending, "no prey stood when it was read: {hound:?}");
        assert_eq!(hound.supply_kg_yr, 0.0);
        assert!(hound.need_kg_yr > 0.0);
        assert_eq!(fauna.arrivals().next_check_s, Some(now + day), "the next check is a day on");
    });
    // The arrived bodies step with the rest.
    sim.step();
    assert!(sim.fauna().view().animals.iter().any(|a| a.founder == Some(Founder::Browser)));
}

/// ARRIVAL-2: a hunter's readiness counts only the prey its strike takes
/// (`Hunter::prey_min_body_ratio`, the same test). The Veilhound's shipped 0.05 leaves the
/// bellwing (a ninetieth of its size) out and keeps the frondgrazer, the loftstrider and the
/// seedporter; with no minimum the bellwing is back. The lanternjaw, with no minimum, keeps
/// its bellwings. (VH-PAIR-TAKEABLE: the grown lanternjaw, on the Veilhound's table, is too
/// big for the arriving pair and is not counted; see the next tests.)
#[test]
fn a_hunters_readiness_counts_only_prey_worth_its_while() {
    let cfg = FaunaConfig::default();
    let vh = arrival::prey_of(&cfg, Founder::Chorister);
    assert!(!vh.contains(&Founder::Bellwing), "{vh:?}");
    for q in [Founder::Browser, Founder::Loftstrider, Founder::Seedporter] {
        assert!(vh.contains(&q), "{q:?} in {vh:?}");
    }
    let mut off = cfg.clone();
    off.founders[Founder::Chorister.index()].hunter.as_mut().expect("a hunter").prey_min_body_ratio = 0.0;
    assert!(arrival::prey_of(&off, Founder::Chorister).contains(&Founder::Bellwing));
    assert!(arrival::prey_of(&cfg, Founder::Lanternjaw).contains(&Founder::Bellwing));
}

/// ARRIVAL-2: the movement a body is costed at is its lineage's `arrival_effort`: raising
/// it by 1 adds a year of cruise motor over the awake share (`motor_respiration_per_s ×
/// body_max × daylight × bio_year_s`), and nothing else in the budget moves.
#[test]
fn a_lineages_spend_moves_with_its_own_effort() {
    let cfg = FaunaConfig::default();
    let clocks = cubarium_voxel::Config::default().ecology_clocks();
    let f = Founder::Chorister;
    let mut phys = *cfg.founder(f);
    let a = arrival::budget(f, &phys, &clocks, &cfg.founding.arrival);
    phys.arrival_effort += 1.0;
    let b = arrival::budget(f, &phys, &clocks, &cfg.founding.arrival);
    let motor_year = phys.motor_respiration_per_s * phys.core.body_max * clocks.daylight * clocks.bio_year_s;
    assert!(close(b.spend - a.spend, motor_year), "{} vs {motor_year}", b.spend - a.spend);
    assert_eq!((a.young, a.young_cost, a.carcass), (b.young, b.young_cost, b.carcass));
}

/// **How many arrive** (ARRIVAL-3), by hand: a group of 4 whose need is 2 kg a year (0.5 a
/// unit). Supply 3.3 carries floor(6.6) = 6; supply 2 (just the group) carries 4; supply
/// 121 carries 242, cut to the founding count 24. Fill off: exactly 4 whatever the supply. A
/// ceiling below the group (a roster opened without one) leaves the group. A pack of 1 with
/// a founding count of 1 stays 1. Two clutches carried 1.7 times over are floor(3.4) = 3.
#[test]
fn the_group_that_arrives_is_what_the_supply_carries_between_the_floor_and_the_founding_count() {
    let read = |supply: f64, need: f64| Readiness { supply, need };
    assert_eq!(arrival::arriving_units(read(3.3, 2.0), 4, 24, true), 6);
    assert_eq!(arrival::arriving_units(read(2.0, 2.0), 4, 24, true), 4);
    assert_eq!(arrival::arriving_units(read(121.0, 2.0), 4, 24, true), 24);
    for supply in [2.0, 3.3, 121.0] {
        assert_eq!(arrival::arriving_units(read(supply, 2.0), 4, 24, false), 4, "fill off is the group");
    }
    assert_eq!(arrival::arriving_units(read(121.0, 2.0), 4, 0, true), 4);
    assert_eq!(arrival::arriving_units(read(121.0, 2.0), 4, 2, true), 4);
    assert_eq!(arrival::arriving_units(read(500.0, 2.0), 1, 1, true), 1);
    assert_eq!(arrival::arriving_units(read(1.7 * 10.0, 10.0), 2, 5, true), 3);
    assert_eq!(arrival::arriving_units(read(5.0, 0.0), 4, 24, true), 24, "a need of nothing carries the ceiling");
}

/// **Through a check on a founded world**: the litter-eater (code `Blind`) with a floor of
/// 4 and a founding count of 10 (the small world's land scale is 1), its costs set by hand
/// so its need is `2.5 · G · M · b · Y` a year. A day whose litter carries 1.6 groups of 4
/// brings floor(6.4) = 6 bodies; with `fill` off the same day brings 4; a day carrying
/// 100 groups brings the founding count, 10. The census's count is the bodies placed.
#[test]
fn a_check_brings_in_what_its_supply_carries_and_fill_off_brings_the_floor() {
    use cubarium_voxel_fauna::TICK_HZ;
    const M: f64 = 1e-6;
    let shredder = Founder::Blind;
    let config = |fill: bool| {
        let mut cfg = FaunaConfig::default();
        for f in Founder::ALL {
            cfg.founders[f.index()].founding_count = 0;
        }
        let p = &mut cfg.founders[shredder.index()];
        p.founding_count = 10;
        p.arrival_group = 4;
        p.core.maintenance_per_s = M;
        p.motor_respiration_per_s = 0.0;
        p.sleep_upkeep = 1.0;
        p.core.reproduction.breeds = false;
        p.yield_by_food = [0.0; Food::COUNT];
        p.yield_by_food[Food::Litter.index()] = 0.5;
        p.bite_spill_fraction = 0.2;
        let a = &mut cfg.founding.arrival;
        a.mode = ArrivalMode::ByCapacity;
        a.plant_take_share = 0.2;
        a.sustain_days = 0.0;
        a.check_days = 1.0;
        a.fill = fill;
        cfg
    };
    let run = |fill: bool, groups: f64| -> (usize, usize) {
        let cfg = config(fill);
        let mut world = crate::scene::authored(cubarium_voxel::Config { width: 64, height: 24, depth: 6, ..cubarium_voxel::Config::default() });
        let mut flora = cubarium_voxel_flora::Flora::new(Default::default());
        let mut fauna = cubarium_voxel_fauna::Fauna::new(cfg.clone());
        crate::habitat::seed(&mut world, &mut flora, &mut fauna);
        let r = *fauna.arrivals().of(shredder);
        assert_eq!((r.state, r.group, r.ceiling), (ArrivalState::Pending, 4, 10), "fixture: {r:?}");
        let day = world.config().ecology_clocks().day_s;
        for _ in 0..(day * f64::from(TICK_HZ)).round() as u64 {
            world.advance_tick();
        }
        // The day's litter that carries `groups` groups of 4: share · δ · Y / D = groups · 2.5 · 4 · M · b · Y.
        let b = cfg.founder(shredder).core.body_max;
        let litter = groups * 2.5 * 4.0 * M * b * day / 0.2;
        let now = arrival::now_s(&world);
        let mut m = arrival::meter_now(&flora, now - day);
        m.litter -= litter;
        fauna.arrivals_mut().meter = m;
        let out = arrival::check(&world, &mut flora, &mut fauna);
        let r = *fauna.arrivals().of(shredder);
        assert_eq!(r.state, ArrivalState::Arrived, "{r:?}");
        let bodies = fauna.view().animals.iter().filter(|a| a.founder == Some(shredder)).count();
        assert_eq!(bodies, r.arrived_bodies);
        assert!(out.arrived.contains(&(shredder, bodies)), "{:?}", out.arrived);
        (r.arrived_units, bodies)
    };
    assert_eq!(run(true, 1.6), (6, 6));
    assert_eq!(run(false, 1.6), (4, 4));
    assert_eq!(run(true, 100.0), (10, 10));
}

/// A 64 × 14 × 8 ring at 0.25 m (16 m round), soil rows 1..=3, the day clock off, with a
/// cluster of three bloomcrowns (columns `c`, `c + 2`, `c + 4` on row 4, 1 m end to end) at
/// each of `clusters`, grown until every crown holds nectar.
fn flower_clusters(clusters: &[i64]) -> (cubarium_voxel::World, cubarium_voxel_flora::Flora) {
    use cubarium_voxel::weather::{DayClock, DayMode};
    use cubarium_voxel::{Command as WorldCommand, Material, Topology, World};
    use cubarium_voxel_flora::{Command as FloraCommand, Flora, FloraConfig, Species};
    let mut world = World::empty(cubarium_voxel::Config {
        width: 64,
        height: 14,
        depth: 8,
        voxel_m: 0.25,
        topology: Topology::Ring,
        seed: 11,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..cubarium_voxel::Config::default()
    });
    for z in 0..8 {
        for x in 0..64 {
            for y in 1..=3 {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    let mut fc = FloraConfig::default();
    fc.bloomcrown.nectar_per_s = 1e-3;
    fc.bloomcrown.nectar_cap = 2e-3;
    fc.groundcover_field = false;
    let mut flora = Flora::new(fc);
    let wood = 0.23 * flora.config().species(Species::Bloomcrown).wood_max;
    for &c in clusters {
        for x in [c, c + 2, c + 4] {
            assert!(flora.apply(&world, FloraCommand::Seed { x, z: 4, species: Species::Bloomcrown, wood }), "fixture: a crown at {x}");
        }
    }
    for _ in 0..60 {
        flora.step(&mut world);
    }
    let full = flora.view().stands.iter().filter(|s| s.species == Species::Bloomcrown && s.nectar > 0.0).count();
    assert_eq!(full, 3 * clusters.len(), "fixture: every crown holds nectar");
    (world, flora)
}

/// **BELLWING-LIFE-FIX: the bellwing arrives as pairs for the free flower patches.** A claim of
/// 3 units within 2 m: each cluster of three crowns (1 m long, 3 m from the next) holds exactly
/// one patch, so `n` clusters are `n` free patches. The bellwing alone on the roster (its
/// founding group 9, a ceiling of 100 bodies), checked once with no sustain. By hand: `share` ×
/// `n` pairs, floored, at least one; every pair one female and one male. Four clusters at a
/// half bring 2 pairs, at a whole 4; one cluster at a half still brings a pair. No flowers:
/// nothing arrives and it stays pending, its supply read as 0.
#[test]
fn a_nesting_lineage_arrives_as_pairs_for_the_free_patches_and_not_without_flowers() {
    let bw = Founder::Bellwing;
    let run = |clusters: &[i64], share: f64| -> (ArrivalState, f64, usize, usize) {
        let (world, mut flora) = flower_clusters(clusters);
        let mut cfg = FaunaConfig::default();
        cfg.founding.arrival.mode = ArrivalMode::ByCapacity;
        cfg.founding.arrival.sustain_days = 0.0;
        let t = cfg.founders[bw.index()].nest.as_mut().expect("the bellwing nests");
        t.patch_units = 3.0;
        t.patch_radius_m = 2.0;
        t.arrival_share = share;
        let mut fauna = cubarium_voxel_fauna::Fauna::new(cfg);
        crate::habitat::install_heuristics(&mut fauna);
        let mut groups = [(ArrivalState::Off, 0usize); Founder::COUNT];
        let mut ceilings = [0usize; Founder::COUNT];
        groups[bw.index()] = (ArrivalState::Pending, 9);
        ceilings[bw.index()] = 100;
        arrival::open(&world, &flora, &mut fauna, groups, ceilings);
        fauna.arrivals_mut().next_check_s = Some(arrival::now_s(&world));
        let out = arrival::check(&world, &mut flora, &mut fauna);
        let r = *fauna.arrivals().of(bw);
        let bodies: Vec<_> = fauna.view().animals.iter().filter(|a| a.founder == Some(bw)).copied().collect();
        let females = bodies.iter().filter(|a| cubarium_voxel_fauna::nesting::female(a)).count();
        if !bodies.is_empty() {
            assert!(out.arrived.contains(&(bw, bodies.len())), "every body placed is booked as arrived: {:?}, {} bodies, {r:?}", out.arrived, bodies.len());
        }
        (r.state, r.supply_kg_yr, bodies.len(), females)
    };
    let four = [4, 20, 36, 52];
    let (state, free, n, f) = run(&four, 0.5);
    assert_eq!(free, 4.0, "fixture: four clusters are four free patches");
    assert_eq!((state, n, f), (ArrivalState::Arrived, 4, 2), "half of four patches: two pairs");
    let (_, _, n, f) = run(&four, 1.0);
    assert_eq!((n, f), (8, 4), "all four patches: four pairs");
    let (state, free, n, f) = run(&[20], 0.5);
    assert_eq!(free, 1.0, "fixture: one cluster is one free patch");
    assert_eq!((state, n, f), (ArrivalState::Arrived, 2, 1), "at least one pair");
    let (state, free, n, _) = run(&[], 0.5);
    assert_eq!((state, free, n), (ArrivalState::Pending, 0.0, 0), "no flowers, no patch, no bellwing");
}

/// ARRIVAL-ADULTS: a hunter's prey yield counts **breeding adults** (bodies at their
/// `birth_body`), the `n_adults` of [`crate::pyramid::prey_yield`]; young add nothing. One
/// Veilhound pack pending on an otherwise empty roster; frondgrazers placed by hand: young
/// ones alone (a fifth of `body_max`, under `birth_body`) yield nothing; three grown ones
/// added (at `body_max`) yield `share × 3 × young × carcass` whatever the young number.
#[test]
fn a_hunters_prey_yield_counts_breeding_adults_and_young_add_nothing() {
    use cubarium_voxel_fauna::{Command, StartingStores};
    let mut cfg = FaunaConfig::default();
    for f in Founder::ALL {
        cfg.founders[f.index()].founding_count = 0;
    }
    cfg.founders[Founder::Chorister.index()].founding_count = 1;
    cfg.founding.arrival.mode = ArrivalMode::ByCapacity;
    cfg.founding.arrival.sustain_days = 1000.0;
    cfg.founding.arrival.rearrive = false;
    cfg.founding.reference_land_m2 = 0.0;
    let grazer = Founder::Browser;
    let gp = cfg.founder(grazer);
    let young_fraction = 0.2;
    assert!(young_fraction * gp.core.body_max < gp.core.birth_body, "fixture: the young are under birth_body");
    assert!(arrival::prey_of(&cfg, Founder::Chorister).contains(&grazer), "fixture: the Veilhound hunts frondgrazers");
    let mut world = crate::scene::authored(cubarium_voxel::Config { width: 64, height: 24, depth: 6, ..cubarium_voxel::Config::default() });
    let mut flora = cubarium_voxel_flora::Flora::new(Default::default());
    let mut fauna = cubarium_voxel_fauna::Fauna::new(cfg.clone());
    crate::habitat::seed(&mut world, &mut flora, &mut fauna);
    assert_eq!(fauna.arrivals().of(Founder::Chorister).state, ArrivalState::Pending, "fixture");
    // The tree-guard colony is founded per host and is not on the roster, so the world may
    // hold its body; the fixture needs only that no frondgrazer or Veilhound stands yet.
    assert_eq!(
        fauna.view().animals.iter().filter(|a| a.founder == Some(grazer) || a.founder == Some(Founder::Chorister)).count(),
        0,
        "fixture: no frondgrazer or Veilhound founded"
    );
    let place = |world: &cubarium_voxel::World, fauna: &mut cubarium_voxel_fauna::Fauna, xs: &[i64], body: f64| {
        for &x in xs {
            let stores = StartingStores { body, reserve: 1.0 };
            assert!(fauna.apply(world, Command::IntroduceFounder { x, z: 2, founder: grazer, stores, heading_rad: 0.0 }), "placed at {x}");
        }
    };
    let read = |world: &cubarium_voxel::World, flora: &mut cubarium_voxel_flora::Flora, fauna: &mut cubarium_voxel_fauna::Fauna| {
        fauna.arrivals_mut().next_check_s = Some(arrival::now_s(world));
        arrival::check(world, flora, fauna);
        *fauna.arrivals().of(Founder::Chorister)
    };
    place(&world, &mut fauna, &[4, 8, 12, 16, 20], young_fraction);
    let young_only = read(&world, &mut flora, &mut fauna);
    assert_eq!(young_only.checks, 1);
    assert_eq!(young_only.supply_kg_yr, 0.0, "five young frondgrazers yielded {young_only:?}");
    assert!(young_only.need_kg_yr > 0.0);
    place(&world, &mut fauna, &[28, 36, 44], 1.0);
    assert_eq!(fauna.view().animals.iter().filter(|a| a.founder == Some(grazer)).count(), 8, "fixture: 5 young + 3 grown");
    let with_adults = read(&world, &mut flora, &mut fauna);
    let clocks = world.config().ecology_clocks();
    let b = arrival::budget(grazer, cfg.founder(grazer), &clocks, &cfg.founding.arrival);
    let want = cfg.founding.arrival.hunter_take_share * crate::pyramid::prey_yield(3.0, b.young, b.carcass, 1.0);
    assert!(want > 0.0, "fixture: frondgrazers breed");
    assert!(close(with_adults.supply_kg_yr, want), "{} against 3 adults' {want}", with_adults.supply_kg_yr);
}

/// ARRIVAL-ADULTS point 2, VH-PAIR-TAKEABLE: every lineage a Veilhound's readiness counts is
/// one the ARRIVING GROUP can take grown, and every lineage of its table worth its while that
/// the group cannot take is left out. The strike's window ([`cubarium_voxel_fauna::window_size`]
/// against `prey_max_ratio ×` the window body) is measured for a pack against the summed size
/// of the striker and its participating packmates (`pack::window_body`); the arriving group is
/// `pack.arrival_size` grown hounds (the mated pair), so `arrival_size` grown bodies bound what
/// it counts; a prey's grown body counts at `size(body_max) × adult_size_window_factor`. With
/// the shipped numbers the grown lanternjaw (12 × its size) is on the table and out of the
/// pair's window.
#[test]
fn every_lineage_a_veilhounds_readiness_counts_fits_the_arriving_groups_window() {
    let cfg = FaunaConfig::default();
    let vh = cfg.founder(Founder::Chorister);
    let h = vh.hunter.expect("the Veilhound hunts");
    let group = vh.pack.expect("a pack table").arrival_bodies();
    assert_eq!(group, 2, "fixture: the shipped arriving group is a pair");
    let own = vh.size(vh.core.body_max);
    let window = h.prey_max_ratio * group as f64 * own;
    let grown = |q: Founder| {
        let p = cfg.founder(q);
        p.size(p.core.body_max) * p.adult_size_window_factor.max(1.0)
    };
    let prey = arrival::prey_of(&cfg, Founder::Chorister);
    assert!(!prey.is_empty());
    for &q in &prey {
        assert!(grown(q) <= window, "{q:?} grown {} outside the arriving group's window {window}", grown(q));
    }
    for q in Founder::ALL {
        let p = cfg.founder(q);
        let listed = q != Founder::Chorister && h.prey[q.index()];
        if listed && h.worth_hunting(p.size(p.core.body_max), own) && grown(q) > window {
            assert!(!prey.contains(&q), "{q:?} grown {} is outside the window {window} and still counted", grown(q));
        }
    }
    assert!(h.prey[Founder::Lanternjaw.index()], "fixture: the lanternjaw is on the Veilhound's table");
    assert!(grown(Founder::Lanternjaw) > window, "fixture: a grown lanternjaw is too big for the pair");
    assert!(!prey.contains(&Founder::Lanternjaw), "{prey:?}");
}

/// **VH-PAIR-TAKEABLE, the size test at its edge, by hand.** The Veilhound's adult size set to
/// 0.1 (structure over `mass_scale`), its window ratio 1.5, its table the frondgrazer alone,
/// no minimum. The arriving pair's window is `1.5 × 2 × 0.1 = 0.3`. A frondgrazer grown to
/// `0.3 (1 − 10⁻⁹)` counts, one at `0.3 (1 + 10⁻⁹)` does not; the same prey counts for an
/// arriving group of 4 (window 0.6). A grown body is measured with its lineage's
/// `adult_size_window_factor`: a frondgrazer of 0.0301 at factor 10 (0.301) is out for the
/// pair, one of `0.03 (1 − 10⁻⁹)` is in. A hunter with no pack table strikes alone: the
/// lanternjaw at adult size 0.1 and ratio 1.5 counts a grown body of 0.15 and not one of
/// 0.15 (1 + 10⁻⁹).
#[test]
fn the_arriving_group_counts_a_prey_only_inside_its_grown_window() {
    let vh = Founder::Chorister;
    let grazer = Founder::Browser;
    let mut base = FaunaConfig::default();
    {
        let p = &mut base.founders[vh.index()];
        p.mass_scale = p.core.body_max / 0.1;
        p.catch_bellwings = false;
        let h = p.hunter.as_mut().expect("the Veilhound hunts");
        h.prey = [false; Founder::COUNT];
        h.prey[grazer.index()] = true;
        h.prey_min_body_ratio = 0.0;
        h.prey_max_ratio = 1.5;
        p.pack.as_mut().expect("a pack table").arrival_size = 2;
    }
    let with = |size: f64, factor: f64, group: usize| {
        let mut cfg = base.clone();
        cfg.founders[vh.index()].pack.as_mut().expect("a pack table").arrival_size = group;
        let g = &mut cfg.founders[grazer.index()];
        g.mass_scale = g.core.body_max / size;
        g.adult_size_window_factor = factor;
        arrival::prey_of(&cfg, vh).contains(&grazer)
    };
    let eps = 1e-9;
    assert!(with(0.3 * (1.0 - eps), 1.0, 2), "just inside the pair's window");
    assert!(!with(0.3 * (1.0 + eps), 1.0, 2), "just outside the pair's window");
    assert!(with(0.3 * (1.0 + eps), 1.0, 4), "the same prey counts for a group of 4");
    assert!(!with(0.6 * (1.0 + eps), 1.0, 4), "and not past a group of 4's window");
    assert!(with(0.03 * (1.0 - eps), 10.0, 2), "grown at factor 10: just inside the pair's window");
    assert!(!with(0.0301, 10.0, 2), "grown at factor 10: past the pair's window");

    let lj = Founder::Lanternjaw;
    let mut cfg = FaunaConfig::default();
    {
        let p = &mut cfg.founders[lj.index()];
        assert!(p.pack.is_none(), "fixture: the lanternjaw hunts alone");
        p.mass_scale = p.core.body_max / 0.1;
        p.catch_bellwings = false;
        let h = p.hunter.as_mut().expect("the lanternjaw hunts");
        h.prey = [false; Founder::COUNT];
        h.prey[grazer.index()] = true;
        h.prey_min_body_ratio = 0.0;
        h.prey_max_ratio = 1.5;
    }
    let lone = |size: f64| {
        let mut c = cfg.clone();
        let g = &mut c.founders[grazer.index()];
        g.mass_scale = g.core.body_max / size;
        g.adult_size_window_factor = 1.0;
        arrival::prey_of(&c, lj).contains(&grazer)
    };
    assert!(lone(0.15 * (1.0 - eps)), "a lone hunter's own window");
    assert!(!lone(0.15 * (1.0 + eps)), "past a lone hunter's own window");
}

/// **VH-PAIR-TAKEABLE through the check**: the Veilhound's table the frondgrazer and the
/// lanternjaw at the shipped sizes, no minimum. Three grown frondgrazers and three grown
/// lanternjaws stand. The arriving pair's supply is the frondgrazers' alone
/// (`share × prey_yield(3)`): the grown lanternjaws are past the pair's window. With an
/// arriving group of 4 (window 0.549 against a grown lanternjaw's 0.42) the lanternjaws'
/// yield is added.
#[test]
fn the_pairs_supply_leaves_out_grown_prey_too_big_for_the_pair() {
    use cubarium_voxel_fauna::{Command, StartingStores};
    let vh = Founder::Chorister;
    let (grazer, lj) = (Founder::Browser, Founder::Lanternjaw);
    let supply = |group: usize| {
        let mut cfg = FaunaConfig::default();
        for f in Founder::ALL {
            cfg.founders[f.index()].founding_count = 0;
        }
        cfg.founders[vh.index()].founding_count = 1;
        cfg.founding.arrival.mode = ArrivalMode::ByCapacity;
        cfg.founding.arrival.sustain_days = 1000.0;
        cfg.founding.arrival.rearrive = false;
        cfg.founding.reference_land_m2 = 0.0;
        {
            let p = &mut cfg.founders[vh.index()];
            p.catch_bellwings = false;
            p.pack.as_mut().expect("a pack table").arrival_size = group;
            let h = p.hunter.as_mut().expect("the Veilhound hunts");
            h.prey = [false; Founder::COUNT];
            h.prey[grazer.index()] = true;
            h.prey[lj.index()] = true;
            h.prey_min_body_ratio = 0.0;
        }
        let mut world =
            crate::scene::authored(cubarium_voxel::Config { width: 64, height: 24, depth: 6, ..cubarium_voxel::Config::default() });
        let mut flora = cubarium_voxel_flora::Flora::new(Default::default());
        let mut fauna = cubarium_voxel_fauna::Fauna::new(cfg.clone());
        crate::habitat::seed(&mut world, &mut flora, &mut fauna);
        assert_eq!(fauna.arrivals().of(vh).state, ArrivalState::Pending, "fixture");
        for (founder, xs) in [(grazer, [4i64, 8, 12]), (lj, [40, 44, 48])] {
            for x in xs {
                let stores = StartingStores { body: 1.0, reserve: 1.0 };
                assert!(fauna.apply(&world, Command::IntroduceFounder { x, z: 2, founder, stores, heading_rad: 0.0 }), "placed at {x}");
            }
        }
        let grown = |f: Founder| {
            fauna
                .view()
                .animals
                .iter()
                .filter(|a| a.founder == Some(f) && a.body >= cubarium_voxel_fauna::effective_config(fauna.config(), a).birth_body)
                .count()
        };
        assert_eq!((grown(grazer), grown(lj)), (3, 3), "fixture: three grown of each");
        fauna.arrivals_mut().next_check_s = Some(arrival::now_s(&world));
        arrival::check(&world, &mut flora, &mut fauna);
        let clocks = world.config().ecology_clocks();
        let yield_of = |f: Founder| {
            let b = arrival::budget(f, cfg.founder(f), &clocks, &cfg.founding.arrival);
            cfg.founding.arrival.hunter_take_share * crate::pyramid::prey_yield(3.0, b.young, b.carcass, 1.0)
        };
        (fauna.arrivals().of(vh).supply_kg_yr, yield_of(grazer), yield_of(lj))
    };
    let (pair, g, j) = supply(2);
    assert!(g > 0.0 && j > 0.0, "fixture: both lineages breed ({g}, {j})");
    assert!(close(pair, g), "the pair's supply {pair} against the frondgrazers' {g}");
    let (four, g4, j4) = supply(4);
    assert!(close(four, g4 + j4), "a group of 4's supply {four} against {}", g4 + j4);
}

/// **VH-PAIR** (Wrysk 2026-12-07, "a pair is fine"): with the shipped arrival knobs the
/// Veilhound's group is one group (`arrival_group` 1) of `pack.arrival_size` 2 adults, and
/// readiness tests the pair's need, two bodies' (a quarter of the 8 bodies two packs of 4
/// were). The fixture: the Veilhound alone on the roster (founding count 1, as the 512 preset
/// now says), its table the frondgrazer alone, no young of its own, its costs scaled so that
/// one hound needs 1.4 grown frondgrazers' yield. Two grown frondgrazers (2 against the pair's
/// 2.8) do not carry it; a third does (3 against 2.8; the old 8 bodies would have needed
/// 11.2). The pair that arrives is unrelated, each other's mate at full strength, one
/// founding odour, one den, and it marks its ground. While it lives, no second group arrives
/// however much prey stands, re-arrival on or off.
#[test]
fn the_veilhound_arrives_as_one_mated_pair_when_the_pairs_need_is_covered() {
    use cubarium_voxel_fauna::bonds::BondKind;
    use cubarium_voxel_fauna::{Command, Fauna, StartingStores};
    let vh = Founder::Chorister;
    let grazer = Founder::Browser;
    let mut cfg = FaunaConfig::default();
    for f in Founder::ALL {
        cfg.founders[f.index()].founding_count = 0;
    }
    cfg.founding.arrival.mode = ArrivalMode::ByCapacity;
    cfg.founding.arrival.sustain_days = 0.0;
    cfg.founding.arrival.rearrive = true;
    cfg.founding.reference_land_m2 = 0.0;
    let shipped = *cfg.founder(vh);
    assert_eq!(shipped.arrival_group, 1, "the shipped group is one group");
    assert_eq!(shipped.pack.expect("a pack table").arrival_size, 2, "the shipped arriving group is a pair");
    {
        let p = &mut cfg.founders[vh.index()];
        p.founding_count = 1;
        p.core.reproduction.breeds = false;
        p.catch_bellwings = false;
        let h = p.hunter.as_mut().expect("the Veilhound hunts");
        h.prey = [false; Founder::COUNT];
        h.prey[grazer.index()] = true;
        h.prey_min_body_ratio = 0.0;
    }
    // One grown frondgrazer's yearly yield to the hunter, and one hound's need, by hand.
    let mut world = crate::scene::authored(cubarium_voxel::Config { width: 64, height: 24, depth: 6, ..cubarium_voxel::Config::default() });
    let clocks = world.config().ecology_clocks();
    let share = cfg.founding.arrival.hunter_take_share;
    let gb = arrival::budget(grazer, cfg.founder(grazer), &clocks, &cfg.founding.arrival);
    let y1 = share * crate::pyramid::prey_yield(1.0, gb.young, gb.carcass, 1.0);
    assert!(y1 > 0.0, "fixture: a grown frondgrazer yields");
    let one_hound = |cfg: &FaunaConfig| {
        let p = cfg.founder(vh);
        let b = arrival::budget(vh, p, &clocks, &cfg.founding.arrival);
        assert_eq!(b.young_cost, 0.0, "fixture: no young");
        crate::pyramid::swallowed_need(b.spend, 0.0, p.yield_for(Food::Carrion))
    };
    let s = 1.4 * y1 / one_hound(&cfg);
    cfg.founders[vh.index()].core.maintenance_per_s *= s;
    cfg.founders[vh.index()].motor_respiration_per_s *= s;
    let n1 = one_hound(&cfg);
    assert!(close(n1, 1.4 * y1), "fixture: one hound needs 1.4 frondgrazers: {n1} vs {y1}");

    let mut flora = cubarium_voxel_flora::Flora::new(Default::default());
    let mut fauna = Fauna::new(cfg);
    crate::habitat::seed(&mut world, &mut flora, &mut fauna);
    let r = *fauna.arrivals().of(vh);
    assert_eq!((r.state, r.group, r.ceiling), (ArrivalState::Pending, 1, 1), "{r:?}");
    assert!(close(r.group_bodies, 2.0), "the group is two bodies: {r:?}");
    let hounds = |fauna: &Fauna| -> Vec<u64> { fauna.view().animals.iter().filter(|a| a.founder == Some(vh)).map(|a| a.id).collect() };
    assert!(hounds(&fauna).is_empty(), "fixture: no Veilhound at founding by capacity");
    let place = |world: &cubarium_voxel::World, fauna: &mut Fauna, xs: &[i64]| {
        for &x in xs {
            let c = Command::IntroduceFounder { x, z: 2, founder: grazer, stores: StartingStores::FULL, heading_rad: 0.0 };
            assert!(fauna.apply(world, c), "fixture: a frondgrazer placed at {x}");
        }
    };
    let check = |world: &cubarium_voxel::World, flora: &mut cubarium_voxel_flora::Flora, fauna: &mut Fauna| {
        fauna.arrivals_mut().next_check_s = Some(arrival::now_s(world));
        arrival::check(world, flora, fauna);
        *fauna.arrivals().of(vh)
    };

    place(&world, &mut fauna, &[8, 24]);
    let two = check(&world, &mut flora, &mut fauna);
    assert!(close(two.supply_kg_yr, 2.0 * y1), "two grown frondgrazers: {two:?}");
    assert!(close(two.need_kg_yr, 2.0 * n1), "the need is the pair's: {two:?}");
    assert_eq!((two.state, two.ready_checks), (ArrivalState::Pending, 0), "2 does not carry 2.8: {two:?}");
    assert!(hounds(&fauna).is_empty(), "nothing arrives before the pair's need is covered");

    place(&world, &mut fauna, &[40]);
    let three = check(&world, &mut flora, &mut fauna);
    assert!(three.supply_kg_yr < 8.0 * n1, "fixture: the old 8-body group would not have been carried: {three:?}");
    assert_eq!(three.state, ArrivalState::Arrived, "3 carries 2.8: {three:?}");
    assert_eq!((three.arrived_units, three.arrived_bodies), (1, 2), "{three:?}");
    let pair = hounds(&fauna);
    assert_eq!(pair.len(), 2, "one pair stands: {pair:?}");
    let (a, b) = (pair[0], pair[1]);
    assert_eq!(fauna.relatedness(a, b), Some(0.0), "the pair is unrelated");
    for (me, other) in [(a, b), (b, a)] {
        let bonds = fauna.bonds_of(me);
        assert_eq!(bonds.len(), 1, "{me}: a pair knows only its mate: {bonds:?}");
        assert_eq!((bonds[0].peer, bonds[0].kind), (other, BondKind::Mate), "{me}: {bonds:?}");
        assert!(bonds[0].strength > 0.99, "{me}: a full tie: {bonds:?}");
    }
    let (oa, ob) = (fauna.odour_of(a), fauna.odour_of(b));
    assert!(oa.is_some() && oa == ob, "one shared odour: {oa:?} {ob:?}");
    assert_eq!(oa.and_then(|o| o.key()), Some(cubarium_voxel_fauna::FOUNDING_GROUP_TAG | a), "the founding key of the first member");
    let den = fauna.den_of(a);
    assert!(den.is_some() && den == fauna.den_of(b), "one den: {den:?} {:?}", fauna.den_of(b));

    // No second group while they live, however much prey stands.
    place(&world, &mut fauna, &[4, 12, 16, 20, 28, 32, 36, 44, 48, 52]);
    for _ in 0..3 {
        let again = check(&world, &mut flora, &mut fauna);
        assert_eq!((again.state, again.arrived_units), (ArrivalState::Arrived, 1), "{again:?}");
        assert_eq!(hounds(&fauna), pair, "no second group arrives");
    }

    // The arrived pair marks its den's ground (only a hound with a mate marks).
    let den = den.expect("a den");
    let mut marked = false;
    for _ in 0..40 {
        fauna.step_with(&world, &mut flora, 1);
        if !fauna.fresh_markers_at(vh, den, &world.view()).is_empty() {
            marked = true;
            break;
        }
    }
    assert!(marked, "the pair marked its den's ground");
}

/// A damp plain with a hand-placed leafy host; flower clusters are beside the nest tree.
fn rimling_ground() -> (cubarium_voxel::World, cubarium_voxel_flora::Flora) {
    use cubarium_voxel::{Command, Config, Material, Materials, World};
    let mut world = World::empty(Config { width: 32, height: 48, depth: 32, voxel_m: 0.25, ..Config::default() });
    let moisture = 0.4 * Materials::DEFAULT.pore_capacity(Material::Soil) * world.config().voxel_volume();
    for z in 0..32 {
        for x in 0..32 {
            world.apply(Command::AddWater { x, y: 1, z, volume_m3: moisture });
            world.apply(Command::SetMaterial { x, y: 1, z, material: Material::Soil });
        }
    }
    (world, cubarium_voxel_flora::Flora::new(Default::default()))
}

fn leafy_host(world: &cubarium_voxel::World, flora: &mut cubarium_voxel_flora::Flora, species: cubarium_voxel_flora::Species) {
    let wood = flora.config().species(species).wood_max;
    assert!(flora.apply(world, cubarium_voxel_flora::Command::Seed { x: 16, z: 16, species, wood }));
}

fn counted_config() -> FaunaConfig {
    let mut cfg = FaunaConfig::default();
    cfg.founding.arrival.sustain_days = 0.0;
    cfg.founding.arrival.rimling_eggs_per_host = 4;
    cfg.founding.arrival.rimling_young_per_host = 2;
    cfg.rimling.egg_hatch_moisture = 0.2;
    cfg
}

#[test]
fn rimlings_need_leaf_and_arrive_as_paid_eggs_and_young_under_a_host() {
    use cubarium_voxel_fauna::{Command, Fauna, Pose, StartingStores};
    use cubarium_voxel_flora::Species;
    let (world, mut flora) = rimling_ground();
    let clocks = world.config().ecology_clocks();
    let mut fauna = Fauna::new(counted_config());
    let f = Founder::Rimling;
    let mut groups = [(ArrivalState::Off, 0); Founder::COUNT];
    groups[f.index()] = (ArrivalState::Pending, 4);
    let mut ceiling = [0; Founder::COUNT];
    ceiling[f.index()] = 6;
    arrival::open(&world, &flora, &mut fauna, groups, ceiling);
    let meter = ProductionMeter { at_s: clocks.day_s, ..Default::default() };
    assert!(arrival::check_metered(&world, &mut flora, &mut fauna, meter.clone()).arrived.is_empty());
    let cfg = fauna.config().founding.arrival;
    let leaf = crate::pyramid::rimling_leaf_need(6.5, 1.0, &cfg) / cfg.rimling_take_share;
    let mut meter = ProductionMeter { at_s: 2.0 * clocks.day_s, ..meter };
    meter.foliage_built[Species::Vaulttree.index()] = leaf;
    // Production alone cannot put eggs where there is no current host.
    assert!(arrival::check_metered(&world, &mut flora, &mut fauna, meter.clone()).arrived.is_empty());
    assert_eq!(fauna.arrivals().of(f).state, ArrivalState::Pending);
    leafy_host(&world, &mut flora, Species::Vaulttree);
    meter.at_s += clocks.day_s;
    meter.foliage_built[Species::Vaulttree.index()] += leaf;
    assert_eq!(arrival::check_metered(&world, &mut flora, &mut fauna, meter).arrived, vec![(f, 6)]);
    let av = fauna.view();
    let stocks = av.rimling_stocks();
    assert_eq!((stocks.eggs, stocks.young, stocks.adults), (4, 2.0, 0));
    assert!(av.animals.is_empty());
    assert_eq!(av.ledger.rimling.eggs_founded.heads, 4.0);
    assert!(close(av.ledger.introduced_organic_in, av.ledger.rimling.eggs_founded.organic + av.ledger.larva.founded_in.organic));
    let pose = Pose { x: 4.0, z: 4.0, y_m: 2.0, heading_rad: 0.0 };
    assert!(!fauna.apply(&world, Command::IntroduceAloft { pose, founder: f, stores: StartingStores::FULL }));
}

#[test]
fn dormant_rimling_eggs_keep_the_rearrival_roster_arrived() {
    use cubarium_voxel_fauna::Fauna;
    use cubarium_voxel_flora::Species;
    let (world, mut flora) = rimling_ground();
    leafy_host(&world, &mut flora, Species::Vaulttree);
    let mut cfg = counted_config();
    cfg.founding.arrival.rearrive = true;
    cfg.founding.arrival.rimling_young_per_host = 0;
    let mut fauna = Fauna::new(cfg);
    let f = Founder::Rimling;
    assert_eq!(crate::habitat::arrive(&world, &mut flora, &mut fauna, f, 4), 4);
    let stock = fauna.view().rimling_stocks();
    assert_eq!((stock.eggs, stock.young, stock.adults), (4, 0.0, 0));
    let mut groups = [(ArrivalState::Off, 0); Founder::COUNT];
    groups[f.index()] = (ArrivalState::Arrived, 4);
    arrival::open(&world, &flora, &mut fauna, groups, [4; Founder::COUNT]);
    fauna.arrivals_mut().next_check_s = Some(arrival::now_s(&world));
    assert!(arrival::check(&world, &mut flora, &mut fauna).arrived.is_empty());
    assert_eq!(fauna.arrivals().of(f).state, ArrivalState::Arrived);
}

#[test]
fn skewgaze_needs_recent_rimling_emergence_and_a_free_nest_and_arrives_bonded() {
    use cubarium_voxel_fauna::{Fauna, skewgaze};
    use cubarium_voxel_flora::Species;
    let f = Founder::Skewgaze;
    for (rimlings, recent, tree, occupied) in [
        (false, false, true, false),
        (true, false, true, false),
        (true, true, false, false),
        (true, true, true, true),
        (true, true, true, false),
    ] {
        let (world, mut flora) = rimling_ground();
        leafy_host(&world, &mut flora, if tree { Species::Vaulttree } else { Species::Bloomcrown });
        let mut cfg = counted_config();
        // Even with a flower table and fruit in the diet, this lineage reads rimlings.
        cfg.founders[f.index()].nest = cfg.founder(Founder::Bellwing).nest;
        let mut fauna = Fauna::new(cfg);
        if rimlings {
            assert_eq!(crate::habitat::arrive(&world, &mut flora, &mut fauna, Founder::Rimling, 6), 6);
        }
        if occupied {
            skewgaze::found_pair(&mut fauna, &world, &flora, 4.0, 4.0).expect("fixture occupies the only tree");
        }
        let mut groups = [(ArrivalState::Off, 0); Founder::COUNT];
        groups[f.index()] = (ArrivalState::Pending, 2);
        arrival::open(&world, &flora, &mut fauna, groups, [8; Founder::COUNT]);
        let clocks = world.config().ecology_clocks();
        let need = crate::pyramid::skewgaze_pair_need(fauna.config(), clocks.bio_year_s);
        let take_share = fauna.config().founding.arrival.hunter_take_share;
        let meter = ProductionMeter {
            at_s: clocks.bio_year_s,
            rimling_emerged_heads: if recent { 100_000.0 } else { 0.0 },
            rimling_emerged_organic: if recent { 4.0 * need / take_share } else { 0.0 },
            fruit: 1000.0,
            ..Default::default()
        };
        let out = arrival::check_metered(&world, &mut flora, &mut fauna, meter);
        let read = fauna.arrivals().of(f);
        assert!(close(read.supply_kg_yr, if recent { 4.0 * need } else { 0.0 }));
        let census = skewgaze::census(&fauna);
        if recent && tree && !occupied {
            assert_eq!(out.arrived, vec![(f, 2)]);
            assert_eq!(read.state, ArrivalState::Arrived);
            assert_eq!((fauna.view().animals.len(), census.pairs, census.grounds), (2, 1, 1));
        } else {
            assert!(out.arrived.is_empty());
            assert_eq!(read.state, ArrivalState::Pending);
            assert_eq!(fauna.view().animals.len(), if occupied { 2 } else { 0 });
        }
    }
}

/// MYC-SWITCH: **the capgnawer's cap-tissue production is the glowcap's mycelium**, not a
/// stand's foliage. A network founded on wet littered ground grows for two minutes with no
/// glowcap stand anywhere; the meter's glowcap column is the troops' caps built plus the
/// grazeable share of the mycelium grown, and it is above zero.
#[test]
fn the_meter_reads_the_glowcap_s_caps_and_grazeable_mycelium() {
    use cubarium_voxel::weather::{DayClock, DayMode};
    use cubarium_voxel::{Command as WorldCommand, Material, World};
    use cubarium_voxel_flora::{Deposit, DepositKind, Flora, FloraConfig, Site, Species};
    let n = 12u32;
    let mut w = World::empty(cubarium_voxel::Config {
        width: n, height: 8, depth: n, voxel_m: 0.125, seed: 7,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..cubarium_voxel::Config::default()
    });
    let fc = w.config().materials.field_capacity(Material::Soil) * w.config().materials.pore_capacity(Material::Soil) * w.config().voxel_volume();
    for z in 0..n {
        for x in 0..i64::from(n) {
            w.apply(WorldCommand::SetMaterial { x, y: 0, z, material: Material::Bedrock });
            for y in 1..=2 {
                w.apply(WorldCommand::AddWater { x, y, z, volume_m3: fc });
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    let mut c = FloraConfig::for_voxel_size(0.125);
    c.step_every = 40;
    let mut flora = Flora::in_world(&w, c);
    for z in 0..n {
        for x in 0..n {
            assert!(flora.deposit(Site { x, y: 2, z }, Deposit { kind: DepositKind::Litter, organic: 0.003, mineral: 6e-5, energy: 0.006 }));
        }
    }
    assert!(flora.found_mycelium(&w) > 0, "fixture: a network");
    for _ in 0..(120.0 / cubarium_voxel::DT) as u64 {
        w.advance_tick();
        flora.step_clocked(&mut w, 1);
    }
    let v = flora.view();
    assert!(v.stands.iter().all(|s| s.species != Species::Glowcap));
    let l = &v.ledger;
    assert!(l.myc_grown > 0.0, "fixture: the mycelium grew");
    let graze = flora.config().mycelium.graze_fraction;
    let want = l.foliage_built[Species::Glowcap.index()] + l.caps_built + graze * l.myc_grown;
    let m = arrival::meter_now(&flora, 0.0);
    assert!(close(m.foliage_built[Species::Glowcap.index()], want), "{} vs {want}", m.foliage_built[Species::Glowcap.index()]);
    assert!(m.foliage_built[Species::Glowcap.index()] > 0.0);
}
