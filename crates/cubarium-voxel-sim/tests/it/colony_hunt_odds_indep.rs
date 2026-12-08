//! HUNT-ODDS-TESTS: the independent pass for colonists weighing a hunt's odds against their
//! safety (`crates/cubarium-voxel-colony/src/quarry.rs`, `offer.rs`; Wrysk, 2026-10-25: "a strong
//! weapon tips those odds, so it doesnt ahve to make them more bold, it just changes the calculus
//! ... danger falls when multiple go. for the same mechanism ... not something hard coded").
//!
//! Expectations are hand-worked from the strike machine's quantities as the requirement and the
//! design note state them, with every knob a check depends on set here:
//! - a landed hit wounds `power × (S_hunter / S_quarry) × (1 − armour)`; the kill takes
//!   `⌈room / damage⌉` landed hits; with no dodge and no shield every strike lands;
//! - the party throws its strikes together, so the fight lasts `strikes × cycle / n`;
//! - each striker aimed at the colonists strikes once a cycle, its strikes shared among the
//!   party; a blow is capped at the colonist's room (1 here), so a blow far over 1 counts 1;
//! - danger = risk per kill = `risk / odds`, at most 1; the offer allowance at normal dots is
//!   `danger_allow` (bold 0), and over it the order is refused for danger (equal is taken).
//!
//! The scene tests pick each blow far over the colonist's room, so the danger depends only on
//! counts of blows (never on a lineage's tuned size), and they put every threshold well clear of
//! the hand-worked dangers. The quarry and its kin sleep (noon, nocturnal, no window).

use colony::{DesignationKind, Refuse, Status};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony as colony;
use colony::quarry::{estimate, hunter_of, Blow, Fight, Hunter, Quarry, Stand};
use cubarium_voxel_fauna::{Activity, ActiveWindow, Animal, BodySpec, Fauna, FaunaConfig, Founder, Placed, SettlementConfig, Temperament};
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::{ScheduleMode, Sim, SimConfig};

const V: f64 = 0.25;
const DEPTH: u32 = 12;
const TOP: u32 = 2;
const Z: u32 = 6;
const LEVELS: u8 = 5;
const NORMAL: u8 = 3;
/// The pack predator, by its code identifier.
const HOUND: Founder = Founder::Chorister;
const GRAZER: Founder = Founder::Browser;
/// Facing +x (heading is `(sin, cos)` in `(x, z)`).
const EAST: f64 = std::f64::consts::FRAC_PI_2;
const WEST: f64 = -std::f64::consts::FRAC_PI_2;

/// What a fight scene sets.
#[derive(Clone, Copy)]
struct Knobs {
    width: u32,
    /// The colonist strike (its weapon): power and its three phases' sum, seconds.
    power: f64,
    cycle_c: f64,
    /// The hound's strike at colonists: its cycle, seconds (power far over a colonist's room).
    cycle_h: f64,
    danger_allow: f64,
    danger_radius_m: f64,
    kin_radius_m: f64,
}

/// Three equal phases summing to `cycle` (the strike machine's windup + thrust + recovery).
fn phases(cycle: f64) -> (f64, f64, f64) {
    (cycle / 3.0, cycle / 3.0, cycle / 3.0)
}

fn settlement(k: Knobs) -> SettlementConfig {
    let mut s = SettlementConfig::default();
    s.trip_margin = 0.0;
    s.sleep.go_below = 0.0;
    let o = &mut s.orders;
    o.levels = LEVELS;
    o.normal = NORMAL;
    o.allow_per_dot = 0.5;
    o.danger_allow = k.danger_allow;
    o.hunger_allow = 1.0;
    o.tired_allow = 1.0;
    o.danger_radius_m = k.danger_radius_m;
    let wm = &mut s.wood_meat;
    (wm.strike.windup_s, wm.strike.lunge_s, wm.strike.recovery_s) = phases(k.cycle_c);
    wm.strike.power = k.power;
    wm.hunt_give_up_s = 300.0;
    wm.hunt_kin_radius_m = k.kin_radius_m;
    s
}

