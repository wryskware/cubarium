//! **ARRIVAL-TESTS-3 (independent pass): how many arrive.** The group that arrives is
//! `clamp(floor(S / n), G, max(C, G))` in the founding's own units, where `S` is the supply
//! the arriving check recorded, `n` the need of one unit (the floor group's need over `G`),
//! `G` the floor group and `C` the founding count scaled by land (ARRIVAL-3, 2026-12-03).
//! What the implementer's `arrival_tests.rs` leaves open:
//!
//! - readiness still tests the floor group alone, and a supply between `G` and `G + 1`
//!   brings exactly `G`;
//! - the size is the arriving check's supply, not the check that first found it ready;
//! - the ceiling is the founding count scaled by land, a per-world lineage's is not scaled
//!   and it arrives as one pack whatever the supply;
//! - a clutch-founded lineage is sized in clutches (and `fill` off brings its floor);
//! - placement short of the units asked still arrives, and is never topped up;
//! - a re-arrival is sized by the supply then;
//! - the ceiling and the arrived units survive a save; a pending save arrives as the
//!   uninterrupted run does.
//!
//! Most cases drive [`arrival::check`] by hand, as `arrival_capacity_indep.rs` does: the
//! world clock moves a day at a time and the day's litter is set through the roster's meter,
//! so a litter-eater's (code `Blind`) supply is a hand-worked multiple of its floor group's
//! need. Each expected count below is that multiple worked through the formula by hand.

use cubarium_voxel::{Config, World};
use cubarium_voxel_fauna::arrival::{ArrivalRecord, ArrivalState};
use cubarium_voxel_fauna::{ArrivalMode, Command, Fauna, FaunaConfig, Food, Founder, StartingStores, TICK_HZ};
use cubarium_voxel_flora::Flora;
use cubarium_voxel_sim::{arrival, habitat, saved, scene, Sim, SimConfig};

const SHREDDER: Founder = Founder::Blind;
/// The pack hunter (the Veilhound); its code identifier.
const HOUND: Founder = Founder::Chorister;
const LANTERNJAW: Founder = Founder::Lanternjaw;
const BELLWING: Founder = Founder::Bellwing;

/// Upkeep per kg a second, awake and asleep alike; litter kept at 0.5, a fifth spilt: one
/// litter-eater then needs `2.5·M·b·Y` of litter a year (as in `arrival_capacity_indep.rs`).
const M: f64 = 1e-6;
const SHARE: f64 = 0.2;

fn found(cfg: FaunaConfig) -> (World, Flora, Fauna, habitat::Seeded) {
    let mut world = scene::authored(Config { width: 64, height: 24, depth: 6, ..Config::default() });
    let mut flora = Flora::new(Default::default());
    let mut fauna = Fauna::new(cfg);
    let seeded = habitat::seed(&mut world, &mut flora, &mut fauna);
    (world, flora, fauna, seeded)
}

fn bodies_of(fauna: &Fauna, f: Founder) -> usize {
    fauna.view().animals.iter().filter(|a| a.founder == Some(f)).count()
}

fn eggs_of(fauna: &Fauna, f: Founder) -> usize {
    fauna.view().clutches.iter().filter(|c| c.lineage == f).map(|c| c.count as usize).sum()
}

/// Every founding count 0, the by-capacity mode, land counted as written (scale 1).
fn empty_roster() -> FaunaConfig {
    let mut cfg = FaunaConfig::default();
    for f in Founder::ALL {
        cfg.founders[f.index()].founding_count = 0;
    }
    let a = &mut cfg.founding.arrival;
    a.mode = ArrivalMode::ByCapacity;
    a.check_days = 1.0;
    a.fill = true;
    a.rearrive = false;
    cfg.founding.reference_land_m2 = 0.0;
    cfg
}

