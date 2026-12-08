//! READY-ODDS-TESTS (independent pass on 8bee2254): the summon readiness counts as prey only a
//! body a newcomer would hunt alone (Wrysk, 2026-10-24: the meat comes from hunting;
//! `design/hunt-odds-2026-10-25.md` "Can a colonist hunt this"). The rule as given: on top of
//! `can_hunt` and "not a lineage that hunts colonists", the fight estimate for one grown, unhurt,
//! full-condition colonist with the settlement's strike, against the body at its own size taken
//! unhurt, no kin, given up at `hunt_give_up_s`, has danger within the offer rule's allowance at
//! normal dots and bold 0 (`orders.allowance(danger_allow, normal)`; equal is taken).
//!
//! Every knob the danger reads is set here, and the numbers are dyadic so the arithmetic is
//! exact. Nothing dodges (agility 0), nothing has armour, a shield, or a counter; the quarry
//! lineage (the frondgrazer, `Founder::Browser`) has the colonist's mass scale, so a body of the
//! colonist's adult body is of equal size. Its kick-back: 0.125 of wound at equal size, scaled
//! by `S_quarry / S_colonist`, one per landed hit, no faster than one per 2 s. The colonist's
//! strike: power 0.5 (× `S_colonist / S_quarry`), phases 0.5 + 0.5 + 1 = 2 s; give-up 300 s.
//!
//! Hand-worked base case (equal sizes, unhurt): a hit wounds 0.5, so 2 hits; every strike lands,
//! so the fight is 2 × 2 s = 4 s; 150 strikes fit in 300 s, odds 1. The colonist strikes twice,
//! the kick answers each landed hit at most every 2 s: min(2, 4 / 2) = 2 kicks of 0.125: risk
//! 0.25, danger 0.25 / 1 = **0.25**.

use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony::quarry::{newcomer_odds, newcomer_takes};
use cubarium_voxel_colony::readiness::huntable;
use cubarium_voxel_fauna::kick::Kick;
use cubarium_voxel_fauna::{Activity, Animal, BodySpec, BodyStage, Fauna, FaunaConfig, Founder, Placed};
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::{ScheduleMode, Sim, SimConfig};

const V: f64 = 0.25;
const TOP: u32 = 2;
const W: u32 = 32;
const D: u32 = 12;
const PREY: Founder = Founder::Browser;
const OTHER: Founder = Founder::Blind;

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-12
}

/// The knobs of the module note, with the danger allowance `allow` at normal dots.
fn config(allow: f64) -> FaunaConfig {
    let mut c = FaunaConfig::default();
    let o = &mut c.settlement.orders;
    o.levels = 5;
    o.normal = 3;
    o.allow_per_dot = 0.25;
    o.danger_allow = allow;
    let wm = &mut c.settlement.wood_meat;
    wm.strike.power = 0.5;
    (wm.strike.windup_s, wm.strike.lunge_s, wm.strike.recovery_s) = (0.5, 0.5, 1.0);
    wm.hunt_give_up_s = 300.0;
    let r = &mut c.settlement.landing.ready;
    r.prey_min_body_share = 0.0;
    r.reach_m = 100.0;
    r.days = 0.0;
    r.born_share = 0.0;
    r.site_step_m = 1.0;
    r.pack_clear_m = 2.0;
    let col_scale = {
        let p = &mut c.founders[Founder::Colonist.index()];
        p.agility = 0.0;
        p.armour = 0.0;
        p.mass_scale
    };
    for f in [PREY, OTHER] {
        let p = &mut c.founders[f.index()];
        p.agility = 0.0;
        p.armour = 0.0;
        p.hunker.enabled = false;
        p.counter = None;
        p.hunter = None;
        p.kick = None;
        p.active = Activity::Always;
    }
    let p = &mut c.founders[PREY.index()];
    p.mass_scale = col_scale;
    p.kick = Some(Kick { damage: 0.125, windup_s: 1.0, recovery_s: 1.0, kick_back: true, ..Kick::LOFTSTRIDER });
    c
}

/// The colonist's adult body: a quarry body of this size is of equal size.
fn b(c: &FaunaConfig) -> f64 {
    c.founder(Founder::Colonist).core.body_max
}

/// A real placed body to template from (fields the rule does not read).
fn template() -> Animal {
    let mut s = sim(config(0.5));
    let id = adult(&mut s, PREY, 6, 6);
    *s.fauna().view().animal(id).expect("fixture: the placed body")
}

fn body(t: &Animal, f: Founder, body: f64) -> Animal {
    Animal { founder: Some(f), body, wound: 0.0, ..*t }
}

