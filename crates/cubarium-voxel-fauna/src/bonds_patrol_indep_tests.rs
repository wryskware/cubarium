//! **BONDS-PATROL, independent contracts** (written from the brief's six requirements, not from
//! the package's own tests; Wrysk 2026-12-04: "reserves dont generally correspond to how hungry
//! something is"). A Veilhound's hunger is its stomach, not its energy reserve: one with an
//! empty stomach leaves its den and patrols, a fed one rests there, and the reserve alone sends
//! no one out. BONDS-GORGE (Wrysk 2026-12-05: "gorge then rest like wolves do") refines it: the
//! stomach says it wants food, the reserve whether it is worth getting up for. A hungry hound
//! gets up only with its reserve under `pack.tactics.search_reserve` (set here); over it, it
//! rests on its empty stomach as a fed one does, and sleeps out of its hours.
//!
//! Whole-tick scenes: a Diurnal Veilhound group founded at a den on a flat plain, every body on
//! its own heuristic with a neutral temperament, nothing else alive (no prey, no carcass). The
//! world's clock is held at noon (its active hours) or midnight (outside them): the world is
//! never stepped, so its hour never moves. Each tick a hold puts back the premise of the case
//! (stomach empty or full, reserve full or half); the rules decide everything else. Every knob
//! a case relies on is set here; no tuned default is asserted. The emergency line is set far
//! above any reserve these cases hold, so no case is in an emergency.
//!
//! Requirement 6 (the spent carrion trail) is a sampled check of the trail rule itself with the
//! hound's carrion reading set by the case. A child of `tactics_tests`.

use super::fixture::{EAST, SURFACE_Y, VOXEL_M};
use crate::perception::Percept;
use crate::{Activity, Command, Fauna, FaunaConfig, Founder, ScentChannel, StartingStores, State};
use cubarium_voxel::weather::DayClock;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, World};
use cubarium_voxel_flora::{Flora, FloraConfig, Site};

const VH: Founder = Founder::Chorister;
/// Plain columns and rows (0.25 m voxels): 16 m round the ring, 4 m deep.
const W: u32 = 64;
const D: u32 = 16;
/// The den: column 32, row 8 (x 8 m, z 2 m).
const DEN: Site = Site { x: 32, y: SURFACE_Y, z: 8 };
/// The den radius set for these cases, metres.
const DEN_RADIUS_M: f64 = 1.0;
/// The patrol's least hop, set for these cases (twice the den radius), metres.
const HOP_M: f64 = 2.0;
/// How long a case watches, seconds: many patrol hops at a walk.
const WATCH_S: f64 = 30.0;
/// How long a fed hound outside its hours is given to fall asleep, seconds.
const SETTLE_S: f64 = 10.0;
/// "Wakes soon (seconds)": the bound on an emptied sleeper's wake, seconds.
const WAKE_S: f64 = 5.0;

fn ticks(s: f64) -> usize {
    (s / DT).round() as usize
}