/// The litter-eater alone on the roster: floor `group`, founding count `count`.
fn shredder_config(group: usize, count: usize, sustain_days: f64) -> FaunaConfig {
    let mut cfg = empty_roster();
    let p = &mut cfg.founders[SHREDDER.index()];
    p.founding_count = count;
    p.founding_per_world = false;
    p.arrival_group = group;
    p.core.maintenance_per_s = M;
    p.motor_respiration_per_s = 0.0;
    p.sleep_upkeep = 1.0;
    p.core.reproduction.breeds = false;
    p.yield_by_food = [0.0; Food::COUNT];
    p.yield_by_food[Food::Litter.index()] = 0.5;
    p.bite_spill_fraction = 0.2;
    cfg.founding.arrival.plant_take_share = SHARE;
    cfg.founding.arrival.sustain_days = sustain_days;
    cfg
}

/// A day's litter that carries `groups` floor groups of `group` litter-eaters at the take
/// share: `share · δ · Y / D = groups · 2.5 · G · M · b · Y`.
fn litter_for(cfg: &FaunaConfig, group: usize, groups: f64, day: f64) -> f64 {
    let b = cfg.founder(SHREDDER).core.body_max;
    groups * 2.5 * group as f64 * M * b * day / SHARE
}

fn day_s(world: &World) -> f64 {
    world.config().ecology_clocks().day_s
}

/// Move the clock on one day, make the day's production `litter` of litter and nothing else,
/// and run the check.
fn check_after_a_day(world: &mut World, flora: &mut Flora, fauna: &mut Fauna, litter: f64) -> arrival::Checked {
    let day = day_s(world);
    for _ in 0..(day * f64::from(TICK_HZ)).round() as u64 {
        world.advance_tick();
    }
    let now = arrival::now_s(world);
    assert!(fauna.arrivals().due(now), "a check is due a day after the last");
    let mut m = arrival::meter_now(flora, now - day);
    m.litter -= litter;
    fauna.arrivals_mut().meter = m;
    arrival::check(world, flora, fauna)
}

/// The litter-eater's run: day `k` grows enough litter to carry `days[k]` floor groups; the
/// record and the bodies standing after every day.
fn shredder_days(cfg: FaunaConfig, days: &[f64]) -> Vec<(ArrivalRecord, usize)> {
    let group = cfg.founder(SHREDDER).arrival_group;
    let (mut world, mut flora, mut fauna, _) = found(cfg.clone());
    assert_eq!(fauna.arrivals().of(SHREDDER).state, ArrivalState::Pending, "fixture: the litter-eater waits");
    let day = day_s(&world);
    days.iter()
        .map(|&g| {
            check_after_a_day(&mut world, &mut flora, &mut fauna, litter_for(&cfg, group, g, day));
            (*fauna.arrivals().of(SHREDDER), bodies_of(&fauna, SHREDDER))
        })
        .collect()
}

fn remove_all(fauna: &mut Fauna, f: Founder) {
    let ids: Vec<u64> = fauna.view().animals.iter().filter(|a| a.founder == Some(f)).map(|a| a.id).collect();
    for id in ids {
        fauna.remove_body(id).expect("the body is removed");
    }
}

/// Grown bellwings placed on the founded world, as prey for a hunter's readiness.
fn place_bellwings(world: &World, fauna: &mut Fauna, n: i64) -> usize {
    let depth = world.config().depth;
    for k in 0..n {
        let x = 1 + 2 * (k % 31);
        let z = 1 + (k / 31) as u32 % (depth - 2).max(1);
        fauna.apply(world, Command::IntroduceFounder { x, z, founder: BELLWING, stores: StartingStores::FULL, heading_rad: 0.0 });
    }
    bodies_of(fauna, BELLWING)
}

fn check_now(world: &World, flora: &mut Flora, fauna: &mut Fauna) -> arrival::Checked {
    fauna.arrivals_mut().next_check_s = Some(arrival::now_s(world));
    arrival::check(world, flora, fauna)
}

// ------------------------------------------------------------------ requirement 2