fn world() -> World {
    let day = DayClock { mode: DayMode::Off, length_min: 10.0, ..Default::default() };
    let mut world = World::empty(VoxelConfig { width: W, height: 8, depth: D, voxel_m: V, seed: 5, day, ..VoxelConfig::default() });
    for z in 0..D {
        for x in 0..W {
            for y in 1..=TOP {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    world
}

fn sim(c: FaunaConfig) -> Sim {
    let mut s = Sim::new(world(), Flora::new(FloraConfig::default()), Fauna::new(c), SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    s.set_mode(ScheduleMode::Static);
    s
}

fn adult(s: &mut Sim, f: Founder, x: u32, z: u32) -> u64 {
    match s.edit(|e| e.place_animal(f, At::Face { x, y: TOP, z }, BodySpec { stage: BodyStage::Adult, fullness: Some(1.0), ..BodySpec::default() })) {
        Ok(Placed::Body { id, .. }) => id,
        other => panic!("fixture: an adult {f:?}: {other:?}"),
    }
}

/// **The threshold is the offer rule's at normal dots, and equal is taken.** The base body's
/// danger is 0.25 (module note). Allowance 0.25: counted; one step under (0.25 − 2⁻²⁰): not;
/// 0.5: counted; 0.125: not. At normal dots `allow_per_dot` adds nothing, so 0, 0.25 or 1 per
/// dot gives the same verdicts.
/// Catches: `<` for `<=`; the allowance read at other dots (at 5 dots, 1 per dot would admit it
/// at 0.125); a raised `danger_allow` that does not let a mid-danger body back in; the weapon's
/// phases or power misread (the danger would not be 0.25).
#[test]
fn ready_odds_a_body_exactly_at_the_danger_allowance_counts_and_just_over_it_does_not() {
    let t = template();
    let base = config(0.25);
    let o = newcomer_odds(&base, PREY, b(&base));
    assert_eq!(o.hits, 2, "two hits of 0.5: {o:?}");
    assert!(close(o.odds, 1.0) && close(o.risk, 0.25) && close(o.danger, 0.25), "hand-worked danger 0.25: {o:?}");
    for per_dot in [0.0, 0.25, 1.0] {
        for (allow, counted) in [(0.25, true), (0.25 - 2f64.powi(-20), false), (0.5, true), (0.125, false)] {
            let mut c = config(allow);
            c.settlement.orders.allow_per_dot = per_dot;
            let a = body(&t, PREY, b(&c));
            assert_eq!(huntable(&c, &a), counted, "danger 0.25 against allowance {allow} (per dot {per_dot})");
        }
    }
}

/// **A stronger or faster colonist strike (the weapon hook) changes the set by its danger.**
/// Allowance 0.2, base danger 0.25: not counted. Power 1: one hit, a 2 s fight, one kick: 0.125,
/// counted. Phases 0.25 + 0.25 + 0.5 = 1 s at power 0.5: two hits in 2 s, kicks min(2, 2 / 2) =
/// 1: 0.125, counted. Power 0.25: four hits, 8 s, kicks min(4, 4) = 4: 0.5, so at allowance 0.4
/// the base (0.25) counts and the weak strike does not.
/// Catches: readiness ignoring the settlement strike (a fixed or default blow), the strike's
/// pace left out of the fight.
#[test]
fn ready_odds_a_stronger_or_faster_strike_lets_a_kicking_body_back_in() {
    let t = template();
    let at = |allow: f64, edit: &dyn Fn(&mut FaunaConfig)| {
        let mut c = config(allow);
        edit(&mut c);
        huntable(&c, &body(&t, PREY, b(&c)))
    };
    assert!(!at(0.2, &|_| {}), "bare strike: danger 0.25 over 0.2");
    assert!(at(0.2, &|c| c.settlement.wood_meat.strike.power = 1.0), "power 1: danger 0.125 within 0.2");
    assert!(
        at(0.2, &|c| {
            let s = &mut c.settlement.wood_meat.strike;
            (s.windup_s, s.lunge_s, s.recovery_s) = (0.25, 0.25, 0.5);
        }),
        "a 1 s strike: danger 0.125 within 0.2"
    );
    assert!(at(0.4, &|_| {}), "bare strike: 0.25 within 0.4");
    assert!(!at(0.4, &|c| c.settlement.wood_meat.strike.power = 0.25), "power 0.25: danger 0.5 over 0.4");
}

/// **The newcomer meets the body at its own size, as if unhurt.** Allowance 0.2.
/// - The base body truly half-wounded: still 0.25, not counted (read from its wound, one hit and
///   one kick would give 0.125 and count it).
/// - Half the base body (half the size): a hit wounds 1, one hit in 2 s, one kick of 0.0625:
///   counted (read as the lineage's adult, or at the colonist's size, it would be 0.25).
/// - Sixteen times the base body with no kick: 32 hits, odds 1, nothing strikes back: danger 0,
///   counted however big.
/// Catches: the body's hidden wound read into readiness; the danger taken at the lineage's adult
/// body; a harmless big body dropped.
#[test]
fn ready_odds_the_newcomer_meets_the_body_unhurt_at_its_own_size() {
    let t = template();
    let c = config(0.2);
    let full = b(&c);
    let hurt = Animal { wound: 0.5, ..body(&t, PREY, full) };
    assert!(!huntable(&c, &hurt), "a wounded body is weighed unhurt: danger 0.25 over 0.2");
    let small = body(&t, PREY, full / 2.0);
    assert!(close(newcomer_odds(&c, PREY, full / 2.0).danger, 0.0625), "{:?}", newcomer_odds(&c, PREY, full / 2.0));
    assert!(huntable(&c, &small), "half the size: danger 0.0625 within 0.2");
    let mut calm = c;
    calm.founders[PREY.index()].kick = None;
    let big = body(&t, PREY, 16.0 * full);
    let o = newcomer_odds(&calm, PREY, 16.0 * full);
    assert!(o.hits == 32 && close(o.odds, 1.0) && o.danger == 0.0, "fixture: a harmless big body: {o:?}");
    assert!(huntable(&calm, &big), "a harmless body sixteen times a colonist's counts");
}

/// **A lineage that hunts colonists stays out even when one alone would be harmless to a
/// newcomer.** The grazer made a hunter of colonists with a strike of power 0 and no kick: its
/// newcomer danger is 0 (a fixture check that the new term admits it), yet readiness leaves it
/// out; the same body with no hunter is counted.
/// Catches: the new term replacing the colonist-hunter rule rather than adding to it.
#[test]
fn ready_odds_a_lineage_that_hunts_colonists_stays_out_however_harmless_alone() {
    let t = template();
    let mut c = config(0.5);
    c.founders[PREY.index()].kick = None;
    let a = body(&t, PREY, b(&c));
    assert!(huntable(&c, &a), "fixture: harmless, hunting nothing: counted");
    let mut hunter = FaunaConfig::default().founders[Founder::Chorister.index()].hunter.expect("fixture: the Veilhound hunts");
    hunter.prey[Founder::Colonist.index()] = true;
    hunter.strike_power = 0.0;
    c.founders[PREY.index()].hunter = Some(hunter);
    c.founders[PREY.index()].opportunist = false;
    assert!(newcomer_takes(&c, &a), "fixture: a power-0 strike is no danger to a newcomer: {:?}", newcomer_odds(&c, PREY, a.body));
    assert!(!huntable(&c, &a), "a lineage that hunts colonists is never counted");
}

/// **The sim's readiness counts, as prey and in the born share's herd, only the bodies a
/// newcomer would take alone.** A placed grazer whose kick-back is 1000 at equal size (every
/// kick takes a newcomer's whole room: danger 1) and a placed littershredder with no kick,
/// counter or strike (danger 0). Allowance 0.5: one huntable body in reach and in the world, its
/// standing meat the shredder's alone. Allowance 1: both (danger 1 is within 1).
/// Catches: readiness's prey or born counts filtering by another rule than `huntable`'s; the
/// allowance read from somewhere other than the world's config.
#[test]
fn ready_odds_summon_readiness_counts_only_bodies_a_newcomer_would_take() {
    for (allow, both) in [(0.5, false), (1.0, true)] {
        let mut c = config(allow);
        c.founders[PREY.index()].kick.as_mut().expect("fixture: the kick").damage = 1000.0;
        let mut s = sim(c);
        let grazer = adult(&mut s, PREY, 6, 6);
        let shredder = adult(&mut s, OTHER, 20, 6);
        let organic = |id: u64| s.fauna().view().animal(id).expect("fixture: the body").organic();
        let (g, sh) = (organic(grazer), organic(shredder));
        let config = s.fauna().config().clone();
        let og = newcomer_odds(&config, PREY, s.fauna().view().animal(grazer).unwrap().body);
        assert!(og.danger == 1.0, "fixture: the grazer's kicks are danger 1 to a newcomer: {og:?}");
        let r = s.readiness();
        if both {
            assert_eq!((r.prey_animals, r.huntable_animals), (2, 2), "danger 1 within an allowance of 1: {r:?}");
            assert!(close(r.prey_standing, g + sh), "{r:?}");
        } else {
            assert_eq!((r.prey_animals, r.huntable_animals), (1, 1), "the kicking grazer is not counted: {r:?}");
            assert!(close(r.prey_standing, sh), "only the shredder's meat: {r:?}");
        }
    }
}