/// A flat soil plain, its day clock held at `hour`.
fn plain(hour: f64) -> World {
    let mut w = World::empty(VoxelConfig {
        width: W,
        height: 8,
        depth: D,
        voxel_m: VOXEL_M,
        seed: 4417,
        day: DayClock { start_hour: hour, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    for z in 0..D {
        for x in 0..i64::from(W) {
            for y in 1..=SURFACE_Y {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

/// Noon: inside a Diurnal hound's hours. Midnight: outside them.
const NOON: f64 = 12.0;
const MIDNIGHT: f64 = 0.0;

/// The on/off rhythms; the Veilhound Diurnal with no night window and no lure; its emergency
/// latch on only past 0.9 hunger (clear under 0.8), so a full or half reserve is never an
/// emergency; its appetite floor `s0` 0.15 of its stomach; the patrol on with a 2 m least hop;
/// a 1 m den radius; the search line [`LINE`].
fn config() -> FaunaConfig {
    let mut c = crate::rhythm::fixed_config();
    c.hunt.patrol = true;
    c.hunt.patch_min_hop_m = HOP_M;
    c.hunt.patch_wait_s = 2.0;
    c.hunt.sight_m = 6.0;
    let phys = &mut c.founders[VH.index()];
    phys.active = Activity::Diurnal;
    phys.active_window = crate::ActiveWindow { before_rise_h: 0.0, after_set_h: 0.0 };
    phys.lure_daylight = false;
    phys.wake_hunger = 0.9;
    phys.emergency_clear_hunger = 0.8;
    phys.gut.s0 = 0.15;
    let pk = phys.pack.as_mut().expect("the Veilhound's pack table");
    pk.den_radius_m = DEN_RADIUS_M;
    pk.rest_radius_m = 0.5 * DEN_RADIUS_M;
    pk.tactics.search_reserve = LINE;
    c
}

/// The search line set for these cases (`pack.tactics.search_reserve`), a share of the cap.
const LINE: f64 = 0.6;

/// What a case holds a body at, each tick.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Hold {
    /// Stomach full (its capacity `K`, of carrion) or empty.
    stomach_full: bool,
    /// Reserve, as a share of its cap.
    reserve: f64,
}

const FED: Hold = Hold { stomach_full: true, reserve: 1.0 };
/// An empty stomach, the reserve half (under the line; hunger 0.5, no emergency).
const HUNGRY: Hold = Hold { stomach_full: false, reserve: 0.5 };
/// BONDS-GORGE: an empty stomach and a full reserve (over the line).
const HUNGRY_STOCKED: Hold = Hold { stomach_full: false, reserve: 1.0 };
/// BONDS-GORGE: an empty stomach, the reserve just over and just under the line.
const HUNGRY_JUST_OVER: Hold = Hold { stomach_full: false, reserve: LINE + 0.02 };
const HUNGRY_JUST_UNDER: Hold = Hold { stomach_full: false, reserve: LINE - 0.02 };
/// A full stomach and a half-empty reserve (hunger 0.5, far under the emergency line).
const HALF_RESERVE_FED: Hold = Hold { stomach_full: true, reserve: 0.5 };

fn hold(f: &mut Fauna, id: u64, h: Hold) {
    let a = *f.view().animal(id).expect("alive");
    let cap = crate::body::effective_config(&f.config, &a).reserve_of(a.body);
    let k = f.config.founder(VH).gut.capacity(a.body);
    let mut m = f.body_mut(id);
    m.stomach = crate::Stomach::default();
    if h.stomach_full {
        m.stomach.pools[crate::Food::Carrion.index()].organic = k;
    }
    m.reserve = h.reserve * cap;
}

/// A group of `size` grown Veilhounds founded at [`DEN`] on the plain held at `hour`, each on
/// its own heuristic with a neutral temperament; the members.
fn group(hour: f64, size: usize) -> (World, Fauna, Flora, Vec<u64>) {
    let world = plain(hour);
    let c = config();
    let day_line = c.life.day_line;
    let awake_now = Activity::Diurnal.awake(true, world.life_daylight(), &c.life);
    assert_eq!(awake_now, hour == NOON, "fixture: noon is in its hours, midnight not (daylight {}, line {day_line})", world.life_daylight());
    let mut fauna = Fauna::new(c);
    fauna.set_births_enabled(false);
    let ids = fauna.found_group(&world, DEN, VH, StartingStores::FULL, EAST, size);
    assert_eq!(ids.len(), size, "fixture: the group");
    for &id in &ids {
        own_heuristic(&mut fauna, id);
        assert!(crate::pack::grown_hound(&fauna.config, &animal(&fauna, id)), "fixture: grown");
    }
    (world, fauna, Flora::new(FloraConfig::default()), ids)
}

fn own_heuristic(f: &mut Fauna, id: u64) {
    let teachers = f.config.teachers;
    f.controllers.set(id, crate::heuristic(VH, teachers));
    f.body_mut(id).temperament = crate::Temperament::NEUTRAL;
}

fn animal(f: &Fauna, id: u64) -> crate::Animal {
    *f.view().animal(id).expect("alive")
}

/// How far body `id` stands from the den's centre, metres (on the ring).
fn from_den(world: &World, f: &Fauna, id: u64) -> f64 {
    let a = animal(f, id);
    let (cx, cz) = crate::pack::centre(DEN, VOXEL_M);
    let (dx, dz) = world.config().wrap_m().delta((cx, cz), (a.pose.x, a.pose.z));
    dx.hypot(dz)
}

/// What a watch saw of one body: the farthest it got from the den, whether it was ever asleep,
/// and whether it was ever in an emergency.
#[derive(Clone, Copy, Debug, Default)]
struct Seen {
    far_m: f64,
    ever_asleep: bool,
    ever_emergency: bool,
}

/// Steps `s` seconds, the holds put back after every tick; what was seen of each body in
/// `holds` (same order).
fn watch(world: &World, f: &mut Fauna, flora: &mut Flora, s: f64, holds: &[(u64, Hold)]) -> Vec<Seen> {
    for &(id, h) in holds {
        hold(f, id, h);
    }
    let mut seen = vec![Seen::default(); holds.len()];
    for _ in 0..ticks(s) {
        f.step_with(world, flora, 1);
        for (k, &(id, h)) in holds.iter().enumerate() {
            hold(f, id, h);
            let a = animal(f, id);
            seen[k].far_m = seen[k].far_m.max(from_den(world, f, id));
            seen[k].ever_asleep |= a.state == State::Asleep;
            seen[k].ever_emergency |= a.emergency;
        }
    }
    seen
}

// ------------------------------------------------------------------ 1, 2: in its hours

/// **Requirement 1: a hungry hound leaves its den, past a fed packmate resting there.** A pair
/// at their den at noon (inside their hours), no prey: A with an empty stomach and a half
/// reserve (under the search line), B fed. Within `WATCH_S` A goes beyond the den radius. Gated on the reserve (the old
/// emergency gate) it stood or lay at the den; gated on the packmate's rest it stayed with it.
#[test]
fn bonds_patrol_indep_a_hungry_hound_with_a_full_reserve_leaves_its_den() {
    let (world, mut f, mut flora, ids) = group(NOON, 2);
    let (a, b) = (ids[0], ids[1]);
    let seen = watch(&world, &mut f, &mut flora, WATCH_S, &[(a, HUNGRY), (b, FED)]);
    assert!(!seen[0].ever_emergency && !seen[1].ever_emergency, "fixture: no emergency ({seen:?})");
    assert_eq!(f.den_of(a), Some(DEN), "fixture: the den stays");
    assert!(seen[0].far_m > DEN_RADIUS_M, "the hungry hound leaves the den radius {DEN_RADIUS_M} m (at most {:.2} m out); fed packmate {:?}", seen[0].far_m, seen[1]);
}

/// **Requirement 2: a fed hound rests at its den.** The same pair at noon, both fed: neither
/// goes beyond the den radius over `WATCH_S`.
#[test]
fn bonds_patrol_indep_a_fed_hound_stays_within_its_den_radius() {
    let (world, mut f, mut flora, ids) = group(NOON, 2);
    let seen = watch(&world, &mut f, &mut flora, WATCH_S, &[(ids[0], FED), (ids[1], FED)]);
    for (k, s) in seen.iter().enumerate() {
        assert!(!s.ever_emergency, "fixture: no emergency");
        assert!(s.far_m <= DEN_RADIUS_M, "fed hound {k} stays within {DEN_RADIUS_M} m of its den (got {:.2} m out)", s.far_m);
    }
}

/// **Requirement 5: the reserve alone does not make a hound search.** The same pair at noon: A
/// with a full stomach and a half-empty reserve (hunger 0.5, no emergency), B fed. A stays
/// within the den radius over `WATCH_S`, as a fed hound does. Hunger read from the reserve
/// would send it out.
#[test]
fn bonds_patrol_indep_a_full_stomach_with_a_half_reserve_rests_like_a_fed_hound() {
    let (world, mut f, mut flora, ids) = group(NOON, 2);
    let seen = watch(&world, &mut f, &mut flora, WATCH_S, &[(ids[0], HALF_RESERVE_FED), (ids[1], FED)]);
    assert!(!seen[0].ever_emergency, "fixture: the half reserve is no emergency");
    assert!(seen[0].far_m <= DEN_RADIUS_M, "a full stomach on a half reserve stays within {DEN_RADIUS_M} m of its den (got {:.2} m out)", seen[0].far_m);
}

// ------------------------------------------------------------------ 3: outside its hours

/// **Requirement 3, the rhythm: outside its hours a fed hound sleeps, a hungry one stays up.** A
/// lone hound at its den at midnight. Fed: asleep within `SETTLE_S` and still asleep at the end
/// of the watch. Hungry (empty stomach, reserve under the search line, no emergency): never
/// asleep over `SETTLE_S + WATCH_S`.
#[test]
fn bonds_patrol_indep_outside_its_hours_a_fed_hound_sleeps_and_a_hungry_one_stays_up() {
    let (world, mut f, mut flora, ids) = group(MIDNIGHT, 1);
    let fed = ids[0];
    let seen = watch(&world, &mut f, &mut flora, SETTLE_S, &[(fed, FED)]);
    assert!(seen[0].ever_asleep, "the fed hound falls asleep within {SETTLE_S} s");
    watch(&world, &mut f, &mut flora, WATCH_S, &[(fed, FED)]);
    assert_eq!(animal(&f, fed).state, State::Asleep, "the fed hound is asleep at the end");

    let (world, mut f, mut flora, ids) = group(MIDNIGHT, 1);
    let hungry = ids[0];
    let seen = watch(&world, &mut f, &mut flora, SETTLE_S + WATCH_S, &[(hungry, HUNGRY)]);
    assert!(!seen[0].ever_emergency, "fixture: a half reserve, no emergency");
    assert!(!seen[0].ever_asleep, "the hungry hound never sleeps outside its hours");
}

/// **Requirement 3, the wake: a sleeper whose stomach is emptied wakes in seconds.** A lone fed
/// hound at midnight falls asleep; its stomach is then emptied, its reserve held at half (under
/// the search line). It is awake within `WAKE_S`, never in an emergency. Waking on the reserve's
/// emergency (the old rule) it would sleep on.
#[test]
fn bonds_patrol_indep_a_sleeper_whose_stomach_is_emptied_wakes_soon() {
    let (world, mut f, mut flora, ids) = group(MIDNIGHT, 1);
    let id = ids[0];
    let seen = watch(&world, &mut f, &mut flora, SETTLE_S, &[(id, FED)]);
    assert!(seen[0].ever_asleep, "fixture: the fed hound falls asleep within {SETTLE_S} s");
    // Asleep now (not just once): step on, fed, until it is.
    let mut asleep = animal(&f, id).state == State::Asleep;
    for _ in 0..ticks(SETTLE_S) {
        if asleep {
            break;
        }
        watch(&world, &mut f, &mut flora, DT, &[(id, FED)]);
        asleep = animal(&f, id).state == State::Asleep;
    }
    assert!(asleep, "fixture: asleep when its stomach is emptied");
    hold(&mut f, id, HUNGRY);
    let mut woke = None;
    for t in 0..ticks(WAKE_S) {
        f.step_with(&world, &mut flora, 1);
        hold(&mut f, id, HUNGRY);
        let a = animal(&f, id);
        assert!(!a.emergency, "fixture: no emergency while it sleeps on a half reserve");
        if a.state != State::Asleep {
            woke = Some(t as f64 * DT);
            break;
        }
    }
    assert!(woke.is_some(), "the emptied sleeper wakes within {WAKE_S} s");
}

// ------------------------------------------------------------------ BONDS-GORGE: the line

/// **A well-stocked hungry hound rests at its den in its hours.** The pair at noon: A with an
/// empty stomach and a full reserve (over the search line), B fed. A stays within the den
/// radius over `WATCH_S`, as B does. A stomach-only gate (BONDS-PATROL as first built) sent it
/// out.
#[test]
fn bonds_gorge_indep_a_hungry_hound_over_its_line_rests_at_its_den() {
    let (world, mut f, mut flora, ids) = group(NOON, 2);
    let seen = watch(&world, &mut f, &mut flora, WATCH_S, &[(ids[0], HUNGRY_STOCKED), (ids[1], FED)]);
    assert!(!seen[0].ever_emergency, "fixture: no emergency");
    assert!(seen[0].far_m <= DEN_RADIUS_M, "a hungry hound over its line stays within {DEN_RADIUS_M} m of its den (got {:.2} m out)", seen[0].far_m);
}

/// **The line splits a hound just over it from one just under it.** Two pairs at noon, each
/// with a fed packmate: the hungry one with its reserve `LINE + 0.02` stays within the den
/// radius over `WATCH_S`; the one with `LINE - 0.02` goes beyond it. Rejects a line read at a
/// different reserve (or none).
#[test]
fn bonds_gorge_indep_just_over_the_line_rests_and_just_under_it_goes() {
    let (world, mut f, mut flora, ids) = group(NOON, 2);
    let over = watch(&world, &mut f, &mut flora, WATCH_S, &[(ids[0], HUNGRY_JUST_OVER), (ids[1], FED)]);
    let (world2, mut f2, mut flora2, ids2) = group(NOON, 2);
    let under = watch(&world2, &mut f2, &mut flora2, WATCH_S, &[(ids2[0], HUNGRY_JUST_UNDER), (ids2[1], FED)]);
    assert!(!over[0].ever_emergency && !under[0].ever_emergency, "fixture: no emergency");
    assert!(over[0].far_m <= DEN_RADIUS_M, "just over the line it rests within {DEN_RADIUS_M} m (got {:.2} m out)", over[0].far_m);
    assert!(under[0].far_m > DEN_RADIUS_M, "just under the line it leaves the den radius (at most {:.2} m out)", under[0].far_m);
}

/// **Out of its hours a well-stocked hungry hound sleeps, and wakes when its reserve falls under
/// the line.** A lone hound at midnight with an empty stomach and a full reserve: asleep within
/// `SETTLE_S` and still asleep after `WATCH_S` more. Its reserve is then held at half (under
/// the line, stomach still empty): awake within `WAKE_S`, never in an emergency.
#[test]
fn bonds_gorge_indep_outside_its_hours_a_well_stocked_hungry_hound_sleeps_until_its_reserve_drops() {
    let (world, mut f, mut flora, ids) = group(MIDNIGHT, 1);
    let id = ids[0];
    let seen = watch(&world, &mut f, &mut flora, SETTLE_S, &[(id, HUNGRY_STOCKED)]);
    assert!(seen[0].ever_asleep, "the well-stocked hungry hound falls asleep within {SETTLE_S} s");
    let seen = watch(&world, &mut f, &mut flora, WATCH_S, &[(id, HUNGRY_STOCKED)]);
    assert!(!seen[0].ever_emergency, "fixture: no emergency");
    assert_eq!(animal(&f, id).state, State::Asleep, "it is asleep at the end, its stomach still empty");
    let mut woke = false;
    for _ in 0..ticks(WAKE_S) {
        f.step_with(&world, &mut flora, 1);
        hold(&mut f, id, HUNGRY);
        let a = animal(&f, id);
        assert!(!a.emergency, "fixture: no emergency on a half reserve");
        if a.state != State::Asleep {
            woke = true;
            break;
        }
    }
    assert!(woke, "with its reserve under the line it wakes within {WAKE_S} s");
}

// ------------------------------------------------------------------ 4: a pup

/// **Requirement 4: a pup is never woken or sent out by this rule.** At midnight, a fed pair at
/// its den and their dependent pup there with an empty stomach and a full reserve (no
/// emergency). The pup falls asleep within `SETTLE_S`, is asleep at the end of the watch, and
/// never goes beyond the den radius. Were the stomach rule read for a pup, it would stay up.
#[test]
fn bonds_patrol_indep_a_hungry_pup_is_not_kept_up_or_sent_out() {
    let (world, mut f, mut flora, ids) = group(MIDNIGHT, 2);
    assert!(f.apply(&world, Command::IntroduceFounderOnFace { site: DEN, founder: VH, stores: StartingStores { body: 0.3, reserve: 1.0 }, heading_rad: EAST }), "fixture: the pup");
    let pup = f.animals().last().expect("just introduced").id;
    crate::test_social::make_dependent(&mut f, pup, ids[0]);
    own_heuristic(&mut f, pup);
    assert!(crate::social::dependent(&f.config, &animal(&f, pup)), "fixture: a dependent young");
    assert!(!crate::pack::grown_hound(&f.config, &animal(&f, pup)), "fixture: not grown");
    let holds = [(pup, HUNGRY), (ids[0], FED), (ids[1], FED)];
    let first = watch(&world, &mut f, &mut flora, SETTLE_S, &holds);
    assert!(first[0].ever_asleep, "the hungry pup falls asleep within {SETTLE_S} s ({first:?})");
    let rest = watch(&world, &mut f, &mut flora, WATCH_S, &holds);
    assert!(!first[0].ever_emergency && !rest[0].ever_emergency, "fixture: the pup is in no emergency");
    assert_eq!(animal(&f, pup).state, State::Asleep, "the hungry pup is asleep at the end");
    assert!(first[0].far_m.max(rest[0].far_m) <= DEN_RADIUS_M, "the pup stays within {DEN_RADIUS_M} m of its den");
}

// ------------------------------------------------------------------ 6: the spent trail

/// Hound `id`'s senses hold one carrion reading: `level`, its gradient pointing east (+x).
fn smells(f: &mut Fauna, id: u64, level: f64) {
    let mut p = Percept::default();
    p.tick = f.tick;
    p.scent[ScentChannel::Carrion.index()] = crate::scent::ScentReading { level, gx: 1.0, gz: 0.0 };
    f.side_mut(|s| {
        s.percepts.insert(id, p);
    });
}

/// One sample of the trail rule for hound `id`, a controller period after the last.
fn trail_sample(f: &mut Fauna, world: &World, id: u64) -> Option<(f64, f64)> {
    f.tick += VH.manifest().cadence_ticks().max(1);
    let i = f.animals().iter().position(|a| a.id == id).expect("a live body");
    let ring = world.config().wrap_m();
    f.lane(|cx| super::super::carrion_trail(cx, i, ring))
}

/// **Requirement 6: a given-up trail is not taken again until the hound has smelled no carrion
/// once.** A lone hound smelling carrion (twice its smell floor) up an eastward gradient
/// samples a trail until it gives up (`carrion_trail_give_up_s` 1 s). Moved 4 m off the
/// given-up place (beyond `carrion_trail_shun_m` 1 m, so the shunned place does not decide),
/// still smelling carrion: it takes no trail for several samples. After one sample smelling
/// none (under its floor), a new trail starts, up the gradient.
#[test]
fn bonds_patrol_indep_a_spent_trail_waits_for_one_sample_without_carrion() {
    let world = plain(NOON);
    let mut c = config();
    c.hunt.carrion_scent = true;
    c.hunt.carrion_trail_give_up_s = 1.0;
    c.hunt.carrion_trail_shun_m = 1.0;
    c.hunt.fruitless_memory_s = 600.0;
    let floor = c.founder(VH).senses.smell_min;
    assert!(floor > 0.0, "fixture: a smell floor to fall under");
    let mut f = Fauna::new(c);
    f.set_births_enabled(false);
    let id = f.found_group(&world, DEN, VH, StartingStores::FULL, EAST, 1)[0];
    assert!(crate::perception::follows_carrion(&f.config, VH), "fixture: the Veilhound follows carrion");
    let period_s = VH.manifest().cadence_ticks().max(1) as f64 * DT;
    let bound = (f.config.hunt.carrion_trail_give_up_s / period_s).ceil() as usize + 4;

    // A trail, until it is given up.
    let mut given_up = false;
    let mut sampled = 0;
    for _ in 0..bound {
        smells(&mut f, id, 2.0 * floor);
        match trail_sample(&mut f, &world, id) {
            Some((x, _)) => {
                assert!(x > animal(&f, id).pose.x, "the trail runs up the gradient");
                sampled += 1;
            }
            None => {
                given_up = true;
                break;
            }
        }
    }
    assert!(sampled > 0 && given_up, "fixture: it took the trail ({sampled} samples) and gave it up within {bound} samples");
    assert_eq!(f.ledger.carrion_trail_give_ups, 1, "fixture: one give-up");

    // Off the shunned place, still smelling carrion: no trail.
    let a = animal(&f, id);
    {
        let mut m = f.body_mut(id);
        m.pose.x = a.pose.x + 4.0;
        m.site.x = (m.pose.x / VOXEL_M).floor() as u32;
    }
    let ring = world.config().wrap_m();
    let here = animal(&f, id);
    assert!(!here.hunt.near_fruitless(f.config.hunt.carrion_trail_shun_m, here.pose.x + 1.0, here.pose.z, f.tick, ring), "fixture: beyond the shunned place");
    let samples = f.ledger.carrion_trail_samples;
    for k in 0..4 {
        smells(&mut f, id, 2.0 * floor);
        assert_eq!(trail_sample(&mut f, &world, id), None, "sample {k} after the give-up, still smelling carrion: no trail");
    }
    assert_eq!(f.ledger.carrion_trail_samples, samples, "no trail sample booked while it still smells carrion");

    // One sample smelling none, then carrion again: a new trail.
    smells(&mut f, id, 0.5 * floor);
    assert_eq!(trail_sample(&mut f, &world, id), None, "no carrion smelled, no trail");
    smells(&mut f, id, 2.0 * floor);
    let to = trail_sample(&mut f, &world, id);
    let x = animal(&f, id).pose.x;
    assert!(to.is_some_and(|(tx, _)| tx > x), "after smelling none once, a new trail starts up the gradient: {to:?}");
    assert_eq!(f.ledger.carrion_trail_samples, samples + 1, "the new trail is booked");
}