/// A flat dry ring held at noon. Colonists never dodge and wear no armour; the hound sleeps,
/// never dodges, has no armour, no shield, no counter and no kick, and strikes colonists with a
/// blow of 100 every `cycle_h`; the grazer sleeps and hunts nothing.
fn scene(k: Knobs, edit: impl FnOnce(&mut FaunaConfig)) -> Sim {
    let day = cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Cycle, length_min: 1e6, start_hour: 12.0, ..Default::default() };
    let mut world = World::empty(VoxelConfig { width: k.width, height: 8, depth: DEPTH, voxel_m: V, day, ..VoxelConfig::default() });
    for z in 0..DEPTH {
        for x in 0..k.width {
            for y in 1..=TOP {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    let mut config = FaunaConfig { settlement: settlement(k), ..FaunaConfig::default() };
    {
        let c = &mut config.founders[Founder::Colonist.index()];
        c.agility = 0.0;
        c.armour = 0.0;
    }
    for f in [HOUND, GRAZER, Founder::Blind, Founder::Bellwing] {
        let p = &mut config.founders[f.index()];
        p.active = Activity::Nocturnal;
        p.active_window = ActiveWindow { before_rise_h: 0.0, after_set_h: 0.0 };
        p.opportunist = false;
    }
    {
        let p = &mut config.founders[HOUND.index()];
        p.agility = 0.0;
        p.armour = 0.0;
        p.hunker.enabled = false;
        p.counter = None;
        p.kick = None;
        let h = p.hunter.as_mut().expect("fixture: the hound hunts");
        h.prey[Founder::Colonist.index()] = true;
        h.strike_power = 100.0;
        (h.windup_s, h.lunge_s, h.recovery_s) = phases(k.cycle_h);
    }
    config.founders[GRAZER.index()].hunter = None;
    edit(&mut config);
    let mut sim = Sim::new(world, Flora::new(FloraConfig::default()), Fauna::new(config), SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    sim.set_mode(ScheduleMode::Static);
    colony::place_store(sim.fauna_mut(), ground(3), V, 1e6).expect("a store");
    sim
}

fn ground(x: u32) -> [f64; 3] {
    [(f64::from(x) + 0.5) * V, f64::from(TOP + 1) * V, (f64::from(Z) + 0.5) * V]
}

fn colonist(sim: &mut Sim, x: u32, heading: f64) -> u64 {
    let id = sim.spawn_colonist(At::Face { x, y: TOP, z: Z }, heading).expect("a colonist");
    sim.fauna_mut().body_mut(id).temperament = Temperament::NEUTRAL;
    id
}

fn animal(sim: &mut Sim, founder: Founder, x: u32) -> u64 {
    match sim.edit(|e| e.place_animal(founder, At::Face { x, y: TOP, z: Z }, BodySpec { fullness: Some(1.0), ..BodySpec::default() })) {
        Ok(Placed::Body { id, .. }) => id,
        other => panic!("fixture: {founder:?}: {other:?}"),
    }
}

fn body(sim: &Sim, id: u64) -> Animal {
    *sim.fauna().view().animal(id).expect("the body")
}

fn steps(sim: &mut Sim, n: u32) {
    for _ in 0..n {
        sim.step();
    }
}

fn step_until(sim: &mut Sim, max: u32, mut done: impl FnMut(&Sim) -> bool) -> bool {
    for _ in 0..max {
        if done(sim) {
            return true;
        }
        sim.step();
    }
    done(sim)
}

/// Whether colonist `me` holds a known track of body `id` now.
fn senses(sim: &Sim, me: u64, id: u64) -> bool {
    sim.fauna().percept(me).is_some_and(|p| p.tracks().iter().any(|t| t.known && t.id == id))
}

fn fear(sim: &Sim, id: u64) -> f64 {
    colony::colonist(sim.fauna(), id).expect("a colonist").3.fear
}

fn hunt(sim: &mut Sim, animal: u64, dots: u8) -> u64 {
    let d = colony::jobs::hunt::designate(sim.fauna_mut(), animal).expect("a hunt order");
    colony::set_priority(sim.fauna_mut(), d, dots).expect("its dots");
    d
}

fn status(sim: &Sim, d: u64) -> Status {
    colony::state(sim.fauna()).designations.get(d).expect("the order").status
}

fn refusals(sim: &Sim, d: u64) -> Vec<(u64, Refuse)> {
    colony::state(sim.fauna()).designations.get(d).expect("the order").refusals.iter().map(|r| (r.by, r.why)).collect()
}

fn rests(sim: &Sim, id: u64) -> bool {
    sim.fauna().view().animal(id).is_some_and(|a| a.rest.is_some())
}

// ---------------------------------------------------------------------------------------------
// The estimate, from documented inputs.

fn unit_hunter(damage: f64, cycle_s: f64) -> Hunter {
    Hunter { stand: Stand { size: 1.0, room: 1.0, armour: 0.0, dodge: 0.0 }, blow: Blow { damage, cycle_s } }
}

fn fight(party: Vec<Hunter>, quarry: Quarry, give_up_s: f64) -> Fight {
    Fight { party, quarry, kin: Vec::new(), give_up_s }
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

/// **A stronger weapon (more power, or a faster strike) lowers the danger; bold never enters.**
/// Equal sizes, nothing dodges; the quarry strikes 0.1 every 2 s. Bare hands, 0.25 every 2 s:
/// 4 hits, 8 s, 4 of its strikes, risk 0.4. Power 0.5: 2 hits, 4 s, risk 0.2. The same 0.25 every
/// 1 s: 4 hits in 4 s, risk 0.2. Odds 1 throughout (300 s to spare), so danger = risk. And a
/// colonist's own hunter (body and weapon) is the same whatever its bold score: the odds are
/// the weapon's and the body's, never the temperament's.
/// Catches: a weapon that changes nothing, a cycle the fight ignores, bold read into the odds.
#[test]
fn a_stronger_or_faster_weapon_lowers_danger_and_bold_is_not_in_the_odds() {
    let q = Quarry { stand: Stand { size: 1.0, room: 1.0, armour: 0.0, dodge: 0.0 }, strike: Some(Blow { damage: 0.1, cycle_s: 2.0 }), ..Quarry::default() };
    let bare = estimate(&fight(vec![unit_hunter(0.25, 2.0)], q, 300.0));
    let strong = estimate(&fight(vec![unit_hunter(0.5, 2.0)], q, 300.0));
    let fast = estimate(&fight(vec![unit_hunter(0.25, 1.0)], q, 300.0));
    assert_eq!((bare.hits, strong.hits, fast.hits), (4, 2, 4), "hits to kill");
    assert!(close(bare.odds, 1.0) && close(strong.odds, 1.0) && close(fast.odds, 1.0));
    assert!(close(bare.danger, 0.4), "bare hands: 4 blows of 0.1: {bare:?}");
    assert!(close(strong.danger, 0.2), "twice the power, half the fight: {strong:?}");
    assert!(close(fast.danger, 0.2), "twice the pace, half the fight: {fast:?}");

    let mut sim = scene(Knobs { width: 32, power: 0.5, cycle_c: 2.65, cycle_h: 3.0, danger_allow: 0.5, danger_radius_m: 0.0, kin_radius_m: 10.0 }, |_| {});
    let me = colonist(&mut sim, 6, EAST);
    let config = sim.fauna().config().clone();
    let mut shy = body(&sim, me);
    let mut bold = shy;
    shy.temperament = Temperament { bold: -1.0, ..Temperament::NEUTRAL };
    bold.temperament = Temperament { bold: 1.0, ..Temperament::NEUTRAL };
    assert_eq!(hunter_of(&config, &shy), hunter_of(&config, &bold), "bold changes the allowance, never the fight");
}

/// **The odds are the chance of the kill before the give-up, and the danger is the risk per
/// kill.** Power 0.5 on equal sizes: 2 hits; the quarry dodges half; strikes every 2 s, given up
/// at 6 s: 3 strikes, P(≥ 2 of 3 at ½) = ½. The fight runs to the give-up (2 / ½ × 2 = 8 s > 6),
/// 3 of the quarry's 0.1 blows: risk 0.3, danger 0.3 / 0.5 = 0.6. Given up at 2 s, one strike
/// can never land 2 hits: odds 0, and the risk it still runs is all danger. A quarry with no
/// strike, counter or kick is no danger however long the fight.
/// Catches: danger = risk (odds ignored), odds that ignore the give-up, a harmless quarry given
/// danger.
#[test]
fn the_danger_is_risk_over_the_odds_of_a_kill_in_time() {
    let q = Quarry { stand: Stand { size: 1.0, room: 1.0, armour: 0.0, dodge: 0.5 }, strike: Some(Blow { damage: 0.1, cycle_s: 2.0 }), ..Quarry::default() };
    let some = estimate(&fight(vec![unit_hunter(0.5, 2.0)], q, 6.0));
    assert_eq!(some.hits, 2);
    assert!(close(some.odds, 0.5), "P(≥2 of 3 at ½): {some:?}");
    assert!(close(some.risk, 0.3), "6 s of its 2 s strikes at 0.1: {some:?}");
    assert!(close(some.danger, 0.6), "risk per kill: {some:?}");
    let none = estimate(&fight(vec![unit_hunter(0.5, 2.0)], q, 2.0));
    assert_eq!(none.odds, 0.0, "one strike cannot land two hits: {none:?}");
    assert!(none.risk > 0.0 && none.danger == 1.0, "{none:?}");
    let harmless = Quarry { strike: None, ..q };
    let slow = estimate(&fight(vec![unit_hunter(0.01, 2.0)], harmless, 300.0));
    assert_eq!((slow.risk, slow.danger), (0.0, 0.0), "nothing to hurt it: {slow:?}");
}

// ---------------------------------------------------------------------------------------------
// The offer rule through the sim.

/// **A second colonist on the same fight lowers each one's danger; one on another hunt does
/// not.** Two sleeping hounds 1.5 m apart (one fight: kin radius 5 m). Colonist A takes the hunt
/// on hound 1 at top dots; colonist B, sensing both, then weighs a normal hunt on hound 2.
/// Weapon: a one-hit kill every 3 s; each hound strikes every 4 s. B alone: 3 s of fight, 2
/// strikers × ¾ strike = 1.5 blows → danger 1 > 0.5, refused. B beside A: 1.5 s, each striker's
/// ⅜ strike shared by 2: 0.375 ≤ 0.5, taken. The control arm differs only in A's hunt being on a
/// grazer 12 m from the hounds: B is alone in its fight and refuses.
/// Catches: companions that change nothing; a group term counting any colonist on any hunt.
#[test]
fn a_second_hunter_on_the_same_fight_lowers_danger_but_one_on_another_hunt_does_not() {
    let k = Knobs { width: 160, power: 1e3, cycle_c: 3.0, cycle_h: 4.0, danger_allow: 0.5, danger_radius_m: 0.0, kin_radius_m: 5.0 };
    for a_on_hound in [true, false] {
        let mut sim = scene(k, |_| {});
        let hound1 = animal(&mut sim, HOUND, 100);
        let hound2 = animal(&mut sim, HOUND, 106);
        let grazer = animal(&mut sim, GRAZER, 52);
        let a = colonist(&mut sim, 10, EAST);
        let first = hunt(&mut sim, if a_on_hound { hound1 } else { grazer }, LEVELS);
        assert!(step_until(&mut sim, 10, |s| status(s, first) == Status::Claimed(a)), "fixture: A takes its top-dots hunt: {:?}", refusals(&sim, first));
        let b = colonist(&mut sim, 84, EAST);
        let sensed = step_until(&mut sim, 60, |s| senses(s, b, hound1) && senses(s, b, hound2));
        assert!(sensed, "fixture: B senses both hounds");
        assert!(rests(&sim, hound1) && rests(&sim, hound2), "fixture: the hounds sleep");
        assert_eq!(status(&sim, first), Status::Claimed(a), "fixture: A still on its hunt when B weighs");
        let second = hunt(&mut sim, hound2, NORMAL);
        steps(&mut sim, 3);
        assert_eq!(fear(&sim, b), 0.0, "fixture: B is unafraid");
        if a_on_hound {
            assert_eq!(status(&sim, second), Status::Claimed(b), "beside A on the same fight, B's danger 0.375 is within 0.5: {:?}", refusals(&sim, second));
        } else {
            assert_eq!(refusals(&sim, second), vec![(b, Refuse::Danger)], "A on an unrelated hunt leaves B alone in its fight (danger 1)");
            assert_eq!(status(&sim, second), Status::Open);
        }
    }
}

/// **The quarry is weighed once, by its fight; other threats near the work still count.**
/// Danger radius 8 m. A lone colonist senses a sleeping hound 5 m ahead and weighs a normal hunt
/// on it: one-hit kill every 1 s, its strike every 10 s: danger 0.1 ≤ 0.5, taken (counted again
/// as a threat at the work, its nearness ≈ 1 would refuse it). With a second hound 2.5 m beyond
/// the quarry and the kin radius 1 m, that hound is not in the fight but is a sensed threat at
/// nearness ≈ 1 − 2.5 / 8 ≈ 0.69 > 0.5: refused for danger.
/// Catches: the quarry counted twice; a hunt that drops every other threat near its work.
#[test]
fn the_quarry_counts_once_by_its_fight_and_other_threats_near_the_work_still_count() {
    let k = Knobs { width: 96, power: 1e3, cycle_c: 1.0, cycle_h: 10.0, danger_allow: 0.5, danger_radius_m: 8.0, kin_radius_m: 1.0 };
    for second_hound in [false, true] {
        let mut sim = scene(k, |_| {});
        let me = colonist(&mut sim, 20, EAST);
        let quarry = animal(&mut sim, HOUND, 40);
        let other = second_hound.then(|| animal(&mut sim, HOUND, 50));
        let sensed = step_until(&mut sim, 60, |s| senses(s, me, quarry) && other.is_none_or(|o| senses(s, me, o)));
        assert!(sensed, "fixture: the colonist senses every hound (second: {second_hound})");
        assert!(rests(&sim, quarry), "fixture: the quarry sleeps");
        let h = hunt(&mut sim, quarry, NORMAL);
        steps(&mut sim, 3);
        assert_eq!(fear(&sim, me), 0.0, "fixture: unafraid");
        if second_hound {
            assert_eq!(refusals(&sim, h), vec![(me, Refuse::Danger)], "a threat near the work outside the fight still weighs");
            assert_eq!(status(&sim, h), Status::Open);
        } else {
            assert_eq!(status(&sim, h), Status::Claimed(me), "a quarry weighed by its fight (0.1) is not a threat at the work too: {:?}", refusals(&sim, h));
        }
    }
}

/// **A quarry it cannot sense is an unhurt adult, not its hidden wound.** The hound sleeps 12 m
/// behind the colonist (unsensed), truly half-wounded. The weapon lands 0.6 on an adult hound
/// (power set from the strike machine's sizes) every 1 s; the hound strikes every 5 s. Read as
/// unhurt: 2 hits, 2 s, 0.4 blows → danger 0.4; read from the truth it would be 1 hit, 0.2. At an
/// allowance of 0.3 it is refused; at 0.45 (the control) taken.
/// Catches: the estimate reading a body's hidden wound; an unsensed quarry given danger 1.
#[test]
fn an_unsensed_quarry_is_weighed_as_an_unhurt_adult() {
    for (allow, taken) in [(0.3, false), (0.45, true)] {
        let k = Knobs { width: 128, power: 0.0, cycle_c: 1.0, cycle_h: 5.0, danger_allow: allow, danger_radius_m: 0.0, kin_radius_m: 10.0 };
        let mut sim = scene(k, |_| {});
        let me = colonist(&mut sim, 6, WEST);
        let hound = animal(&mut sim, HOUND, 54);
        let config = sim.fauna().config().clone();
        let (col, hd) = (config.founder(Founder::Colonist), config.founder(HOUND));
        let power = 0.6 * hd.size(hd.core.body_max) / col.size(body(&sim, me).body);
        sim.fauna_mut().config_mut().settlement.wood_meat.strike.power = power;
        sim.fauna_mut().body_mut(hound).wound = 0.5;
        steps(&mut sim, 10);
        assert!(!senses(&sim, me, hound), "fixture: the hound is out of sense");
        assert!(rests(&sim, hound), "fixture: the hound sleeps");
        let h = hunt(&mut sim, hound, NORMAL);
        steps(&mut sim, 3);
        assert_eq!(fear(&sim, me), 0.0);
        if taken {
            assert_eq!(status(&sim, h), Status::Claimed(me), "danger 0.4 within 0.45: {:?}", refusals(&sim, h));
        } else {
            assert_eq!(refusals(&sim, h), vec![(me, Refuse::Danger)], "danger 0.4 over 0.3: the hidden wound (0.2) is not read");
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Can a colonist hunt this: one rule for the rack and the summon readiness.

/// The spec, written out: not a colonist, not a flyer, body ≥ share × the colonist's adult body;
/// readiness additionally drops a lineage that hunts colonists, and (READY-ODDS) a body a
/// newcomer would refuse alone. In the test below every body the first two terms keep is one a
/// newcomer takes (asserted), so that last term never decides there: it has its own
/// hand-worked tests in `summon_ready_odds_indep.rs`.
fn spec(config: &FaunaConfig, a: &Animal, readiness: bool) -> bool {
    let Some(f) = a.founder else { return false };
    let least = config.settlement.landing.ready.prey_min_body_share * config.founder(Founder::Colonist).core.body_max;
    // The fauna's own predation relation (not under test here).
    let hunts_colonists = config.founder(f).active_hunter().is_some_and(|h| h.hunts(Founder::Colonist));
    f != Founder::Colonist && config.founder(f).flight.is_none() && a.body >= least && !(readiness && hunts_colonists)
}

/// **`can_hunt` and readiness's `huntable` follow the stated rule for every lineage**, at a body
/// exactly at the share's least (taken) and just under it (not), with a second predation
/// relation (the grazer made a hunter of colonists, the hound not). The hound's strike (the
/// grazer's, flipped) is 0, so some hunter dropped is one a newcomer would take alone
/// (asserted): only the predation relation drops it. Catches: a size test off by its boundary, a flyer let through,
/// readiness's set changing for a lineage that does not hunt colonists, or `can_hunt` dropping
/// colonist hunters (that is readiness's alone).
#[test]
fn can_hunt_and_readiness_huntable_follow_the_rule_for_every_lineage() {
    let k = Knobs { width: 32, power: 0.5, cycle_c: 2.65, cycle_h: 3.0, danger_allow: 0.5, danger_radius_m: 0.0, kin_radius_m: 10.0 };
    for flipped in [false, true] {
        let mut sim = scene(k, |c| {
            c.settlement.landing.ready.prey_min_body_share = 0.1;
            // A harmless hound strike (the grazer's too, when flipped): the hunter it drops is
            // dropped by the predation relation, not by the newcomer term.
            c.founders[HOUND.index()].hunter.as_mut().expect("the hound hunts").strike_power = 0.0;
            if flipped {
                let h = c.founders[HOUND.index()].hunter.expect("the hound hunts");
                c.founders[HOUND.index()].hunter.as_mut().unwrap().prey[Founder::Colonist.index()] = false;
                c.founders[GRAZER.index()].hunter = Some(h);
            }
        });
        let g = animal(&mut sim, GRAZER, 10);
        let template = body(&sim, g);
        let config = sim.fauna().config().clone();
        let least = 0.1 * config.founder(Founder::Colonist).core.body_max;
        let mut seen_hunter_dropped = false;
        for &f in Founder::ALL.iter() {
            for b in [least, least * (1.0 - 1e-9), least * 4.0] {
                let a = Animal { founder: Some(f), body: b, ..template };
                let takes = colony::quarry::newcomer_takes(&config, &a);
                if spec(&config, &a, true) {
                    let o = colony::quarry::newcomer_odds(&config, f, b);
                    assert!(takes, "fixture: a newcomer takes {f:?} body {b} alone: {o:?}");
                }
                assert_eq!(colony::quarry::can_hunt(&config, &a), spec(&config, &a, false), "can_hunt {f:?} body {b} (flipped {flipped})");
                assert_eq!(colony::readiness::huntable(&config, &a), spec(&config, &a, true), "huntable {f:?} body {b} (flipped {flipped})");
                seen_hunter_dropped |= spec(&config, &a, false) && !spec(&config, &a, true) && takes;
            }
        }
        assert!(seen_hunter_dropped, "fixture: some lineage hunts colonists, is big enough, and a newcomer would take it");
    }
}

/// **The rack offers only what `can_hunt` allows.** A built rack, an empty store, a free
/// colonist. Scene 1, share 0: a sleeping bellwing (a flyer) nearest, a grazer further: the
/// rack hunts the grazer and never the bellwing. Scene 2, share between a littershredder's body
/// and the grazer's: the shredder nearest is never hunted, the grazer is. Both are harmless, so
/// the offer rule would take either first if the rack ranked it.
/// Catches: the rack ranking flyers or too-small bodies (disagreeing with `can_hunt`).
#[test]
fn the_rack_never_offers_a_flyer_or_a_body_below_the_share() {
    let k = Knobs { width: 48, power: 0.5, cycle_c: 2.65, cycle_h: 3.0, danger_allow: 0.5, danger_radius_m: 0.0, kin_radius_m: 10.0 };
    for (skip, share_between) in [(Founder::Bellwing, false), (Founder::Blind, true)] {
        let mut sim = scene(k, |c| {
            c.settlement.trip_margin = 0.0;
            c.settlement.stations.rack_keep_days = 1.0;
            c.settlement.stations.posts_per_level = 1;
            c.settlement.stations.rack_cells = 1;
            c.settlement.landing.ready.prey_min_body_share = 0.0;
        });
        let me = colonist(&mut sim, 8, EAST);
        colony::place_building(sim.fauna_mut(), colony::BuildingKind::HuntersRack, [5, TOP, Z], Vec::new(), 0.0).expect("a rack");
        let near = animal(&mut sim, skip, 12);
        let grazer = animal(&mut sim, GRAZER, 24);
        if share_between {
            let (small, big) = (body(&sim, near).body, body(&sim, grazer).body);
            assert!(small < big, "fixture: the shredder is smaller than the grazer ({small} vs {big})");
            let colonist_adult = sim.fauna().config().founder(Founder::Colonist).core.body_max;
            sim.fauna_mut().config_mut().settlement.landing.ready.prey_min_body_share = (small + big) / 2.0 / colonist_adult;
        }
        let on = |s: &Sim, animal: u64| colony::state(s.fauna()).designations.list.iter().any(|d| d.kind == DesignationKind::Hunt { animal });
        let hunted = step_until(&mut sim, 600, |s| {
            assert!(!on(s, near), "no hunt on the {skip:?}");
            on(s, grazer)
        });
        assert!(hunted, "the rack hunts the grazer (holder {me}); stations {:?}", colony::state(sim.fauna()).stations.0);
    }
}
