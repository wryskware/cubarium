//! **VH-STILL, independent contracts** (written from the brief's requirements, not from the
//! package's own test): a Veilhound's test walks openly to a point `test_m` short of its
//! target and stops within `arrive_m` of it, so an arrived hound stands anywhere up to
//! `test_m + arrive_m` off the target. Arrived, it watches (facing, still) for
//! `test_watch_s`, rushes for `test_rush_s`, and then commits (the prey worth it) or breaks
//! off (shuns, gives up, rests), after which its search runs again. Not arrived, it walks
//! in. A bolting or straying member worth it is still taken at once, and a committed chase
//! is never turned into a watch.
//!
//! One hound (a pack of one, its temperament neutral) on a flat soil arena (clock off) with
//! a standing loftstrider family; its senses are set by each case. `test_m`, `arrive_m`,
//! `test_watch_s`, `test_rush_s` and every other knob a case relies on are set here, never
//! read as defaults. The tactic is sampled directly (`decide`); the hound is placed, not
//! stepped, except in the unreachable-approach probe.

#[path = "predation_fixture.rs"]
#[allow(dead_code)]
mod fixture;

use super::*;
use crate::controller::Actions;
use crate::perception::{Percept, SIGHT, Track, class, posture};
use crate::{Activity, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, World};
use cubarium_voxel_flora::{Flora, FloraConfig, Site};
use fixture::{EAST, SURFACE_Y, VOXEL_M, animal, animal_mut, drive, hunting_config, introduce, place};

const CH: Founder = Founder::Chorister;
const LS: Founder = Founder::Loftstrider;

/// The knobs under test, set explicitly: the stop band (`test_m`, `test_m + ARRIVE_M`] is a
/// metre wide, and `2 × TEST_M` lies well beyond it.
const TEST_M: f64 = 4.0;
const ARRIVE_M: f64 = 1.0;
const WATCH_S: f64 = 2.0;
const RUSH_S: f64 = 1.5;
const REST_S: f64 = 1.0;
const SHUN_S: f64 = 60.0;
const GROUP_M: f64 = 6.0;

/// Arena: 32 m around the ring, 16 m deep, 0.25 m voxels.
const W: u32 = 128;
const D: u32 = 64;
const RING: f64 = W as f64 * VOXEL_M;
const MID_Z: f64 = D as f64 * VOXEL_M / 2.0;

