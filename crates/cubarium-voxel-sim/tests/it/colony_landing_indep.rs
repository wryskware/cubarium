//! LANDING-PROVISIONS-TESTS (independent of the implementer's `colony_landing.rs`): a landing's
//! provisions and the hungry colonist's food work, through the sim's public API.
//!
//! Expectations come from the requirement, with every number it uses set here:
//! - provisions for a party of `n` = `n × provisions_days × u`, with `u` = the colonist body's
//!   `maintenance_per_s × body_max × DayClock::day_s ÷ yield_by_food[Carrion]`, at most the
//!   store's free organic room; booked `landed_in` (never `granted_in`), so the books close;
//! - hungry with no food in reach: food work (hunt, butcher) is taken, hunger never refuses it,
//!   danger still does; non-food work (a real dig and a real build order) stays closed; a sated
//!   colonist takes it.
//!
//! The colonist's physiology is set to explicit values and every other lineage's to different
//! ones, and the day length is not two hours, so a provision sized from a fixed day or another
//! body shows.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel_colony::{self as colony, blueprints, BioFood, BuildingKind, DesignationKind, JobKind, LotKey, Refuse, SiteCell};
use cubarium_voxel_fauna::settlement::{BuildCost, BuildStock};
use cubarium_voxel_fauna::{Activity, ActiveWindow, BodySpec, Fauna, FaunaConfig, Food, Founder, Placed, Temperament};
use cubarium_voxel_flora::{Flora, FloraConfig, Site};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::staged::Residuals;
use cubarium_voxel_sim::{ScheduleMode, Sim, SimConfig};

const V: f64 = 0.25;
const TOP: u32 = 2;
const W: u32 = 32;
const D: u32 = 12;

// The colonist's upkeep rate and meat yield for the provision tests (not the shipped values);
// its `body_max` is read from the config (the validator ties it to the birth body).
const MAINT: f64 = 1e-4;
const MEAT_YIELD: f64 = 0.5;