/// **Readiness tests the floor group alone; a supply between `G` and `G + 1` brings `G`.**
/// Floor 4, founding count 10. Day 1 carries 0.98 groups: not ready (a readiness of one
/// unit, or of the supply's own size, would admit it). Day 2 carries 1.2 groups, 4.8 units:
/// ready (a readiness of the ceiling, 10, would not be), and exactly 4 arrive. The need the
/// check recorded is the floor group's, `2.5 · 4 · M · b · Y`, not the ceiling's.
#[test]
fn readiness_tests_the_floor_and_a_supply_short_of_one_more_brings_the_floor() {
    let cfg = shredder_config(4, 10, 0.0);
    let run = shredder_days(cfg.clone(), &[0.98, 1.2]);
    let (r1, n1) = run[0];
    assert_eq!((r1.state, n1, r1.ready_checks), (ArrivalState::Pending, 0, 0), "0.98 of the floor's need: {r1:?}");
    let (r2, n2) = run[1];
    assert_eq!(r2.state, ArrivalState::Arrived, "1.2 floor groups with a ceiling of 10: {r2:?}");
    assert_eq!((r2.arrived_units, n2, r2.arrived_bodies), (4, 4, 4), "4.8 units carried: {r2:?}");
    let b = cfg.founder(SHREDDER).core.body_max;
    let year = scene::authored(Config { width: 64, height: 24, depth: 6, ..Config::default() }).config().ecology_clocks().bio_year_s;
    let want = 2.5 * 4.0 * M * b * year;
    assert!((r2.need_kg_yr - want).abs() <= 1e-9 * want, "need {} against the floor group's {want}", r2.need_kg_yr);
}

// ------------------------------------------------------------------ requirement 3

/// **The size is the arriving check's supply, not the first ready check's.** Sustain one
/// day, floor 4, founding count 10. Ready on day 1, arriving on day 2. Day 1 carries 2.3
/// groups (9.2 units) and day 2 1.3 (5.2): 5 arrive, not 9. The other way round, 1.3 then
/// 2.3: 9 arrive, not 5. Neither the first reading nor the larger or smaller of the two
/// passes both.
#[test]
fn the_group_is_sized_by_the_arriving_checks_supply_not_the_first_ready_one() {
    for (first, then, want) in [(2.3, 1.3, 5usize), (1.3, 2.3, 9)] {
        let run = shredder_days(shredder_config(4, 10, 1.0), &[first, then]);
        let (r1, n1) = run[0];
        assert_eq!((r1.state, n1), (ArrivalState::Pending, 0), "fixture: waiting after the first ready check: {r1:?}");
        assert!(r1.ready_since_s.is_some(), "fixture: ready at the first check: {r1:?}");
        let (r2, n2) = run[1];
        assert_eq!(r2.state, ArrivalState::Arrived, "{r2:?}");
        assert_eq!((r2.arrived_units, n2), (want, want), "{first} then {then} floor groups: {r2:?}");
    }
}

// ------------------------------------------------------ requirements 1 and 5 (land scale)

