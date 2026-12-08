//! CISTERN-TEST: the independent pass over the cistern (Wrysk, 2026-12-07, design/colony.md,
//! "Water" and "The first demo";
//! Colony: "real water in the tank yeah, and build thirst for colonists"). The expectations come
//! from the requirement and the books, not from the branch's output:
//! - the water is the world's own: a fetch, a pour and a drink under the closed budget leave the
//!   world's water (stores, air and cloud) plus the water in colonists' hands exactly as it was,
//!   and what bodies drank is what the air was given;
//! - several colonists fetching for and drinking from one tank never put in more than its room,
//!   never draw one cell twice at once, never leave a negative cell or a stale reservation, and
//!   pour nothing beside the tank;
//! - thirst weakens at `weak_days` and kills at `lethal_days` (read back from the config the case
//!   sets) when the only water is walled off, never weakens a colonist that can reach water, and
//!   kills before hunger does under the shipped knobs;
//! - a save taken mid-fetch and mid-drink loads as it was and carries on with the books closed;
//! - a tank left part-built when night falls is finished, and nobody is walled inside it.
//!
//! CISTERN-3 (Wrysk, 2026-12-08) made the tank a lined pit in the ground under a kerb and a lid
//! with a draw hatch; the fixtures here follow (deeper ground, the pit dug, a store for the dug
//! stone and spoil, the shipped 3 x 3 inside for the building cases).

use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony as colony;
use colony::{BuildingKind, JobKind, Phase};
use cubarium_voxel_fauna::{Departure, Fauna, FaunaConfig, Founder, SettlementConfig, State, TICK_HZ};
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::staged::Residuals;
use cubarium_voxel_sim::{ScheduleMode, Sim, SimConfig, saved};

const V: f64 = 0.25;
const W: u32 = 48;
const H: u32 = 12;
const DEPTH: u32 = 16;
/// The ground's top row: room under it for the pit and its liner floor.
const TOP: u32 = 5;
const Z: u32 = 8;
const POND_X: std::ops::Range<u32> = 30..34;
const POND_Z: std::ops::Range<u32> = 6..11;
/// The thirst the cases set: a day's need, m³ (explicit, never the shipped number).
const NEED: f64 = 0.002;

fn day_off(day_s: f64) -> DayClock {
    DayClock { mode: DayMode::Off, length_min: day_s / 60.0, ..DayClock::default() }
}