fn arena(seed: u64) -> World {
    let mut w = World::empty(VoxelConfig {
        width: W,
        height: 16,
        depth: D,
        voxel_m: VOXEL_M,
        seed,
        day: cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() },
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

fn config(commit_value: f64) -> FaunaConfig {
    let mut c = hunting_config();
    for f in Founder::ALL {
        c.founders[f.index()].active = Activity::Always;
    }
    // The prey stand where a case puts them.
    c.founders[LS.index()].agility = 0.0;
    c.founders[LS.index()].vigilance.mode = crate::VigilMode::None;
    let t = &mut c.founders[CH.index()].pack.as_mut().expect("the Veilhound's pack table").tactics;
    t.enabled = true;
    t.test_m = TEST_M;
    t.arrive_m = ARRIVE_M;
    t.test_watch_s = WATCH_S;
    t.test_rush_s = RUSH_S;
    t.rest_s = REST_S;
    t.shun_s = SHUN_S;
    t.group_m = GROUP_M;
    t.test_floor = f64::MIN;
    t.commit_value = commit_value;
    c
}

/// A lone hound at `(x, MID_Z)` facing east under its heuristic, hungry, temperament neutral.
fn hound(f: &mut Fauna, w: &World, x: f64) -> u64 {
    let den = Site { x: 4, y: SURFACE_Y, z: D / 2 };
    f.found_pack_sized(w, den, CH, fixture::HUNTING, 0.0, 1).expect("a Veilhound pack");
    f.set_births_enabled(false);
    f.world_geometry = Some((RING, VOXEL_M));
    let teachers = f.config.teachers;
    let h = f.animals().iter().find(|a| a.founder == Some(CH) && a.pack.is_some_and(|m| !m.pup)).expect("the adult").id;
    f.controllers.set(h, crate::controller::heuristic(CH, teachers));
    {
        let mut a = animal_mut(f, h);
        a.eating = true;
        a.temperament = crate::temperament::Temperament::NEUTRAL;
    }
    place(f, h, x, MID_Z, EAST);
    h
}

fn strider(f: &mut Fauna, w: &World, young: bool, x: f64, z: f64) -> u64 {
    let id = introduce(f, w, LS, StartingStores::FULL);
    if young {
        let max = f.config.founder(LS).core.body_max;
        animal_mut(f, id).body = 0.2 * max;
    }
    place(f, id, x, z, EAST);
    drive(f, id, 0.0, false);
    id
}

/// Two grown loftstriders and a calf between them, standing; the hound 8.5 m west of the
/// calf, beyond any stop band.
fn family(commit_value: f64) -> (World, Flora, Fauna, u64, [u64; 3]) {
    let w = arena(9);
    let flora = Flora::new(FloraConfig::default());
    let mut f = Fauna::new(config(commit_value));
    let h = hound(&mut f, &w, 8.0);
    let a1 = strider(&mut f, &w, false, 16.0, MID_Z - 1.5);
    let calf = strider(&mut f, &w, true, 16.5, MID_Z);
    let a2 = strider(&mut f, &w, false, 16.0, MID_Z + 1.5);
    (w, flora, f, h, [a1, calf, a2])
}

/// What hound `me` sees of body `id` now, as the senses would write it; `moving` as given.
fn seen(f: &Fauna, me: u64, id: u64, moving: bool) -> Track {
    let (m, o) = (animal(f, me), animal(f, id));
    let (dx, dz) = crate::pose::wrapped_delta(m.pose.x, m.pose.z, o.pose.x, o.pose.z, cubarium_voxel::WrapM::ring(RING, f64::INFINITY));
    Track {
        known: true,
        id,
        lineage: o.founder.expect("a lineage").index() as u8,
        class: class::PREY,
        modes: SIGHT,
        x: o.pose.x,
        z: o.pose.z,
        y_m: o.pose.y_m,
        site: (o.site.x, o.site.y, o.site.z),
        grounded: true,
        d_m: (dx * dx + dz * dz).sqrt(),
        size_m: crate::body_of(&f.config, &o).expect("a body").length_m,
        tick: f.tick,
        heading: o.pose.heading_rad,
        moving,
        posture: posture::ACTIVE,
        ..Track::default()
    }
}

/// Hound `me` sees exactly `ids` now, as they stand; `bolting` (if any) seen moving.
fn sees(f: &mut Fauna, me: u64, ids: &[u64], bolting: Option<u64>) {
    let tracks: Vec<Track> = ids.iter().map(|&id| seen(f, me, id, bolting == Some(id))).collect();
    let mut p = Percept::default();
    p.tracks[..tracks.len()].copy_from_slice(&tracks);
    p.n = tracks.len() as u8;
    p.tick = f.tick;
    f.side_mut(|s| { s.percepts.insert(me, p); });
}

fn decide(f: &mut Fauna, w: &World, flora: &Flora, me: u64) -> Actions {
    let i = f.animals().iter().position(|a| a.id == me).expect("a live body");
    f.lane(|cx| tactic(cx, i, &w.view(), &flora.view(), false, 1.0, Actions::REST, None)).expect("a pack body samples")
}

fn mem(f: &Fauna, h: u64) -> Hound {
    f.side().hounds.get(&h).copied().unwrap_or_default()
}

/// The hound's first sample: it takes the family as a test (an approach, uncommitted); the
/// target's position.
fn start_test(f: &mut Fauna, w: &World, flora: &Flora, h: u64, fam: &[u64; 3]) -> (u64, f64, f64) {
    sees(f, h, fam, None);
    decide(f, w, flora, h);
    let m = mem(f, h);
    assert!(!m.committed && m.test == TestPhase::Approach && m.target.is_some_and(|t| fam.contains(&t)), "fixture: a group tested from afar: {m:?}");
    let t = animal(f, m.target.unwrap());
    (t.id, t.pose.x, t.pose.z)
}

/// Stand the hound `r` from the target at bearing `bearing` (radians from +z toward +x, as
/// seen from the target), facing the target turned by `off` radians.
fn stand(f: &mut Fauna, h: u64, (tx, tz): (f64, f64), r: f64, bearing: f64, off: f64) {
    let (x, z) = (tx + r * bearing.sin(), tz + r * bearing.cos());
    let facing = (tx - x).atan2(tz - z);
    place(f, h, x, z, facing + off);
}

/// The signed angle from heading `h` to bearing `b`, in (−π, π].
fn wrapped(b: f64, h: f64) -> f64 {
    let d = (b - h).rem_euclid(std::f64::consts::TAU);
    if d > std::f64::consts::PI { d - std::f64::consts::TAU } else { d }
}

/// **Requirements 1 and 2: no dead band, and no watch from afar.** Along the approach line
/// (and off it, from the north-west), every spot within `test_m + arrive_m` of the target,
/// where the approach's walk would have stopped (or nearer: the old watch), starts the watch
/// standing; every spot beyond it is an approach that walks. Old threshold `test_m`: the
/// band (4, 5] m stands in the approach. A threshold of `2 × test_m`: 5.1 to 7.8 m watch.
#[test]
fn every_arrived_spot_watches_and_every_spot_beyond_the_stop_walks_in() {
    let (w, flora, mut f, h, fam) = family(f64::MAX);
    let (_, tx, tz) = start_test(&mut f, &w, &flora, h, &fam);
    let band = TEST_M + ARRIVE_M;
    let watch_at = [0.5 * TEST_M, TEST_M - 0.5 * ARRIVE_M, TEST_M, TEST_M + 0.3 * ARRIVE_M, TEST_M + 0.6 * ARRIVE_M, TEST_M + 0.95 * ARRIVE_M];
    let walk_at = [band + 0.1 * ARRIVE_M, band + ARRIVE_M, 1.5 * TEST_M, 2.0 * TEST_M - 0.2, 2.5 * TEST_M];
    let west = -std::f64::consts::FRAC_PI_2;
    let north_west = -std::f64::consts::FRAC_PI_4;
    for bearing in [west, north_west] {
        for (r, watches) in watch_at.iter().map(|&r| (r, true)).chain(walk_at.iter().map(|&r| (r, false))) {
            f.tick += 1;
            let now = f.tick;
            f.side_mut(|s| {
                let m = s.hounds.get_mut(&h).unwrap();
                m.test = TestPhase::Approach;
                m.phase_tick = now;
            });
            stand(&mut f, h, (tx, tz), r, bearing, 0.0);
            sees(&mut f, h, &fam, None);
            let act = decide(&mut f, &w, &flora, h);
            let m = mem(&f, h);
            assert!(!m.committed && m.target.is_some(), "r {r:.2} m: the test goes on: {m:?}");
            if watches {
                assert_eq!(m.test, TestPhase::Watch, "r {r:.2} m (bearing {bearing:.2}): arrived, it watches: {m:?} {act:?}");
                assert_eq!(act.forward, 0.0, "r {r:.2} m: the watch stands: {act:?}");
            } else {
                assert_eq!(m.test, TestPhase::Approach, "r {r:.2} m (bearing {bearing:.2}): beyond its stop it does not watch: {m:?}");
                assert!(act.forward > 0.0, "r {r:.2} m: it walks in: {act:?}");
            }
        }
    }
}

/// **Requirement 3 (the watch ends) and 4 (the watch faces and stands).** Arrived in the
/// band, turned 1 rad off its target: every sample of the watch stands (no forward) and turns
/// toward the target; the watch lasts `test_watch_s` (still a watch a tick short of it), then
/// the rush, which moves in.
#[test]
fn the_watch_stands_facing_the_target_for_test_watch_s_then_the_rush_moves_in() {
    let (w, flora, mut f, h, fam) = family(f64::MAX);
    let (_, tx, tz) = start_test(&mut f, &w, &flora, h, &fam);
    f.tick += 1;
    stand(&mut f, h, (tx, tz), TEST_M + 0.6 * ARRIVE_M, -std::f64::consts::FRAC_PI_2, -1.0);
    sees(&mut f, h, &fam, None);
    decide(&mut f, &w, &flora, h);
    assert_eq!(mem(&f, h).test, TestPhase::Watch, "arrived in the band, it watches");
    let start = f.tick;
    let watch_ticks = cubarium_voxel::ticks_at_least_one(WATCH_S);
    let mut rushed = None;
    for k in 1..=watch_ticks + 3 {
        f.tick = start + k;
        sees(&mut f, h, &fam, None);
        let before = animal(&f, h).pose;
        let act = decide(&mut f, &w, &flora, h);
        let m = mem(&f, h);
        let since = k as f64 * DT;
        if m.test == TestPhase::Rush {
            rushed = Some(k);
            break;
        }
        assert_eq!(m.test, TestPhase::Watch, "tick {k}: {m:?}");
        assert_eq!(act.forward, 0.0, "tick {k}: the watch does not walk: {act:?}");
        let off = wrapped((tx - before.x).atan2(tz - before.z), before.heading_rad);
        assert!(act.turn * off > 0.0, "tick {k}: it turns to face the target ({off:.2} rad off): {act:?}");
        assert!(since < WATCH_S + DT, "tick {k}: the watch outlasts test_watch_s");
    }
    let k = rushed.expect("the watch gives way to the rush");
    assert!(k as f64 * DT >= WATCH_S - DT, "the watch lasts test_watch_s: rush at tick {k}");
    // The rush moves in on the target.
    f.tick += 1;
    sees(&mut f, h, &fam, None);
    let act = decide(&mut f, &w, &flora, h);
    assert_eq!(mem(&f, h).test, TestPhase::Rush);
    assert!(act.forward > 0.0, "the rush moves: {act:?}");
}

/// **Requirement 3: a test always ends.** From an arrived spot in the band, held there, the
/// test ends by `test_watch_s + test_rush_s` (and not before): committed to a member when
/// the family is worth `commit_value`, else broken off — no test in hand, the family shunned,
/// the give-up stamped; after `rest_s` its search runs and the shunned family is not tested
/// again.
#[test]
fn from_the_stop_band_the_test_ends_in_a_commit_or_a_break_off_then_the_search_runs() {
    for (commit_value, commits) in [(f64::MIN, true), (f64::MAX, false)] {
        let (w, flora, mut f, h, fam) = family(commit_value);
        let (_, tx, tz) = start_test(&mut f, &w, &flora, h, &fam);
        f.tick += 1;
        stand(&mut f, h, (tx, tz), TEST_M + 0.8 * ARRIVE_M, -std::f64::consts::FRAC_PI_2, 0.0);
        let start = f.tick;
        let whole = cubarium_voxel::ticks_at_least_one(WATCH_S) + cubarium_voxel::ticks_at_least_one(RUSH_S);
        let mut ended = None;
        for k in 0..=whole + 3 {
            f.tick = start + k;
            stand(&mut f, h, (tx, tz), TEST_M + 0.8 * ARRIVE_M, -std::f64::consts::FRAC_PI_2, 0.0);
            sees(&mut f, h, &fam, None);
            decide(&mut f, &w, &flora, h);
            let m = mem(&f, h);
            if m.committed || m.target.is_none() {
                ended = Some(k);
                break;
            }
        }
        let m = mem(&f, h);
        let k = ended.unwrap_or_else(|| panic!("commits {commits}: the test never ended in {} ticks: {m:?}", whole + 3));
        assert!(k as f64 * DT >= WATCH_S + RUSH_S - 2.0 * DT, "commits {commits}: it ends after the watch and the rush, not at tick {k}");
        if commits {
            assert!(m.committed && m.target.is_some_and(|t| fam.contains(&t)), "worth it: committed: {m:?}");
            assert_eq!(f.ledger.hound_test_commits, 1);
            continue;
        }
        assert!(m.target.is_none() && !m.committed && m.test == TestPhase::None, "not worth it: no test in hand: {m:?}");
        assert!(fam.iter().all(|&id| m.shuns(id, f.tick)), "the family shunned: {m:?}");
        assert_eq!((m.gave_up_tick, f.ledger.hound_give_ups), (f.tick, 1), "the give-up stamped and counted");
        // Its rest over, its search runs; the family is not tested again in the shun.
        f.tick += cubarium_voxel::ticks_at_least_one(REST_S) + 1;
        sees(&mut f, h, &fam, None);
        decide(&mut f, &w, &flora, h);
        let m = mem(&f, h);
        assert!(m.target.is_none(), "no test taken up again: {m:?}");
        assert_eq!(f.ledger.hound_tests, 1, "one test only");
        assert_eq!(f.side().hound_teach[&h].held, "search", "after the rest, the search runs");
    }
}

/// **Requirement 4: a member worth it that bolts or strays is taken at once**, from the
/// watch (the state the band now reaches), before `test_watch_s`: committed, and counted as
/// a test's commitment.
#[test]
fn a_member_worth_it_that_bolts_or_strays_is_taken_at_once_from_the_watch() {
    for bolts in [true, false] {
        let (w, flora, mut f, h, fam) = family(f64::MIN);
        let (tid, tx, tz) = start_test(&mut f, &w, &flora, h, &fam);
        f.tick += 1;
        stand(&mut f, h, (tx, tz), TEST_M + 0.5 * ARRIVE_M, -std::f64::consts::FRAC_PI_2, 0.0);
        sees(&mut f, h, &fam, None);
        decide(&mut f, &w, &flora, h);
        assert_eq!(mem(&f, h).test, TestPhase::Watch, "bolts {bolts}: arrived, it watches");
        f.tick += 1;
        if bolts {
            // Running east, straight away from the hound to its west.
            place(&mut f, tid, tx, tz, EAST);
            sees(&mut f, h, &fam, Some(tid));
        } else {
            // Off on its own, farther than `group_m` from any kin.
            place(&mut f, tid, tx + GROUP_M + 2.0, tz, EAST);
            sees(&mut f, h, &fam, None);
        }
        decide(&mut f, &w, &flora, h);
        let m = mem(&f, h);
        assert!(m.committed && m.target == Some(tid), "bolts {bolts}: taken at once: {m:?}");
        assert_eq!(f.ledger.hound_test_commits, 1);
    }
}

/// **Requirement 4: a committed chase is untouched.** A hound that committed to a family
/// member at its rush's end (the family standing together, nobody bolting) and stands in the
/// stop band is a chase: it stays committed to that member and never becomes a watch.
#[test]
fn a_committed_chase_standing_in_the_stop_band_is_never_a_watch() {
    let (w, flora, mut f, h, fam) = family(f64::MIN);
    // The chase itself does not give up here (it is held in place by the case).
    if let Some(p) = f.config_mut().founders[CH.index()].pack.as_mut() {
        p.tactics.give_up_value = f64::MIN;
        p.tactics.give_up_stall_s = f64::MAX;
    }
    let (_, tx, tz) = start_test(&mut f, &w, &flora, h, &fam);
    let whole = cubarium_voxel::ticks_at_least_one(WATCH_S) + cubarium_voxel::ticks_at_least_one(RUSH_S);
    for _ in 0..=whole + 3 {
        f.tick += 1;
        stand(&mut f, h, (tx, tz), TEST_M + 0.5 * ARRIVE_M, -std::f64::consts::FRAC_PI_2, 0.0);
        sees(&mut f, h, &fam, None);
        decide(&mut f, &w, &flora, h);
        if mem(&f, h).committed {
            break;
        }
    }
    let m = mem(&f, h);
    assert!(m.committed, "fixture: committed at the rush's end: {m:?}");
    let tid = m.target;
    for k in 0..4 {
        f.tick += 1;
        stand(&mut f, h, (tx, tz), TEST_M + 0.5 * ARRIVE_M, -std::f64::consts::FRAC_PI_2, 0.0);
        sees(&mut f, h, &fam, None);
        decide(&mut f, &w, &flora, h);
        let m = mem(&f, h);
        assert!(m.committed && m.target == tid, "sample {k}: the chase goes on: {m:?}");
        assert_ne!(m.test, TestPhase::Watch, "sample {k}: a chase is no watch: {m:?}");
    }
}

/// **Probe (report only): an approach whose point the hound cannot reach.** A bottomless
/// hole (3 m by 2 m, every layer air) lies over the approach's point, `test_m` short of the
/// calf on the hound's line, wider than the route graph's search around that point, so the
/// walk is straight at it; the family stands beyond, reachable around the hole and in sight
/// across it. The test taken (one sample), the world is stepped for real: the test should get
/// past its approach (a watch, a commit or a break-off) within `PROBE_S`, many times
/// `test_watch_s + test_rush_s` and the senses' `subject_lost_s`.
///
/// FAILS TODAY (f9de97fd), so ignored: the hound walks to the hole's edge and stands there,
/// 5.5 m off the calf (beyond `test_m + arrive_m` = 5 m), seeing it every tick, its test in
/// the approach for the whole 30 s; the approach has no time limit or stall give-up. Control:
/// with no hole the same hound reaches the watch at 5.0 m in 2.75 s.
#[test]
#[ignore = "VH-STILL finding: an unreachable approach point holds the test in its approach for good"]
fn an_approach_whose_point_cannot_be_reached_still_ends_the_test() {
    const PROBE_S: f64 = 30.0;
    let mut w = arena(9);
    // Columns 11.0..14.0 m, rows 7.0..9.0 m: no ground.
    for x in 44..56i64 {
        for z in 28..36u32 {
            for y in 0..=SURFACE_Y {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Air });
            }
        }
    }
    let mut flora = Flora::new(FloraConfig::default());
    let mut f = Fauna::new(config(f64::MAX));
    let h = hound(&mut f, &w, 8.0);
    let fam = [
        strider(&mut f, &w, false, 16.0, MID_Z - 1.5),
        strider(&mut f, &w, true, 16.5, MID_Z),
        strider(&mut f, &w, false, 16.0, MID_Z + 1.5),
    ];
    let (tid, tx, tz) = start_test(&mut f, &w, &flora, h, &fam);
    let steps = (PROBE_S / DT).round() as u64;
    let mut ended = false;
    for _ in 0..steps {
        f.step_with(&w, &mut flora, 1);
        let m = mem(&f, h);
        if m.test != TestPhase::Approach || m.target != Some(tid) {
            ended = true;
            break;
        }
    }
    let a = animal(&f, h);
    let d = ((a.pose.x - tx).powi(2) + (a.pose.z - tz).powi(2)).sqrt();
    let sighted = f.percept(h).and_then(|p| p.track(tid)).map(|t| t.tick);
    assert!(ended, "after {PROBE_S} s still in the approach at ({:.2}, {:.2}), {d:.2} m off its target (last seen tick {sighted:?}, now {}): {:?}", a.pose.x, a.pose.z, f.tick, mem(&f, h));
}