/// **The ceiling is the founding count scaled by land; a per-world lineage's is not, and
/// it arrives as one pack however large the supply.** One world at land scale 4: the
/// litter-eater founded 3 (floor 4) and the Veilhound founded one pack per world (its floor
/// the founding count), its costs cut a billionfold among 60 grown bellwings, its only
/// prey. One check whose litter carries a thousand floor groups and whose prey carries the
/// hound many thousand times over: the litter-eater arrives 12 (3 × 4, not 3), the
/// Veilhound as one pack (ceiling 1, not 4), its bodies one pack's.
#[test]
fn the_ceiling_scales_with_land_but_a_per_world_pack_arrives_as_one() {
    let mut cfg = shredder_config(4, 3, 0.0);
    cfg.founding.arrival.hunter_take_share = 0.5;
    {
        let vh = &mut cfg.founders[HOUND.index()];
        vh.founding_count = 1;
        vh.founding_per_world = true;
        vh.arrival_group = 0;
        vh.core.maintenance_per_s *= 1e-9;
        vh.motor_respiration_per_s *= 1e-9;
        vh.core.reproduction.breeds = false;
        let h = vh.hunter.as_mut().expect("the Veilhound hunts");
        h.prey = [false; Founder::COUNT];
        h.prey[BELLWING.index()] = true;
        h.prey_min_body_ratio = 0.0;
    }
    let land = found(cfg.clone()).3.land_m2;
    assert!(land > 0.0, "fixture: the world has land");
    cfg.founding.reference_land_m2 = land / 4.0;
    let (mut world, mut flora, mut fauna, seeded) = found(cfg.clone());
    assert!((seeded.land_scale - 4.0).abs() < 1e-9, "fixture: land scale {}", seeded.land_scale);
    let (s, h) = (*fauna.arrivals().of(SHREDDER), *fauna.arrivals().of(HOUND));
    assert_eq!((s.state, s.group, s.ceiling), (ArrivalState::Pending, 4, 12), "the litter-eater's ceiling is 3 at land scale 4: {s:?}");
    assert_eq!((h.state, h.group, h.ceiling), (ArrivalState::Pending, 1, 1), "a per-world pack is not scaled: {h:?}");
    assert!(place_bellwings(&world, &mut fauna, 60) >= 10, "fixture: bellwings stand");
    let day = day_s(&world);
    let litter = litter_for(&cfg, 4, 1000.0, day);
    check_after_a_day(&mut world, &mut flora, &mut fauna, litter);
    let (s, h) = (*fauna.arrivals().of(SHREDDER), *fauna.arrivals().of(HOUND));
    assert!(h.need_kg_yr > 0.0 && h.supply_kg_yr >= 100.0 * h.need_kg_yr, "fixture: the prey carries many packs: {h:?}");
    assert_eq!(s.state, ArrivalState::Arrived, "{s:?}");
    assert_eq!((s.arrived_units, bodies_of(&fauna, SHREDDER)), (12, 12), "{s:?}");
    assert_eq!(h.state, ArrivalState::Arrived, "{h:?}");
    // VH-PAIR: an arriving group is the table's `arrival_size` adults (a pair), not `pack_size`.
    let pack = cfg.founder(HOUND).pack.expect("the Veilhound founds packs").arrival_bodies();
    assert_eq!(h.arrived_units, 1, "{h:?}");
    assert_eq!((bodies_of(&fauna, HOUND), h.arrived_bodies), (pack, pack), "one pack of {pack}: {h:?}");
}

// ------------------------------------------------------------- requirements 5 and 4 (clutches)

/// The lanternjaw (founded as an egg bank) pending alone with floor 2 clutches, founding
/// count 6, 3 eggs a clutch, no movement cost and no young, among 60 grown bellwings (its
/// only prey). A first check that cannot arrive (a long sustain) reads how many clutches the
/// prey carries; its upkeep is then scaled so that the prey carries exactly 3.5 clutches
/// (the need is proportional to upkeep here), and a second check arrives. The record and
/// the eggs in the world after it.
fn lanternjaw_at_three_and_a_half_clutches(fill: bool) -> (ArrivalRecord, usize) {
    let mut cfg = empty_roster();
    cfg.founding.arrival.hunter_take_share = 0.5;
    cfg.founding.arrival.sustain_days = 1000.0;
    {
        let lj = &mut cfg.founders[LANTERNJAW.index()];
        lj.founding_count = 6;
        lj.founding_per_world = false;
        lj.arrival_group = 2;
        lj.motor_respiration_per_s = 0.0;
        lj.core.reproduction.breeds = false;
        lj.core.reproduction.clutch_size = 3;
        lj.core.reproduction.clutch_max = 3;
        let h = lj.hunter.as_mut().expect("the lanternjaw hunts");
        h.prey = [false; Founder::COUNT];
        h.prey[BELLWING.index()] = true;
        h.prey_min_body_ratio = 0.0;
    }
    let (world, mut flora, mut fauna, _) = found(cfg.clone());
    let r = *fauna.arrivals().of(LANTERNJAW);
    assert_eq!((r.state, r.group, r.ceiling), (ArrivalState::Pending, 2, 6), "fixture: {r:?}");
    assert!((r.group_bodies - 6.0).abs() < 1e-12, "fixture: 2 clutches of 3: {r:?}");
    assert!(place_bellwings(&world, &mut fauna, 60) >= 10, "fixture: bellwings stand");
    check_now(&world, &mut flora, &mut fauna);
    let r = *fauna.arrivals().of(LANTERNJAW);
    assert!(r.supply_kg_yr > 0.0 && r.need_kg_yr > 0.0, "fixture: prey yield and a need: {r:?}");
    let carried = r.supply_kg_yr / (r.need_kg_yr / 2.0);
    let mut c = cfg;
    c.founding.arrival.sustain_days = 0.0;
    c.founding.arrival.fill = fill;
    c.founders[LANTERNJAW.index()].core.maintenance_per_s *= carried / 3.5;
    fauna.replace_config(c).expect("a valid config");
    let out = check_now(&world, &mut flora, &mut fauna);
    let r = *fauna.arrivals().of(LANTERNJAW);
    let now_carried = r.supply_kg_yr / (r.need_kg_yr / 2.0);
    assert!((now_carried - 3.5).abs() < 1e-6, "fixture: the prey carries {now_carried} clutches, not 3.5");
    assert!(out.arrived.iter().any(|(f, _)| *f == LANTERNJAW), "{r:?}");
    (r, eggs_of(&fauna, LANTERNJAW))
}