/// Soil to `TOP`, optionally a pond of full cells dug into the top soil row, no rain, no sun.
fn world(closed: bool, day: DayClock, pond: bool) -> World {
    let mut w = World::empty(VoxelConfig {
        width: W,
        height: H,
        depth: DEPTH,
        voxel_m: V,
        day,
        evaporation_m_per_s: 0.0,
        rain_m_per_s: 0.0,
        closed_water_budget: closed,
        ..VoxelConfig::default()
    });
    for z in 0..DEPTH {
        for x in 0..W {
            for y in 1..=TOP {
                w.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    if pond {
        let cell = V * V * V;
        for z in POND_Z {
            for x in POND_X {
                w.apply(WorldCommand::SetMaterial { x: i64::from(x), y: TOP, z, material: Material::Air });
                let got = w.apply(WorldCommand::AddWater { x: i64::from(x), y: TOP, z, volume_m3: cell });
                assert!((got - cell).abs() < 1e-12, "fixture: a full pond cell");
            }
        }
    }
    w
}

/// The case's knobs: a 2 x 2 tank 3 courses deep, a 4 l load, thirst at `NEED` a day (drink at
/// 0.25 day, weak at 1, dead at 2); no latrine, no shelter-seeking, no trip margin.
fn knobs() -> SettlementConfig {
    let mut k = SettlementConfig::default();
    k.trip_margin = 0.0;
    k.sleep.go_below = 0.0;
    k.latrine.max_hold_days = 1e9;
    k.latrine.urgent_after_s = 1e9;
    k.cistern.inner_x = 2;
    k.cistern.inner_z = 2;
    k.cistern.depth = 3;
    k.cistern.load_m3 = 0.004;
    k.cistern.fill_s = 1.0;
    k.thirst.on = true;
    k.thirst.drink_m3_per_day = NEED;
    k.thirst.drink_days = 0.25;
    k.thirst.weak_days = 1.0;
    k.thirst.lethal_days = 2.0;
    k.thirst.weak_slow = 0.5;
    k
}

fn sim_of(world: World, k: SettlementConfig) -> Sim {
    let mut config = FaunaConfig { settlement: k, ..FaunaConfig::default() };
    config.founders[Founder::Colonist.index()].bowel.threshold_body = 1e6;
    let mut sim = Sim::new(world, Flora::new(FloraConfig::default()), Fauna::new(config), SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    sim.set_mode(ScheduleMode::Static);
    sim
}

fn colonist(sim: &mut Sim, x: u32) -> u64 {
    sim.spawn_colonist_arriving(At::Face { x, y: TOP, z: Z }, 0.0, 1.0, 1.0).expect("a colonist")
}

fn origin(x: u32) -> [u32; 3] {
    [x, TOP, Z - 1]
}

/// A cistern at column `x`, its pit dug and its cells set into the world, complete.
fn built_cistern(sim: &mut Sim, x: u32) -> u64 {
    let bp = colony::blueprints::plan(sim.fauna().config(), BuildingKind::Cistern, origin(x), &sim.world().view());
    for c in &bp.dig {
        sim.world_mut().apply(WorldCommand::SetMaterial { x: i64::from(c[0]), y: c[1], z: c[2], material: Material::Air });
    }
    for c in &bp.cells {
        sim.world_mut().apply(WorldCommand::SetMaterial { x: i64::from(c.cell[0]), y: c.cell[1], z: c.cell[2], material: c.material });
    }
    colony::place_building(sim.fauna_mut(), BuildingKind::Cistern, origin(x), Vec::new(), 0.0).expect("a cistern")
}

fn tank(sim: &Sim) -> colony::CisternWater {
    let all = colony::cisterns(sim.fauna(), &sim.world().view());
    assert_eq!(all.len(), 1, "one cistern");
    all[0]
}

fn in_hands(sim: &Sim) -> f64 {
    colony::holdings(sim.fauna(), sim.flora().config()).m3
}

/// Everything the world holds (stores, the air and the cloud) and the water in hands.
fn whole(sim: &Sim) -> f64 {
    sim.world().view().total_water_m3() + in_hands(sim)
}

/// Every book: the colony's, the world's stores, its air (closed budget) and its total.
fn books_close(sim: &Sim, when: &str) {
    let r = Residuals::of(sim.world(), sim.flora(), sim.fauna());
    assert_eq!(r.out_of(1e-9), None, "{when}");
    let v = sim.world().view();
    assert!(v.total_residual().abs() < 1e-12, "{when}: the world's total residual {:e}", v.total_residual());
    assert!(v.atmosphere_residual().abs() < 1e-12, "{when}: the air's residual {:e}", v.atmosphere_residual());
}

/// No cell holds negative free water or more than it can.
fn no_bad_cell(sim: &Sim, when: &str) {
    let v = sim.world().view();
    if let Some((i, f)) = v.free.iter().enumerate().find(|(_, f)| !(**f >= 0.0 && **f <= 1.0 + 1e-12)) {
        panic!("{when}: cell {i} holds free water {f}");
    }
}

fn job(sim: &Sim, id: u64) -> colony::Job {
    colony::colonist(sim.fauna(), id).expect("the colonist").1
}

fn thirst(sim: &Sim, id: u64) -> f64 {
    sim.fauna().animals().iter().find(|a| a.id == id).expect("alive").thirst_m3
}

/// **The closed budget keeps the world's water whole through a fetch, a pour and a drink.** A
/// colonist fetches two loads from the pond into the tank, then is made thirsty and drinks. Every
/// tick the world's water (stores, air, cloud) plus the water in hands is what it was at the
/// start (to rounding), and every book closes; at the end the air has been given exactly what was
/// drunk (`user_atmosphere_in`), and the drink was the thirst it had.
#[test]
fn closed_budget_fetch_pour_and_drink_keep_the_worlds_water_whole() {
    let mut sim = sim_of(world(true, day_off(1e6), true), knobs());
    let me = colonist(&mut sim, 12);
    built_cistern(&mut sim, 8);
    let load = sim.fauna().config().settlement.cistern.load_m3;
    let w0 = whole(&sim);
    let air0 = sim.world().view().ledger.user_atmosphere_in;
    let want = 0.5 * NEED;
    let (mut thirsty, mut carried) = (false, false);
    for tick in 0..12_000u32 {
        sim.step();
        let when = format!("tick {tick}");
        books_close(&sim, &when);
        assert!((whole(&sim) - w0).abs() <= 1e-12, "{when}: the world's water and the hands' {} against {w0}", whole(&sim));
        let (_, _, carry, _) = colony::colonist(sim.fauna(), me).expect("alive");
        carried |= carry.load.is_some();
        if !thirsty && tank(&sim).m3 >= 2.0 * load - 1e-12 && carry.load.is_none() {
            sim.fauna_mut().body_mut(me).thirst_m3 = want;
            thirsty = true;
        }
        if thirsty && colony::ledger(sim.fauna()).water_drunk_m3 > 0.0 && carry.load.is_none() {
            break;
        }
    }
    assert!(carried && thirsty, "it fetched two loads (carried {carried}, tank {:?})", tank(&sim));
    let drunk = colony::ledger(sim.fauna()).water_drunk_m3;
    assert!(drunk >= want && drunk < want * (1.0 + 1e-3), "it drank its thirst: {drunk} of {want}");
    let given = sim.world().view().ledger.user_atmosphere_in - air0;
    assert!((given - drunk).abs() < 1e-12, "the air was given what was drunk: {given} against {drunk}");
    assert!(thirst(&sim, me) < 1e-3 * want, "its thirst is slaked: {}", thirst(&sim, me));
}

/// What one tick of [`several_colonists_fetching_and_drinking_share_one_tank`] checks.
fn tank_tick(sim: &Sim, ids: &[u64], b: u64, cap: f64, w0: f64, when: &str) -> bool {
    books_close(sim, when);
    no_bad_cell(sim, when);
    assert!((whole(sim) - w0).abs() <= 1e-12, "{when}: the world's water and the hands'");
    let t = tank(sim);
    assert!(t.m3 <= cap + 1e-12, "{when}: never past its capacity: {t:?}");
    let mut sources = Vec::new();
    let mut fetching = false;
    for &id in ids {
        let j = job(sim, id);
        if j.kind != JobKind::Fetch {
            continue;
        }
        fetching = true;
        if matches!(j.phase, Phase::Travel | Phase::Work)
            && let Some(target) = j.target
        {
            assert!(!sources.contains(&target), "{when}: two fetchers draw from {target:?}");
            sources.push(target);
        }
    }
    if !fetching {
        let r = colony::state(sim.fauna()).reservations.inbound_cistern(b, None);
        assert!(r.abs() < 1e-15, "{when}: nobody fetches, yet {r} m3 is reserved inbound");
    }
    fetching
}

/// **Four colonists fetch for one small tank, then three of them drink from it while the others
/// refill it.** A 1 x 1 tank two cells deep holds 7.8 loads, so the last loads race for the last
/// room. Every tick: the tank never holds more than its inside, no cell goes negative or over
/// full, no two fetchers draw from one cell, nothing is reserved while nobody fetches, and the
/// closed world's water plus the hands' is whole. Once full: everything poured went into the tank
/// (none beside it), and it has no room for a load. Then three drink from it (the tank falls),
/// it is fetched for again, and it ends with no room for a load and nothing reserved.
#[test]
fn several_colonists_fetching_and_drinking_share_one_tank() {
    let mut k = knobs();
    k.cistern.inner_x = 1;
    k.cistern.inner_z = 1;
    let mut sim = sim_of(world(true, day_off(1e6), true), k);
    let ids = [colonist(&mut sim, 13), colonist(&mut sim, 15), colonist(&mut sim, 17), colonist(&mut sim, 19)];
    let b = built_cistern(&mut sim, 8);
    let cap = tank(&sim).capacity_m3;
    let load = k.cistern.load_m3;
    assert!((cap / load).fract() > 0.1, "fixture: the capacity is no whole number of loads");
    let w0 = whole(&sim);
    // Fill.
    let mut idle = 0u32;
    for tick in 0..20_000u32 {
        sim.step();
        let fetching = tank_tick(&sim, &ids, b, cap, w0, &format!("filling, tick {tick}"));
        idle = if fetching { 0 } else { idle + 1 };
        if idle > 600 && cap - tank(&sim).m3 < load {
            break;
        }
    }
    let full = tank(&sim).m3;
    let l = colony::ledger(sim.fauna());
    assert!(cap - full < load, "it filled: {full} of {cap}");
    assert!((l.water_to_world_m3 - full).abs() < 1e-12, "all that was poured is in the tank: poured {} tank {full}", l.water_to_world_m3);
    assert!((l.water_from_world_m3 - l.water_to_world_m3).abs() < 1e-12, "all that was drawn was poured");
    // Three drink from it at once (0.9 day of need each, under `weak_days`).
    let want = 0.9 * NEED;
    for &id in &ids[..3] {
        sim.fauna_mut().body_mut(id).thirst_m3 = want;
    }
    let (mut low, mut refetched, mut idle) = (full, false, 0u32);
    for tick in 0..20_000u32 {
        sim.step();
        let fetching = tank_tick(&sim, &ids, b, cap, w0, &format!("drinking, tick {tick}"));
        low = low.min(tank(&sim).m3);
        refetched |= fetching;
        idle = if fetching { 0 } else { idle + 1 };
        if idle > 600 && colony::ledger(sim.fauna()).water_drunk_m3 >= 3.0 * want - 1e-12 && cap - tank(&sim).m3 < load {
            break;
        }
    }
    let drunk = colony::ledger(sim.fauna()).water_drunk_m3;
    assert!(drunk >= 3.0 * want - 1e-12, "the three drank: {drunk}");
    assert!(low < full - want + 1e-9, "someone drank from the tank: its lowest {low}, full {full}");
    assert!(refetched, "it was fetched for again");
    assert!(cap - tank(&sim).m3 < load, "refilled: {:?}", tank(&sim));
    assert!(colony::state(sim.fauna()).reservations.0.is_empty(), "nothing reserved at the end");
    for &id in &ids[..3] {
        assert!(thirst(&sim, id) < 1e-3 * want, "colonist {id} slaked: {}", thirst(&sim, id));
    }
}

/// Wall the pond off: a ring of stone four cells (1 m) high on the ground round it.
fn wall_off_pond(sim: &mut Sim) {
    for y in TOP + 1..=TOP + 4 {
        for z in POND_Z.start - 1..=POND_Z.end {
            for x in POND_X.start - 1..=POND_X.end {
                let ring = x == POND_X.start - 1 || x == POND_X.end || z == POND_Z.start - 1 || z == POND_Z.end;
                if ring {
                    sim.world_mut().apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::StoneWall });
                }
            }
        }
    }
}

fn pond_m3(sim: &Sim) -> f64 {
    let v = sim.world().view();
    POND_Z.flat_map(|z| POND_X.map(move |x| (x, z))).map(|(x, z)| v.free_at(i64::from(x), TOP, z)).sum::<f64>() * V * V * V
}

/// **Water walled off is no water: the colonist weakens at `weak_days` and dies at `lethal_days`,
/// of desiccation, never drinking.** A 60 s day; the pond stands full behind a wall it cannot
/// cross. Its weakness begins within a percent of `weak_days` and its death within a percent of
/// `lethal_days` (both read back from the config), the pond keeps its water and nothing is drunk.
#[test]
fn with_its_water_walled_off_a_colonist_weakens_then_dies_of_thirst() {
    let day_s = 60.0;
    let mut sim = sim_of(world(false, day_off(day_s), true), knobs());
    wall_off_pond(&mut sim);
    let me = colonist(&mut sim, 12);
    let k = sim.fauna().config().settlement.thirst;
    let per_day = day_s / cubarium_voxel::DT;
    let (weak_t, lethal_t) = (k.weak_days * per_day, k.lethal_days * per_day);
    let pond0 = pond_m3(&sim);
    let (mut weak_at, mut died_at) = (None, None);
    for tick in 1..=(lethal_t * 1.1) as u64 {
        sim.step();
        match sim.fauna().animals().iter().find(|a| a.id == me) {
            Some(a) => {
                if weak_at.is_none() && cubarium_voxel_fauna::thirst::speed_factor(sim.fauna().config(), a) < 1.0 {
                    weak_at = Some(tick);
                }
            }
            None => {
                died_at = Some(tick);
                break;
            }
        }
    }
    let weak_at = weak_at.expect("it weakened") as f64;
    let died_at = died_at.expect("it died") as f64;
    assert!((weak_at - weak_t).abs() <= 0.01 * weak_t + 2.0, "weak at tick {weak_at}, weak_days at {weak_t}");
    assert!((died_at - lethal_t).abs() <= 0.01 * lethal_t + 2.0, "died at tick {died_at}, lethal_days at {lethal_t}");
    assert_eq!(sim.fauna().view().ledger.departed_founder(Founder::Colonist, Departure::Desiccation), 1, "of thirst");
    assert_eq!(colony::ledger(sim.fauna()).water_drunk_m3, 0.0, "it drank nothing through the wall");
    assert!((pond_m3(&sim) - pond0).abs() < 1e-9, "the pond kept its water: {} of {pond0}", pond_m3(&sim));
}

/// **With water in reach a colonist never weakens.** The same pond unwalled, the same 60 s day,
/// three lethal spans: it is never slowed, never `weak_days` short, alive at the end, and it drank
/// all but at most `drink_days` (and a quarter day of walking) of the need of the time.
#[test]
fn with_water_in_reach_a_colonist_never_weakens() {
    let day_s = 60.0;
    let mut sim = sim_of(world(false, day_off(day_s), true), knobs());
    let me = colonist(&mut sim, 12);
    let k = sim.fauna().config().settlement.thirst;
    let ticks = (3.0 * k.lethal_days * day_s / cubarium_voxel::DT) as u64;
    for tick in 0..ticks {
        sim.step();
        let a = sim.fauna().animals().iter().find(|a| a.id == me).unwrap_or_else(|| panic!("dead at tick {tick}"));
        assert_eq!(cubarium_voxel_fauna::thirst::speed_factor(sim.fauna().config(), a), 1.0, "slowed at tick {tick}");
        assert!(k.days(a.thirst_m3) < k.weak_days, "{} days short at tick {tick}", k.days(a.thirst_m3));
    }
    let days = ticks as f64 * cubarium_voxel::DT / day_s;
    let drunk = colony::ledger(sim.fauna()).water_drunk_m3;
    assert!(drunk >= (days - k.drink_days - 0.25) * k.drink_m3_per_day, "drank {drunk} over {days} days");
}

/// **Thirst kills before hunger** (the requirement: "faster than of hunger"), under the shipped
/// thirst and hunger knobs: a fed colonist with nothing to eat and nothing to drink dies of
/// desiccation within a percent of the shipped `lethal_days`, and not of starvation.
#[test]
fn with_neither_food_nor_water_thirst_kills_before_hunger() {
    let day = DayClock { mode: DayMode::Off, ..DayClock::default() };
    let mut k = SettlementConfig::default();
    k.latrine.max_hold_days = 1e9;
    k.latrine.urgent_after_s = 1e9;
    let mut sim = sim_of(world(false, day, false), k);
    let me = colonist(&mut sim, 12);
    let t = sim.fauna().config().settlement.thirst;
    assert!(t.on, "thirst ships on");
    let day_s = cubarium_voxel_fauna::thirst::day_s(&sim.world().view());
    let lethal_t = t.lethal_days * day_s / cubarium_voxel::DT;
    let mut died_at = None;
    for tick in 1..=(lethal_t * 1.05) as u64 {
        sim.step();
        if !sim.fauna().animals().iter().any(|a| a.id == me) {
            died_at = Some(tick as f64);
            break;
        }
    }
    let view = sim.fauna().view();
    let ledger = &view.ledger;
    assert_eq!(ledger.departed_founder(Founder::Colonist, Departure::Starved), 0, "not of hunger");
    let died_at = died_at.expect("it died of something by its lethal span");
    assert_eq!(ledger.departed_founder(Founder::Colonist, Departure::Desiccation), 1, "of thirst");
    assert!((died_at - lethal_t).abs() <= 0.01 * lethal_t + 2.0, "died at tick {died_at}, lethal at {lethal_t}");
}

/// The whole sim through its save: world, flora and fauna bytes, decoded and restarted.
fn reload(sim: &Sim) -> Sim {
    let (world, flora, fauna) = saved::decode(&sim.world().save(), &cubarium_voxel_flora::snapshot::encode(sim.flora()), &sim.fauna().save(), &[]).expect("the save loads");
    let mut back = Sim::new(world, flora, fauna, SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    back.set_mode(ScheduleMode::Static);
    back
}

/// The loaded sim is the saved one: the colony's state, each colonist's job, carry and thirst, the
/// tank's water and the world's whole water.
fn same(a: &Sim, b: &Sim, ids: &[u64]) {
    assert_eq!(colony::state(b.fauna()), colony::state(a.fauna()), "the colony's state");
    for &id in ids {
        assert_eq!(colony::colonist(b.fauna(), id), colony::colonist(a.fauna(), id), "colonist {id}");
        assert_eq!(thirst(b, id), thirst(a, id), "colonist {id}'s thirst");
    }
    assert_eq!(tank(b), tank(a), "the tank's water");
    assert!((whole(b) - whole(a)).abs() < 1e-15, "the world's water and the hands'");
}

/// **A save in the middle of a fetch and of a drink loads as it was and carries on.** Closed
/// budget. One colonist fetches, another is thirsty from the start; the sim is saved and loaded
/// (the full three-layer round trip) at the first tick the fetcher walks to the tank with water
/// in hand, and again at the first tick the thirsty one walks to its water. Each loaded copy is
/// the saved one (colony state, jobs, carries, reservations, thirst, the tank) and, run on, pours
/// the carried water into the tank (by that much, its reservation released) and slakes the
/// thirst, with the world's water plus the hands' as it was before the save and every book closed.
#[test]
fn a_save_mid_fetch_and_mid_drink_loads_as_it_was_and_carries_on() {
    let mut sim = sim_of(world(true, day_off(1e6), true), knobs());
    let fetcher = colonist(&mut sim, 12);
    let drinker = colonist(&mut sim, 14);
    let b = built_cistern(&mut sim, 8);
    let want = 0.5 * NEED;
    sim.fauna_mut().body_mut(drinker).thirst_m3 = want;
    let ids = [fetcher, drinker];
    let (mut mid_fetch, mut mid_drink) = (None, None);
    for _ in 0..8000 {
        sim.step();
        books_close(&sim, "before the save");
        let f = colony::colonist(sim.fauna(), fetcher).expect("alive");
        if mid_fetch.is_none() && f.1.kind == JobKind::Fetch && f.1.phase == Phase::Deliver && f.2.load.is_some() {
            mid_fetch = Some(reload(&sim));
            same(&sim, mid_fetch.as_ref().expect("it"), &ids);
        }
        let d = job(&sim, drinker);
        if mid_drink.is_none() && d.kind == JobKind::Drink && d.phase == Phase::Travel {
            mid_drink = Some(reload(&sim));
            same(&sim, mid_drink.as_ref().expect("it"), &ids);
        }
        if mid_fetch.is_some() && mid_drink.is_some() {
            break;
        }
    }
    let mut mid_fetch = mid_fetch.expect("a moment mid-fetch");
    let mut mid_drink = mid_drink.expect("a moment mid-drink");
    // Run on from mid-fetch: the water in hand reaches the tank.
    let carried = colony::colonist(mid_fetch.fauna(), fetcher).expect("alive").2.load.expect("water in hand").stock.m3();
    let (tank0, w0) = (tank(&mid_fetch).m3, whole(&mid_fetch));
    let (to0, drunk0) = { let l = colony::ledger(mid_fetch.fauna()); (l.water_to_world_m3, l.water_drunk_m3) };
    assert!(colony::state(mid_fetch.fauna()).reservations.inbound_cistern(b, None) >= carried - 1e-12, "its room is reserved after the load");
    let mut poured = false;
    for tick in 0..4000 {
        mid_fetch.step();
        books_close(&mid_fetch, &format!("mid-fetch load, tick {tick}"));
        assert!((whole(&mid_fetch) - w0).abs() <= 1e-12, "mid-fetch load, tick {tick}: the world's water and the hands'");
        if colony::colonist(mid_fetch.fauna(), fetcher).expect("alive").2.load.is_none() {
            poured = true;
            break;
        }
    }
    assert!(poured, "the carried water was poured");
    // The other colonist fetches too and may pour in the same span, and may drink at the tank:
    // the pours were at least the carried water, and all of them went into the tank, less what
    // was drunk meanwhile.
    let l = colony::ledger(mid_fetch.fauna());
    let poured_since = l.water_to_world_m3 - to0;
    assert!(poured_since >= carried - 1e-12, "poured {poured_since}, the carried {carried} among it");
    let rise = tank(&mid_fetch).m3 - tank0;
    let drunk = l.water_drunk_m3 - drunk0;
    assert!(rise <= poured_since + 1e-12 && rise >= poured_since - drunk - 1e-12, "the tank took the pours {poured_since}: rose {rise}, {drunk} drunk meanwhile");
    // Run on from mid-drink: the thirst is slaked.
    let w0 = whole(&mid_drink);
    let mut drank = false;
    for tick in 0..4000 {
        mid_drink.step();
        books_close(&mid_drink, &format!("mid-drink load, tick {tick}"));
        assert!((whole(&mid_drink) - w0).abs() <= 1e-12, "mid-drink load, tick {tick}: the world's water and the hands'");
        if colony::ledger(mid_drink.fauna()).water_drunk_m3 > 0.0 {
            drank = true;
            break;
        }
    }
    assert!(drank, "it drank after the load");
    assert!(thirst(&mid_drink, drinker) < 1e-3 * want, "slaked: {}", thirst(&mid_drink, drinker));
}

/// The building's game-voxel world (`reach_m` is four cells of it), as the size tests'.
const BV: f64 = 0.125;
const BW: u32 = 48;
const BDEPTH: u32 = 24;
const BX0: u32 = 4;
const BZ0: u32 = 6;
/// The shipped 3 x 3 inside four courses deep (CISTERN-3).
const BINNER: (u32, u32) = (3, 3);
const BCOURSES: u32 = 4;

/// Soil, three colonists east of the tank, the tank's blueprint placed and its stone granted;
/// thirst off. The sim, the colonists and the blueprint's cells.
fn tank_site(day: DayClock) -> (Sim, Vec<u64>, Vec<([u32; 3], Material)>) {
    let mut w = World::empty(VoxelConfig { width: BW, height: 20, depth: BDEPTH, voxel_m: BV, day, evaporation_m_per_s: 0.0, rain_m_per_s: 0.0, ..VoxelConfig::default() });
    for z in 0..BDEPTH {
        for x in 0..BW {
            for y in 1..=TOP {
                w.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    let mut k = knobs();
    k.thirst.on = false;
    k.cistern.inner_x = BINNER.0;
    k.cistern.inner_z = BINNER.1;
    k.cistern.depth = BCOURSES;
    k.dig.walls.stone.work_s_per_unit = 2.0;
    let mut sim = sim_of(w, k);
    colony::place_store(sim.fauna_mut(), [24.5 * BV, f64::from(TOP + 1) * BV, (f64::from(BZ0) + 0.5) * BV], BV, 1000.0).expect("a store");
    let ids: Vec<u64> = [26u32, 29, 32].iter().map(|&x| sim.spawn_colonist(At::Face { x, y: TOP, z: BZ0 + 1 }, 0.0).expect("a colonist")).collect();
    let bp = colony::blueprints::plan(sim.fauna().config(), BuildingKind::Cistern, [BX0, TOP, BZ0], &sim.world().view());
    let cells: Vec<([u32; 3], Material)> = bp.cells.iter().map(|c| (c.cell, c.material)).collect();
    let id = colony::blueprints::place(sim.fauna_mut(), bp).expect("placed");
    colony::blueprints::grant_supply(sim.fauna_mut(), id).expect("granted");
    (sim, ids, cells)
}

fn built(sim: &Sim, cells: &[([u32; 3], Material)]) -> usize {
    cells.iter().filter(|(c, m)| sim.world().view().material_at(i64::from(c[0]), c[1], c[2]) == *m).count()
}

fn complete(sim: &Sim) -> bool {
    colony::cisterns(sim.fauna(), &sim.world().view())[0].complete
}

/// **A tank left part-built when night falls is finished.** Day cycle on (a 4 min day, the run
/// starting at 17:00), three colonists. The night must find it part-built with a colonist asleep
/// (else the case did not happen); it must then be finished within three days, every cell stone.
#[test]
fn a_tank_left_part_built_at_nightfall_is_finished() {
    let day = DayClock { mode: DayMode::Cycle, length_min: 4.0, start_hour: 17.0, ..DayClock::default() };
    let (mut sim, ids, cells) = tank_site(day);
    let day_ticks = (4.0 * 60.0 * f64::from(TICK_HZ)) as u64;
    let mut slept_part_built = None;
    for _ in 0..3 * day_ticks {
        sim.step();
        if complete(&sim) {
            break;
        }
        if slept_part_built.is_none() && sim.fauna().animals().iter().any(|a| ids.contains(&a.id) && a.state == State::Asleep) {
            let n = built(&sim, &cells);
            if n > 0 {
                slept_part_built = Some(n);
            }
        }
    }
    let n = slept_part_built.expect("night found the tank part-built with a colonist asleep");
    assert!(n < cells.len(), "part-built when they slept: {n} of {}", cells.len());
    assert!(complete(&sim), "it was finished within three days: {} of {} cells", built(&sim, &cells), cells.len());
    assert_eq!(built(&sim, &cells), cells.len(), "every cell its material");
}

/// **Nobody is walled inside a finished tank.** No night (so no sleep is involved), the same
/// site. From the tick the tank is complete and for ten seconds after, no colonist stands inside
/// its walls (the inside's footprint, strictly, under the ground: its lid may be walked on).
#[test]
fn nobody_is_walled_inside_a_finished_tank() {
    let (mut sim, ids, cells) = tank_site(day_off(1e6));
    let (lo_x, hi_x) = (f64::from(BX0 + 1) * BV, f64::from(BX0 + 1 + BINNER.0) * BV);
    let (lo_z, hi_z) = (f64::from(BZ0 + 1) * BV, f64::from(BZ0 + 1 + BINNER.1) * BV);
    let mut done_at = None;
    for tick in 0..12_000u32 {
        sim.step();
        if done_at.is_none() && complete(&sim) {
            done_at = Some(tick);
        }
        let Some(d) = done_at else { continue };
        for a in sim.fauna().animals().iter().filter(|a| ids.contains(&a.id)) {
            let inside = a.pose.x > lo_x && a.pose.x < hi_x && a.pose.z > lo_z && a.pose.z < hi_z && a.pose.y_m < f64::from(TOP + 1) * BV - 1e-6;
            assert!(!inside, "colonist {} inside the finished tank at ({:.3}, {:.3}, {:.3}) m, {} ticks after it was done", a.id, a.pose.x, a.pose.y_m, a.pose.z, tick - d);
        }
        if tick > d + 10 * TICK_HZ {
            break;
        }
    }
    assert!(done_at.is_some(), "it was finished: {} of {} cells", built(&sim, &cells), cells.len());
}