fn world(day: DayClock) -> World {
    let mut world = World::empty(VoxelConfig { width: W, height: 8, depth: D, voxel_m: V, day, ..VoxelConfig::default() });
    for z in 0..D {
        for x in 0..W {
            for y in 1..=TOP {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    world
}

fn sim_of(day: DayClock, config: FaunaConfig) -> Sim {
    let mut flora = FloraConfig::default();
    flora.carrion_decomposition = 0.0;
    let mut sim = Sim::new(world(day), Flora::new(flora), Fauna::new(config), SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    sim.set_mode(ScheduleMode::Static);
    sim
}

fn ground(x: u32, z: u32) -> [f64; 3] {
    [(f64::from(x) + 0.5) * V, f64::from(TOP + 1) * V, (f64::from(z) + 0.5) * V]
}

/// The colonist's upkeep rate set to `MAINT` at a meat yield of `MEAT_YIELD`; every other
/// lineage burns seven times as fast per unit body and digests meat at 0.9, so a wrong body
/// shows.
fn provision_config(days: f64) -> FaunaConfig {
    let mut c = FaunaConfig::default();
    c.settlement.landing.provisions_days = days;
    for (k, p) in c.founders.iter_mut().enumerate() {
        if k == Founder::Colonist.index() {
            p.core.maintenance_per_s = MAINT;
            p.yield_by_food[Food::Carrion.index()] = MEAT_YIELD;
        } else {
            p.core.maintenance_per_s = 7.0 * MAINT;
            p.yield_by_food[Food::Carrion.index()] = 0.9;
        }
    }
    c
}

/// Meat for one colonist for one day of `day_s` seconds, from the rule: its upkeep over the day
/// at its meat yield. Checks that no other lineage's body gives the same number.
fn per_colonist_day(c: &FaunaConfig, day_s: f64) -> f64 {
    let body = c.founder(Founder::Colonist).core.body_max;
    let u = MAINT * body * day_s / MEAT_YIELD;
    for p in c.founders.iter().filter(|p| !std::ptr::eq(*p, c.founder(Founder::Colonist))) {
        let other = p.core.maintenance_per_s * p.core.body_max * day_s / p.yield_by_food[Food::Carrion.index()];
        assert!((other - u).abs() > 1e-6 * u, "fixture: another lineage's rate matches the colonist's");
    }
    u
}

fn meat(sim: &Sim, store: u64) -> f64 {
    colony::state(sim.fauna()).stores.get(store).and_then(|s| s.lot(LotKey::Bio(BioFood::Meat))).map_or(0.0, |h| h.stock.qty())
}

fn books_close(sim: &Sim) {
    let r = Residuals::of(sim.world(), sim.flora(), sim.fauna());
    assert!(r.colony.iter().all(|x| x.abs() < 1e-9), "colony residual {:?}", r.colony);
    let held = colony::holdings(sim.fauna(), sim.flora().config()).taken;
    let want = colony::ledger(sim.fauna()).expected();
    assert!(
        (held.organic - want.organic).abs() < 1e-9 && (held.mineral - want.mineral).abs() < 1e-9 && (held.energy - want.energy).abs() < 1e-6,
        "held {held:?} against the books {want:?}"
    );
}

/// **Requirement 2: sized from the clock's day and the colonist's own body, booked as a
/// landing import.** A 37-minute day (2220 s), 1.5 days, a party of 5: 1e-4 × body_max × 2220
/// ÷ 0.5 per colonist-day, × 1.5 × 5 organic of meat (a fixed 2-hour day gives 3.24× that;
/// another lineage's body something else). `granted_in` stays all zero, `landed_in` is what went
/// in, and the books close.
#[test]
fn provisions_follow_the_day_clock_and_the_colonists_body_and_book_as_landed() {
    let day = DayClock { mode: DayMode::Off, length_min: 37.0, ..Default::default() };
    let c = provision_config(1.5);
    let want = per_colonist_day(&c, 37.0 * 60.0) * 1.5 * 5.0;
    let mut sim = sim_of(day, c);
    let store = colony::place_store(sim.fauna_mut(), ground(6, 6), V, 1e6).unwrap();
    assert!(want > 0.0, "fixture: a positive need");
    let got = sim.provision_landing(store, 5).unwrap();
    assert!((got.organic - want).abs() < 1e-9 * want, "put in {} organic, want {want}", got.organic);
    assert!((meat(&sim, store) - want).abs() < 1e-9 * want, "the store's meat lot: {}", meat(&sim, store));
    let l = colony::ledger(sim.fauna());
    assert_eq!(l.landed_in, got, "booked as a landing import");
    assert_eq!((l.granted_in.organic, l.granted_in.mineral, l.granted_in.energy), (0.0, 0.0, 0.0), "nothing granted");
    books_close(&sim);
}

/// **Requirement 2: capped by the store's free room, once.** With 2.5 days of a 30-minute day
/// each colonist brings `e`; a store of 11.1 e. Landings of 1, 5, 5 put in e, 5 e, 5 e (11 e
/// held), the next the 0.1 e left, the next nothing: the store ends exactly full and
/// `landed_in` is what it holds. A cap on the whole capacity (not the free room) or none
/// overfills; a cap taken twice puts in less than the room.
#[test]
fn provisions_fill_only_the_stores_free_room() {
    let day = DayClock { mode: DayMode::Off, length_min: 30.0, ..Default::default() };
    let c = provision_config(2.5);
    let e = per_colonist_day(&c, 1800.0) * 2.5;
    let cap = 11.1 * e;
    let mut sim = sim_of(day, c);
    let store = colony::place_store(sim.fauna_mut(), ground(6, 6), V, cap).unwrap();
    for (party, want) in [(1, e), (5, 5.0 * e), (5, 5.0 * e), (5, 0.1 * e), (5, 0.0)] {
        let got = sim.provision_landing(store, party).unwrap();
        assert!((got.organic - want).abs() < 1e-9 * cap, "a landing of {party}: put in {}, want {want}", got.organic);
    }
    assert!((meat(&sim, store) - cap).abs() < 1e-9 * cap, "the store exactly full: {} of {cap}", meat(&sim, store));
    assert!((colony::ledger(sim.fauna()).landed_in.organic - cap).abs() < 1e-9 * cap);
    books_close(&sim);
}

// ------------------------------------------------------------------ the trap fix

/// Offer knobs: an empty store, no automatic scavenge, no sleep trips, every allowance named.
fn work_config(hunger_allow: f64) -> FaunaConfig {
    let mut c = FaunaConfig::default();
    let k = &mut c.settlement;
    k.landing.provisions_days = 0.0;
    k.wood_meat.scavenge_radius_m = 0.0;
    k.sleep.go_below = 0.0;
    k.trip_margin = 0.0;
    k.dig.crews = 1;
    let o = &mut k.orders;
    o.danger_allow = 0.25;
    o.danger_radius_m = 0.0;
    o.hunger_allow = hunger_allow;
    o.tired_allow = 1.0;
    c
}

/// A noon that lasts: a lineage made nocturnal with no window sleeps through the test.
fn noon() -> DayClock {
    DayClock { mode: DayMode::Cycle, length_min: 1e6, start_hour: 12.0, ..Default::default() }
}

/// A hungry colonist at (6, 6): reserve 0.3, stomach empty, its latch on; an empty store at
/// (3, 6), so no food is in reach.
fn hungry_scene(c: FaunaConfig) -> (Sim, u64) {
    let mut sim = sim_of(noon(), c);
    let me = sim.spawn_colonist_arriving(At::Face { x: 6, y: TOP, z: 6 }, 0.0, 0.3, 0.0).expect("a colonist");
    {
        let mut b = sim.fauna_mut().body_mut(me);
        b.temperament = Temperament::NEUTRAL;
        b.eating = true;
    }
    let store = colony::place_store(sim.fauna_mut(), ground(3, 6), V, 1e6).unwrap();
    assert_eq!(meat(&sim, store), 0.0, "fixture: no food stored");
    (sim, me)
}

fn job(sim: &Sim, id: u64) -> colony::Job {
    colony::colonist(sim.fauna(), id).expect("a colonist").1
}

fn hungry_still(sim: &Sim, id: u64) -> bool {
    sim.fauna().view().animal(id).is_some_and(|a| a.eating)
}

fn taken_within(sim: &mut Sim, me: u64, d: u64, ticks: u32) -> bool {
    for _ in 0..ticks {
        sim.step();
        if job(sim, me).designation == Some(d) {
            return true;
        }
    }
    false
}

/// A real dig order on the soil cell at (9, TOP, 6) and a real build order (a supplied
/// one-cell stone wall at (9, TOP + 1, 8)): their designation ids.
fn non_food_orders(sim: &mut Sim) -> Vec<u64> {
    let dig = colony::offer(sim.fauna_mut(), DesignationKind::Dig { cells: vec![[9, TOP, 6]] }, None, true).unwrap();
    let qty = 1.0;
    let need = Some((blueprints::lot_key(BuildCost { stock: BuildStock::Stone, qty }), qty));
    let wall = SiteCell { cell: [9, TOP + 1, 8], material: Material::StoneWall, need, stock: None, built: false, wear: 0.0, worn: false };
    let origin = [8, TOP, 8];
    let bp = blueprints::Blueprint { kind: BuildingKind::Shelter, origin, cells: vec![wall], at: ground(8, 8), dig: Vec::new() };
    let b = blueprints::place(sim.fauna_mut(), bp).unwrap();
    assert_eq!(blueprints::grant_supply(sim.fauna_mut(), b), Ok(1), "fixture: the wall supplied");
    let st = colony::state(sim.fauna());
    let builds: Vec<u64> = st.designations.list.iter().filter(|d| matches!(d.kind, DesignationKind::Build { blueprint } if blueprint == b)).map(|d| d.id).collect();
    assert_eq!(builds.len(), 1, "fixture: one build order (crews 1)");
    vec![dig, builds[0]]
}

/// **Requirement 4: non-food work stays closed to the hungry; a sated colonist takes it.**
/// Hunger allowance 1 (so no offer rule refuses for hunger): the hungry colonist with no food
/// in reach takes neither the dig nor the build over 40 ticks; a sated colonist arriving then
/// takes one of them. Rejects a trap fix that opens all work to the hungry, and one that also
/// closes it to the sated.
#[test]
fn a_hungry_colonist_takes_no_dig_or_build_but_a_sated_one_does() {
    let (mut sim, me) = hungry_scene(work_config(1.0));
    let orders = non_food_orders(&mut sim);
    for t in 0..40 {
        sim.step();
        let j = job(&sim, me);
        assert!(!j.designation.is_some_and(|d| orders.contains(&d)), "tick {t}: a hungry colonist took non-food work: {j:?}");
    }
    assert!(hungry_still(&sim, me), "fixture: still hungry at the end");
    let sated = sim.spawn_colonist(At::Face { x: 12, y: TOP, z: 6 }, 0.0).expect("a sated colonist");
    sim.fauna_mut().body_mut(sated).temperament = Temperament::NEUTRAL;
    let mut took = None;
    for _ in 0..30 {
        sim.step();
        if let Some(d) = job(&sim, sated).designation.filter(|d| orders.contains(d)) {
            took = Some(d);
            break;
        }
    }
    assert!(took.is_some(), "a sated colonist takes the dig or the build: {:?}", job(&sim, sated));
}

/// **Requirement 4: hungry with no food, it takes the butcher order, not the dig beside it.**
/// Hunger allowance 0: hunger would refuse any work, so taking the butcher shows hunger does
/// not weigh against food work, and the dig (nearer) staying untaken shows the choice is food.
/// Rejects the old trap (idle while a butcher order is open) and a hunger weigh on food work.
#[test]
fn a_hungry_colonist_with_no_food_takes_the_butcher_order_over_a_nearer_dig() {
    let (mut sim, me) = hungry_scene(work_config(0.0));
    let dig = colony::offer(sim.fauna_mut(), DesignationKind::Dig { cells: vec![[8, TOP, 6]] }, None, true).unwrap();
    let site = Site { x: 14, y: TOP, z: 6 };
    let v = sim.world().config().voxel_m;
    let remains = sim.fauna_mut().lay_remains(site, Founder::Browser, 50.0, 0.0, v).expect("a body is laid");
    let butcher = colony::offer(sim.fauna_mut(), DesignationKind::Butcher { remains, site }, None, true).unwrap();
    let mut took = false;
    for t in 0..30 {
        sim.step();
        let j = job(&sim, me);
        assert_ne!(j.designation, Some(dig), "tick {t}: took the dig while hungry");
        if j.designation == Some(butcher) {
            assert_eq!(j.kind, JobKind::Butcher);
            took = true;
            break;
        }
    }
    assert!(took, "the hungry colonist takes the butcher order: {:?}", job(&sim, me));
}

/// The pack predator lineage asleep all day, with colonists on its prey list or not.
fn sleeping_hound(c: &mut FaunaConfig, hunts_colonists: bool) {
    let p = &mut c.founders[Founder::Chorister.index()];
    p.opportunist = false;
    p.active = Activity::Nocturnal;
    p.active_window = ActiveWindow { before_rise_h: 0.0, after_set_h: 0.0 };
    p.hunter.as_mut().expect("fixture: the pack predator has a hunter table").prey[Founder::Colonist.index()] = hunts_colonists;
}

fn hunt_scene(hunts_colonists: bool) -> (Sim, u64, u64) {
    let mut c = work_config(0.0);
    // Keep the quarry within the hunter's physical ability in this fixture.
    c.settlement.wood_meat.strike.power = 0.5;
    sleeping_hound(&mut c, hunts_colonists);
    let (mut sim, me) = hungry_scene(c);
    let hound = match sim.edit(|e| e.place_animal(Founder::Chorister, At::Face { x: 16, y: TOP, z: 6 }, BodySpec { fullness: Some(1.0), ..BodySpec::default() })) {
        Ok(Placed::Body { id, .. }) => id,
        other => panic!("fixture: the pack predator: {other:?}"),
    };
    let d = colony::offer(sim.fauna_mut(), DesignationKind::Hunt { animal: hound }, None, true).unwrap();
    (sim, me, d)
}

/// **Requirement 4: danger still refuses food work for the hungry.** Hunger allowance 0 and
/// danger allowance 0.25 at normal dots. A hunt on a sleeping pack predator whose lineage hunts
/// colonists (danger 1) is refused for danger and never taken; the same scene with colonists
/// off its prey list (no danger) is taken, so the refusal is the danger, not the hunger.
/// Rejects a hunger re-weigh that drops the danger burden with it.
#[test]
fn a_hungry_colonist_still_refuses_a_hunt_on_a_predator_of_colonists() {
    let (mut sim, me, d) = hunt_scene(true);
    for t in 0..30 {
        sim.step();
        assert_ne!(job(&sim, me).designation, Some(d), "tick {t}: a hungry colonist took a hunt on a predator of colonists");
    }
    let refusals: Vec<(u64, Refuse)> = colony::state(sim.fauna()).designations.get(d).expect("the hunt").refusals.iter().map(|r| (r.by, r.why)).collect();
    assert!(refusals.contains(&(me, Refuse::Danger)), "refused for danger: {refusals:?}");
    assert!(!refusals.iter().any(|r| r.1 == Refuse::Hunger), "never refused for hunger: {refusals:?}");
    assert!(hungry_still(&sim, me), "fixture: still hungry");

    let (mut sim, me, d) = hunt_scene(false);
    assert!(taken_within(&mut sim, me, d, 30), "control: the same hunt with no danger is taken: {:?}", job(&sim, me));
    assert_eq!(job(&sim, me).kind, JobKind::Hunt);
}