/// **A clutch-founded lineage is counted in clutches.** The prey carries 3.5 clutches: 3
/// clutches arrive, 9 eggs (a count in eggs would carry 10.5 and be cut to the ceiling of
/// 6). With `fill` off, the floor: 2 clutches, 6 eggs.
#[test]
fn a_clutch_founded_lineage_arrives_in_whole_clutches_and_fill_off_brings_its_floor() {
    let (r, eggs) = lanternjaw_at_three_and_a_half_clutches(true);
    assert_eq!(r.state, ArrivalState::Arrived, "{r:?}");
    assert_eq!((r.arrived_units, eggs, r.arrived_bodies), (3, 9, 9), "3.5 clutches carried: {r:?}");
    let (r, eggs) = lanternjaw_at_three_and_a_half_clutches(false);
    assert_eq!((r.arrived_units, eggs, r.arrived_bodies), (2, 6, 6), "fill off: {r:?}");
}

// ------------------------------------------------------------------ requirement 6

/// **Placement short of the units asked still arrives, and is never topped up.** Floor 4,
/// founding count 100,000 on a small world: a supply of a million floor groups asks for
/// 100,000 bodies, far more than its faces hold. The lineage arrives with the bodies placed
/// (some, fewer than asked). Re-arrival on: a second day as rich brings none more, and the
/// lineage stays arrived.
#[test]
fn placement_short_of_the_units_asked_still_arrives_and_is_not_topped_up() {
    let mut cfg = shredder_config(4, 100_000, 0.0);
    cfg.founding.arrival.rearrive = true;
    let run = shredder_days(cfg, &[1e6, 1e6]);
    let (r1, n1) = run[0];
    assert_eq!(r1.state, ArrivalState::Arrived, "{r1:?}");
    assert!(n1 > 0 && n1 < 100_000, "fixture: the world holds some, not all, of the 100,000 asked ({n1})");
    assert_eq!(r1.arrived_bodies, n1, "{r1:?}");
    let (r2, n2) = run[1];
    assert_eq!(n2, n1, "topped up on the next check");
    assert_eq!((r2.state, r2.arrived_bodies, r2.arrived_s), (ArrivalState::Arrived, n1, r1.arrived_s), "{r2:?}");
}

// ------------------------------------------------------- requirements 7 and 8 (after arrival)

/// **A re-arrival is sized by the supply then; the arrived units and the ceiling survive a
/// save.** Floor 4, founding count 10, re-arrival on. Day 1 carries 1.6 groups: 6 arrive.
/// The layer is saved and read back: 6 units, ceiling 10, 6 bodies. Every body is taken out;
/// day 2 carries 2.3 groups: 9 come back (not 6, the first size, nor 4 or 10).
#[test]
fn a_rearrival_is_sized_by_the_supply_then_and_a_save_keeps_units_and_ceiling() {
    let mut cfg = shredder_config(4, 10, 0.0);
    cfg.founding.arrival.rearrive = true;
    let (mut world, mut flora, mut fauna, _) = found(cfg.clone());
    let day = day_s(&world);
    check_after_a_day(&mut world, &mut flora, &mut fauna, litter_for(&cfg, 4, 1.6, day));
    let r = *fauna.arrivals().of(SHREDDER);
    assert_eq!((r.state, r.arrived_units, r.ceiling, bodies_of(&fauna, SHREDDER)), (ArrivalState::Arrived, 6, 10, 6), "fixture: {r:?}");

    let loaded = saved::decode_fauna(&fauna.save()).expect("the layer reads back");
    let l = loaded.arrivals().of(SHREDDER);
    assert_eq!((l.state, l.arrived_units, l.ceiling, l.group, l.arrived_bodies), (ArrivalState::Arrived, 6, 10, 4, 6), "read back: {l:?}");

    remove_all(&mut fauna, SHREDDER);
    let out = check_after_a_day(&mut world, &mut flora, &mut fauna, litter_for(&cfg, 4, 2.3, day));
    let r = *fauna.arrivals().of(SHREDDER);
    assert_eq!(r.state, ArrivalState::Arrived, "{r:?}");
    assert_eq!((r.arrived_units, bodies_of(&fauna, SHREDDER), r.arrived_bodies), (9, 9, 9), "9.2 units carried at re-arrival: {r:?}");
    assert!(out.arrived.contains(&(SHREDDER, 9)), "{:?}", out.arrived);
}

// ------------------------------------------------------------ requirement 8 (pending save)

type Bytes = (Vec<u8>, Vec<u8>, Vec<u8>);

fn bytes(sim: &Sim) -> Bytes {
    (sim.world().save(), cubarium_voxel_flora::snapshot::encode(sim.flora()), sim.fauna().save())
}

/// **A save taken while pending arrives with the same count at the same minute.** A plain
/// run: a cheap frondgrazer, floor 2, founding count 10, checks every 0.01 day, sustain two
/// of them. Saved at the first tick it is ready and waiting, read back as the sim reads a
/// save and stepped to the same tick as the uninterrupted run. The uninterrupted run brings
/// more than the floor (so the saved ceiling decides the count); the loaded run brings the
/// same units and bodies at the same minute, with the same ceiling.
#[test]
fn a_pending_save_arrives_with_the_same_count_at_the_same_minute() {
    let mut cfg = empty_roster();
    {
        let g = &mut cfg.founders[Founder::Browser.index()];
        g.founding_count = 10;
        g.founding_per_world = false;
        g.arrival_group = 2;
        g.core.maintenance_per_s *= 1e-6;
        g.motor_respiration_per_s *= 1e-6;
    }
    let a = &mut cfg.founding.arrival;
    a.check_days = 0.01;
    a.sustain_days = 0.02;
    a.plant_take_share = 1.0;
    let sim = |cfg: FaunaConfig| {
        let (world, flora, fauna, _) = found(cfg);
        Sim::ambient(world, flora, fauna, SimConfig::with_threads(1))
    };
    let total = 800usize;
    let mut run = sim(cfg);
    let mut kept: Option<(usize, Bytes)> = None;
    for t in 1..=total {
        run.step();
        let r = run.fauna().arrivals().of(Founder::Browser);
        if kept.is_none() && r.state == ArrivalState::Pending && r.ready_since_s.is_some() {
            kept = Some((t, bytes(&run)));
        }
    }
    let (at, b) = kept.expect("fixture: the frondgrazer was ready and waiting at some tick");
    let want = *run.fauna().arrivals().of(Founder::Browser);
    assert_eq!(want.state, ArrivalState::Arrived, "fixture: it arrived in the run: {want:?}");
    assert!(want.arrived_units > 2, "fixture: the supply carried more than the floor: {want:?}");
    let (world, flora, fauna) = saved::decode(&b.0, &b.1, &b.2, &[]).expect("the save reads");
    assert_eq!(fauna.arrivals().of(Founder::Browser).ceiling, 10, "the ceiling is saved while pending");
    let mut loaded = Sim::ambient(world, flora, fauna, SimConfig::with_threads(1));
    for _ in at + 1..=total {
        loaded.step();
    }
    assert_eq!(loaded.world().tick(), run.world().tick());
    let got = *loaded.fauna().arrivals().of(Founder::Browser);
    assert_eq!(
        (got.state, got.arrived_s, got.arrived_units, got.arrived_bodies, got.ceiling),
        (want.state, want.arrived_s, want.arrived_units, want.arrived_bodies, want.ceiling),
        "loaded {got:?} against uninterrupted {want:?}"
    );
    assert_eq!(
        loaded.fauna().arrivals().arrival_minute(Founder::Browser),
        run.fauna().arrivals().arrival_minute(Founder::Browser)
    );
}
