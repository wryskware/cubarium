//! **VH-TACTICS law tests** (`design/behaviour-ai-2026-10-11.md` §7, §11.2, §11.4, §11.5; the
//! brief `design/handoffs/vh-tactics-2026-10-12.md`, "Checks").
//!
//! Mechanisms on hand-built fixtures. Every number a case relies on is read from the config (or
//! set by the case); no tuned default, ratio, verdict or hash is asserted. Nothing steps past a
//! few hundred ticks.


#[path = "predation_fixture.rs"]
#[allow(dead_code)]
mod fixture;

#[path = "vh_idle_tests.rs"]
mod vh_idle;

#[path = "bonds_patrol_tests.rs"]
mod bonds_patrol;

#[path = "bonds_patrol_indep_tests.rs"]
mod bonds_patrol_indep;

#[path = "bonds_meat_indep_tests.rs"]
mod bonds_meat_indep;

#[path = "bonds_eat_indep_tests.rs"]
mod bonds_eat_indep;
#[path = "bonds_pupfollow_indep_tests.rs"]
mod bonds_pupfollow_indep;

#[path = "bonds_pupflee_indep_tests.rs"]
mod bonds_pupflee_indep;

#[path = "bonds_gorge_indep2_tests.rs"]
mod bonds_gorge_indep2;
#[path = "bonds_pupflee_tests.rs"]
mod bonds_pupflee;

#[path = "bonds_pupfollow_tests.rs"]
mod bonds_pupfollow;

#[path = "bonds_batch2_tests.rs"]
mod bonds_batch2;

#[path = "bonds_batch3_tests.rs"]
mod bonds_batch3;

// BONDS-ODOUR: the pup alarm and the meeting ladder by pack odour, whole ticks.
#[path = "bonds_odour_scene_tests.rs"]
mod bonds_odour_scene;

// BONDS-INDEP5: the independent pass over STAY, BATCH2, RESOLVE, CHASE and BATCH3.
#[path = "bonds_indep5_tests.rs"]
mod bonds_indep5;

// BONDS-RIVAL: a meeting goes on until one side yields, also at a carcass.
#[path = "bonds_rival_tests.rs"]
mod bonds_rival;

// BONDS-INDEP6: the independent pass over the pack odour (BONDS-ODOUR, BONDS-ODOUR2).
#[path = "bonds_indep6_tests.rs"]
mod bonds_indep6;

// BONDS-INDEP7: the independent pass over Veilhounds at one carcass and after the meeting.
#[path = "bonds_indep7_tests.rs"]
mod bonds_indep7;

// BONDS-THIRD: only the rival's pack is on the other side.
#[path = "bonds_third_tests.rs"]
mod bonds_third;

// VH-POINTS: a catch in a won chase, more than one rival kept off, howl walks off foreign ground.
#[path = "vh_points_tests.rs"]
mod vh_points;

// VH-POINTS-INDEP: the independent pass over the three VH-POINTS rules.
#[path = "vh_points_indep_tests.rs"]
mod vh_points_indep;

use super::*;
use crate::controller::Actions;
use crate::perception::{Percept, SIGHT, Track, class, posture};
use crate::{Activity, Fauna, FaunaConfig, Founder, StartingStores, StrikePhase};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Flora, FloraConfig, Site};
use fixture::{EAST, SURFACE_Y, VOXEL_M, WEST, animal, animal_mut, drive, hunting_config, introduce, place};

const CH: Founder = Founder::Chorister;
const LS: Founder = Founder::Loftstrider;

// ------------------------------------------------------------------ fixture

/// Arena columns and rows (0.25 m voxels): 32 m around the ring, 16 m deep.
const W: u32 = 128;
const D: u32 = 64;
const RING: f64 = W as f64 * VOXEL_M;
/// The arena's middle row, metres.
const MID_Z: f64 = D as f64 * VOXEL_M / 2.0;

/// A flat soil arena, the day clock off.
fn arena(seed: u64) -> World {
    let mut w = World::empty(VoxelConfig {
        width: W,
        height: 10,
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

/// A rock wall `rise` voxels over the plain, on columns `x0..=x1`, rows `z0..=z1`.
fn wall(w: &mut World, (x0, x1): (i64, i64), (z0, z1): (u32, u32), rise: u32) {
    for x in x0..=x1 {
        for z in z0..=z1 {
            for y in SURFACE_Y + 1..=SURFACE_Y + rise {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Rock });
            }
        }
    }
}

/// Every lineage awake; the prey with no dodge, flight or ground response (they stand where
/// a case puts them).
fn config() -> FaunaConfig {
    let mut c = hunting_config();
    for f in Founder::ALL {
        c.founders[f.index()].active = Activity::Always;
    }
    c.founders[LS.index()].agility = 0.0;
    c.founders[LS.index()].vigilance.mode = crate::VigilMode::None;
    c
}

fn tac(f: &Fauna) -> Tactics {
    f.config.founder(CH).pack.expect("the Veilhound's pack table").tactics
}

/// A Veilhound pack of `n` founded on the arena (its den at the west end), every member under
/// its heuristic, hungry, placed by the case. Returns the hounds' ids, lowest first.
fn pack(f: &mut Fauna, w: &World, n: usize) -> Vec<u64> {
    let den = Site { x: 4, y: SURFACE_Y, z: D / 2 };
    f.found_group(w, den, CH, fixture::HUNTING, 0.0, n).first().copied().expect("a Veilhound pack");
    f.set_births_enabled(false);
    f.world_geometry = Some((RING, VOXEL_M));
    let teachers = f.config.teachers;
    let mut ids: Vec<u64> = f.animals().iter().filter(|a| a.founder == Some(CH) && crate::test_social::founded_hound(a)).map(|a| a.id).collect();
    ids.sort_unstable();
    for &id in &ids {
        f.controllers.set(id, crate::controller::heuristic(CH, teachers));
        animal_mut(f, id).eating = true;
    }
    ids
}

/// A loftstrider at `(x, z)` facing `heading`: grown (`young` false) or a calf of a fifth of
/// the grown body. It stands (no controller steps it).
fn strider(f: &mut Fauna, w: &World, young: bool, x: f64, z: f64, heading: f64) -> u64 {
    let id = introduce(f, w, LS, StartingStores::FULL);
    if young {
        let max = f.config.founder(LS).core.body_max;
        animal_mut(f, id).body = 0.2 * max;
    }
    place(f, id, x, z, heading);
    drive(f, id, 0.0, false);
    id
}

fn index(f: &Fauna, id: u64) -> usize {
    f.animals().iter().position(|a| a.id == id).expect("a live body")
}

fn length(f: &Fauna, id: u64) -> f64 {
    crate::body_of(&f.config, &animal(f, id)).expect("a body").length_m
}

/// What a hound `me` sees of body `id` now: a sight track as the senses would write it.
fn seen(f: &Fauna, me: u64, id: u64, cls: u8) -> Track {
    let (m, o) = (animal(f, me), animal(f, id));
    let (dx, dz) = crate::pose::wrapped_delta(m.pose.x, m.pose.z, o.pose.x, o.pose.z, cubarium_voxel::WrapM::ring(RING, f64::INFINITY));
    Track {
        known: true,
        id,
        lineage: o.founder.expect("a lineage").index() as u8,
        class: cls,
        modes: SIGHT,
        x: o.pose.x,
        z: o.pose.z,
        y_m: o.pose.y_m,
        site: (o.site.x, o.site.y, o.site.z),
        grounded: true,
        d_m: (dx * dx + dz * dz).sqrt(),
        size_m: length(f, id),
        tick: f.tick,
        heading: o.pose.heading_rad,
        posture: posture::ACTIVE,
        ..Track::default()
    }
}

/// Hound `me`'s record holds exactly `tracks` (its senses fixed by the case).
fn set_percept(f: &mut Fauna, me: u64, tracks: &[Track]) {
    let mut p = Percept::default();
    p.tracks[..tracks.len()].copy_from_slice(tracks);
    p.n = tracks.len() as u8;
    p.tick = f.tick;
    f.side_mut(|s| { s.percepts.insert(me, p); });
}

/// Hound `me` sees exactly `bodies` now (`(id, class)`), as they stand.
fn sees(f: &mut Fauna, me: u64, bodies: &[(u64, u8)]) {
    let tracks: Vec<Track> = bodies.iter().map(|&(id, c)| seen(f, me, id, c)).collect();
    set_percept(f, me, &tracks);
}

/// One sample of hound `me`'s tactic, over a still held action.
fn decide(f: &mut Fauna, w: &World, flora: &Flora, me: u64) -> Actions {
    let i = index(f, me);
    f.lane(|cx| tactic(cx, i, &w.view(), &flora.view(), false, 1.0, Actions::REST, None)).expect("a pack body samples")
}

/// A hand-built track for the pure rules: lineage `l`, length `size`, at `(x, z)` facing
/// `heading`, seen.
fn tr(id: u64, l: Founder, cls: u8, size: f64, (x, z): (f64, f64), heading: f64) -> Track {
    Track { known: true, id, lineage: l.index() as u8, class: cls, modes: SIGHT, x, z, grounded: true, size_m: size, heading, ..Track::default() }
}

fn hound_me(f: &Fauna, x: f64, z: f64) -> Me {
    Me { x, z, len: f.config.founder(CH).adult_length_m, wound: 0.0, hunger: 0.5, spent: 0.0, body: f.config.founder(CH).core.body_max, usable: f64::INFINITY }
}

fn norm((x, z): (f64, f64)) -> f64 {
    (x * x + z * z).sqrt()
}

fn dist(a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dz) = crate::pose::wrapped_delta(a.0, a.1, b.0, b.1, cubarium_voxel::WrapM::ring(RING, f64::INFINITY));
    (dx * dx + dz * dz).sqrt()
}

/// The bearing from `a` to `b`, radians from `+z` toward `+x`.
fn bearing(a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dz) = crate::pose::wrapped_delta(a.0, a.1, b.0, b.1, cubarium_voxel::WrapM::ring(RING, f64::INFINITY));
    dx.atan2(dz)
}

// ------------------------------------------------------------------ encircle (§7, Escobedo)

/// The encircle knobs and a grown loftstrider at bay, as a hound judges it: `dc` and `da`.
fn ring_of(f: &Fauna) -> (Tactics, f64, f64, f64) {
    let t = tac(f);
    let size = f.config.founder(LS).adult_length_m;
    let target = tr(1, LS, class::PREY, size, (0.0, 0.0), 0.0);
    let s = Assess { kicker: true, ..Assess::default() };
    let dc = safe_m(&t, &target, &s, &Hound::default(), 0);
    (t, dc, t.da_factor * dc, t.kick_reach_fraction * size)
}

/// **The two forces, apart** (§7; Astra review #10: `da` is where repulsion switches on, not
/// a gap to keep): outside `da` a hound only approaches, at most at full pace and never past
/// the target; inside `dc` it backs off; inside `da` a packmate within `da` of the target
/// pushes it away from that packmate, one beyond `da` of the target does not.
#[test]
fn encircle_approaches_to_dc_and_repels_only_inside_da() {
    let f = Fauna::new(config());
    let (t, dc, da, _) = ring_of(&f);
    let target = (10.0, 8.0);
    let v = |me: (f64, f64), others: &[(f64, f64)]| {
        encircle_velocity(me, target, others, dc, da, &t, 1.0, cubarium_voxel::WrapM::ring(RING, f64::INFINITY))
    };
    // Far out, with a packmate beside it: the approach alone, at full pace, straight in.
    let far = (target.0 - (da + t.approach_band_m + 3.0), target.1);
    let beside = (far.0, far.1 + 0.3);
    let u = v(far, &[beside]);
    assert!((norm(u) - 1.0).abs() < 1e-9, "full pace far out: {u:?}");
    assert!(u.0 > 0.0 && u.1.abs() < 1e-9, "straight at the target, the packmate ignored: {u:?}");
    // Bounded: from anywhere on a line through the target, the approach never exceeds full
    // pace and points back out once inside dc.
    for k in 1..=40 {
        let d = 0.05 * f64::from(k) * (da + 2.0 * t.approach_band_m);
        let u = v((target.0 - d, target.1), &[]);
        assert!(norm(u) <= 1.0 + 1e-9, "bounded at {d}");
        if d < dc - 1e-9 {
            assert!(u.0 < 0.0, "inside dc ({d} < {dc}) it backs off: {u:?}");
        } else if d > dc + 1e-9 {
            assert!(u.0 > 0.0, "outside dc ({d} > {dc}) it closes: {u:?}");
        }
    }
    // Inside da: a packmate within da of the target pushes it away from that packmate.
    let me = (target.0 - 0.5 * (dc + da), target.1);
    let alone = v(me, &[]);
    let mate = (target.0 - 0.5 * (dc + da), target.1 + 0.4 * dc);
    let pushed = v(me, &[mate]);
    let push = (pushed.0 - alone.0, pushed.1 - alone.1);
    let away = (me.0 - mate.0, me.1 - mate.1);
    assert!(push.0 * away.0 + push.1 * away.1 > 0.0, "repelled away from the packmate: {push:?}");
    // A packmate beyond da of the target does not repel, however near the hound.
    let outside = (target.0 - (da + 0.5), target.1 + 0.1);
    assert!(dist(outside, target) > da);
    assert_eq!(v(me, &[outside]), alone, "a body beyond da of the target does not repel");
}

/// Integrate hounds under the encircle field (the chase's own step: standing under
/// `still_pace`, else at most full pace for one controller period). Returns the positions
/// after `samples` and the nearest any hound came to the target.
fn settle(f: &Fauna, start: &[(u64, (f64, f64))], target: (f64, f64), guards: &[(f64, f64)], samples: usize) -> (Vec<(f64, f64)>, f64) {
    let (t, dc, da, _) = ring_of(f);
    let m = f.config.manifest(CH);
    let step = m.cruise_m_per_s * m.controller_period_s;
    let mut at: Vec<(f64, f64)> = start.iter().map(|s| s.1).collect();
    let mut nearest = f64::INFINITY;
    for _ in 0..samples {
        let now = at.clone();
        for (k, &(id, _)) in start.iter().enumerate() {
            let others: Vec<(f64, f64)> = now.iter().enumerate().filter(|(j, _)| *j != k).map(|(_, p)| *p).chain(guards.iter().copied()).collect();
            let v = encircle_velocity(now[k], target, &others, dc, da, &t, side_of(id), cubarium_voxel::WrapM::ring(RING, f64::INFINITY));
            let s = norm(v);
            if s >= t.still_pace {
                let go = s.min(1.0) * step;
                at[k] = (now[k].0 + v.0 / s * go, now[k].1 + v.1 / s * go);
            }
            nearest = nearest.min(dist(at[k], target));
        }
    }
    (at, nearest)
}

/// **N hounds around a standing target settle outside kick reach without overlapping** (§7),
/// from an asymmetric start (all from one side, within a narrow arc) and with a grown kin
/// standing to one side: the approach is bounded (no hound ever comes inside the kick's reach
/// as judged), the bodies end apart, the ring spreads from its arc, and the hounds come to
/// stand (none still moves after the field has settled).
#[test]
fn n_hounds_around_a_standing_target_settle_outside_kick_reach_without_overlapping() {
    let f = Fauna::new(config());
    let (t, dc, da, reach) = ring_of(&f);
    let hound_r = f.config.founder(CH).body_at(f.config.founder(CH).core.body_max).footprint_radius();
    let target = (16.0, 8.0);
    let guard = (target.0 + 0.6 * dc, target.1 + 0.8 * dc);
    for n in 2..=4usize {
        // All from the west, within 30°, 8 m out.
        let start: Vec<(u64, (f64, f64))> = (0..n)
            .map(|k| {
                let a = -FRAC_PI_2 + (k as f64 - 0.5 * (n - 1) as f64) * (30f64.to_radians() / n as f64);
                (100 + k as u64, (target.0 + 8.0 * a.sin(), target.1 + 8.0 * a.cos()))
            })
            .collect();
        let spread0 = arc(&start.iter().map(|s| s.1).collect::<Vec<_>>(), target);
        let (end, nearest) = settle(&f, &start, target, &[guard], 400);
        assert!(nearest >= reach, "{n} hounds: the approach is bounded outside the kick's reach ({nearest} < {reach})");
        for (k, p) in end.iter().enumerate() {
            let d = dist(*p, target);
            assert!(d >= reach && d <= da + t.approach_band_m, "{n} hounds: hound {k} rests in the ring ({d}; reach {reach}, da {da})");
            for q in &end[k + 1..] {
                assert!(dist(*p, *q) >= 2.0 * hound_r, "{n} hounds: bodies apart ({} < {})", dist(*p, *q), 2.0 * hound_r);
            }
        }
        assert!(arc(&end, target) > spread0, "{n} hounds: the ring spreads from its arc");
        // Settled: another round of samples moves nobody.
        let again: Vec<(u64, (f64, f64))> = start.iter().zip(&end).map(|(s, p)| (s.0, *p)).collect();
        let (after, _) = settle(&f, &again, target, &[guard], 1);
        assert_eq!(after, end, "{n} hounds stand once settled");
    }
}

/// The widest angular gap left uncovered around `target`, subtracted from a full turn: how
/// far round the target the bodies spread.
fn arc(ps: &[(f64, f64)], target: (f64, f64)) -> f64 {
    let mut a: Vec<f64> = ps.iter().map(|p| bearing(target, *p).rem_euclid(TAU)).collect();
    a.sort_by(f64::total_cmp);
    let mut widest = TAU - (a[a.len() - 1] - a[0]);
    for w in a.windows(2) {
        widest = widest.max(w[1] - w[0]);
    }
    TAU - widest
}

/// **Symmetric hounds part** (§11.5's per-hound side as a tie-break): two hounds on the same
/// line to the target, one behind the other, with opposite sides, end on different sides of
/// that line; and the tie-break fades once they stand apart (no endless circling).
#[test]
fn hounds_on_one_line_part_by_their_sides() {
    let f = Fauna::new(config());
    let (_, _, da, _) = ring_of(&f);
    let ids: Vec<u64> = (1..64).collect();
    let a = *ids.iter().find(|&&i| side_of(i) > 0.0).unwrap();
    let b = *ids.iter().find(|&&i| side_of(i) < 0.0).unwrap();
    let target = (16.0, 8.0);
    let start = [(a, (target.0 - 0.9 * da, target.1)), (b, (target.0 - 0.9 * da - 0.3, target.1))];
    let (end, _) = settle(&f, &start, target, &[], 400);
    assert!(end[0].1 != target.1 && end[1].1 != target.1);
    assert!((end[0].1 - target.1).signum() != (end[1].1 - target.1).signum(), "they part to either side: {end:?}");
}

// ------------------------------------------------------------------ cut off (§4.2, §11.5)

/// **A cut-off point lies between the target and its nearest defender**, outside the reach
/// of both, `cut_fraction` along the safe stretch when that point is accepted; across the
/// ring's seam too.
#[test]
fn a_cut_off_point_lies_between_the_target_and_its_defender_outside_both_reaches() {
    let f = Fauna::new(config());
    let t = tac(&f);
    let (t_safe, d_safe) = (1.0, 1.5);
    for (calf, adult) in [((10.0, 8.0), (16.0, 10.0)), ((RING - 1.0, 4.0), (3.0, 5.0))] {
        let p = cut_off_point(calf, adult, t_safe, d_safe, t.cut_fraction, cubarium_voxel::WrapM::ring(RING, f64::INFINITY), &mut |_| true).expect("a safe stretch");
        let (l, a, b) = (dist(calf, adult), dist(calf, p), dist(p, adult));
        assert!((a + b - l).abs() < 1e-9, "on the line between them: {a} + {b} vs {l}");
        assert!(a >= t_safe - 1e-9 && b >= d_safe - 1e-9, "outside both reaches: {a}, {b}");
        assert!((0.0..RING).contains(&p.0), "on the ring: {p:?}");
        let want = t_safe + t.cut_fraction * (l - t_safe - d_safe);
        assert!((a - want).abs() < 1e-9, "cut_fraction along the safe stretch");
    }
}

/// **Reachable and safe, or none** (§11.5): a point the check rejects is passed over for the
/// next safe point along the line; with every point rejected, or no safe stretch (the
/// defender's reach meets the target's), there is no cut-off point.
#[test]
fn a_cut_off_point_that_fails_the_check_is_passed_over_and_none_is_none() {
    let f = Fauna::new(config());
    let t = tac(&f);
    let (calf, adult) = ((10.0, 8.0), (18.0, 8.0));
    let first = cut_off_point(calf, adult, 1.0, 1.0, t.cut_fraction, cubarium_voxel::WrapM::ring(RING, f64::INFINITY), &mut |_| true).unwrap();
    let mut tried = Vec::new();
    let other = cut_off_point(calf, adult, 1.0, 1.0, t.cut_fraction, cubarium_voxel::WrapM::ring(RING, f64::INFINITY), &mut |p| {
        tried.push(p);
        dist(p, first) > 1e-6
    })
    .expect("another safe point");
    assert!(dist(other, first) > 1e-6 && tried.len() >= 2);
    assert!(dist(calf, other) >= 1.0 - 1e-9 && dist(other, adult) >= 1.0 - 1e-9);
    assert_eq!(cut_off_point(calf, adult, 1.0, 1.0, t.cut_fraction, cubarium_voxel::WrapM::ring(RING, f64::INFINITY), &mut |_| false), None, "none accepted");
    assert_eq!(cut_off_point(calf, adult, 5.0, 4.0, t.cut_fraction, cubarium_voxel::WrapM::ring(RING, f64::INFINITY), &mut |_| true), None, "no safe stretch");
}

// ------------------------------------------------------------------ intercept (§4.2, §11.5)

/// **A feasible interception** (§11.5, tested apart from failed ones): a target crossing the
/// hound's front slower than it is met where both arrive together, within the lead.
#[test]
fn a_feasible_interception_meets_the_target_where_both_arrive_together() {
    let f = Fauna::new(config());
    let t = tac(&f);
    let speed = 2.0;
    let me = (10.0, 8.0);
    let target = (14.0, 4.0);
    let vel = (0.0, 1.0);
    let (p, lead) = intercept_point(me, target, vel, speed, t.lead_max_s, t.lead_min_s, cubarium_voxel::WrapM::ring(RING, f64::INFINITY), &mut |_| true).expect("feasible");
    assert!(lead > 0.0 && lead <= t.lead_max_s);
    assert!((dist(p, (target.0 + vel.0 * lead, target.1 + vel.1 * lead))) < 1e-9, "where the target will be");
    assert!((dist(me, p) - speed * lead).abs() < 1e-6, "where the hound gets in the same time");
}

/// **Failed interceptions**: a faster target running straight away cannot be headed off; a
/// meeting beyond `lead_max_s` is not taken; terrain that blocks the target's line halves the
/// lead (replanned) to a point it can reach, and blocking every lead down to `lead_min_s`
/// fails it.
#[test]
fn failed_interceptions_return_none_and_a_blocked_lead_is_replanned_shorter() {
    let f = Fauna::new(config());
    let t = tac(&f);
    let me = (10.0, 8.0);
    // Faster and moving away.
    assert_eq!(intercept_point(me, (12.0, 8.0), (3.0, 0.0), 2.0, t.lead_max_s, t.lead_min_s, cubarium_voxel::WrapM::ring(RING, f64::INFINITY), &mut |_| true), None);
    // Too far ahead for the lead.
    let far = (10.0 + 3.0 * t.lead_max_s * 2.0, 8.0);
    assert_eq!(intercept_point(me, far, (0.0, 0.5), 2.0, t.lead_max_s, t.lead_min_s, cubarium_voxel::WrapM::ring(RING, f64::INFINITY), &mut |_| true), None);
    // A wall across the target's line: the lead halves to a point short of it.
    let target = (14.0, 4.0);
    let vel = (0.0, 1.0);
    let (open, lead) = intercept_point(me, target, vel, 2.0, t.lead_max_s, t.lead_min_s, cubarium_voxel::WrapM::ring(RING, f64::INFINITY), &mut |_| true).unwrap();
    let wall_z = 0.5 * (target.1 + open.1);
    let (short, l2) = intercept_point(me, target, vel, 2.0, t.lead_max_s, t.lead_min_s, cubarium_voxel::WrapM::ring(RING, f64::INFINITY), &mut |p| p.1 < wall_z).expect("replanned");
    assert!(l2 < lead && short.1 < wall_z, "a shorter lead short of the wall");
    assert_eq!(intercept_point(me, target, vel, 2.0, t.lead_max_s, t.lead_min_s, cubarium_voxel::WrapM::ring(RING, f64::INFINITY), &mut |_| false), None, "every lead blocked");
}


// ------------------------------------------------------------------ target choice (§4.3)

/// The hound at `(15, 2)` assesses `t` among `prey` with no packmates at hand.
fn value_of(f: &Fauna, t: &Track, prey: &[Track]) -> Assess {
    let pk = f.config.founder(CH).pack.unwrap();
    assess(&f.config, &tac(f), &pk, &hound_me(f, 15.0, 2.0), &Hound::default(), t, prey, &[], 0, cubarium_voxel::WrapM::ring(RING, f64::INFINITY))
}

/// **With config weights an isolated calf outscores a guarded one** (§7): two calves the same
/// distance from the hound, one alone, one with grown kin beside it; and the more of them, and
/// the more face the hound, the less the guarded calf is worth.
#[test]
fn an_isolated_calf_outscores_a_guarded_one() {
    let f = Fauna::new(config());
    let adult = f.config.founder(LS).adult_length_m;
    let calf_len = 0.5 * tac(&f).young_length_fraction * adult;
    let hound = (15.0, 2.0);
    let lone = tr(1, LS, class::PREY, calf_len, (10.0, 8.0), 0.0);
    let calf = tr(2, LS, class::PREY, calf_len, (20.0, 8.0), 0.0);
    let away = |id, at: (f64, f64)| tr(id, LS, class::PREY, adult, at, bearing(hound, at));
    let toward = |id, at: (f64, f64)| tr(id, LS, class::PREY, adult, at, bearing(at, hound));
    let g = tac(&f).guard_m;
    let (g1, g2) = ((20.0 + 0.4 * g, 8.0), (20.0, 8.0 + 0.4 * g));
    let alone = value_of(&f, &lone, &[lone, calf, away(3, g1), away(4, g2)]);
    let one = value_of(&f, &calf, &[lone, calf, away(3, g1)]);
    let two = value_of(&f, &calf, &[lone, calf, away(3, g1), away(4, g2)]);
    let facing = value_of(&f, &calf, &[lone, calf, toward(3, g1), toward(4, g2)]);
    assert!(alone.young && two.young && alone.guards == 0 && two.guards == 2);
    assert!(alone.p_kill > one.p_kill && one.p_kill > two.p_kill, "numbers: {} > {} > {}", alone.p_kill, one.p_kill, two.p_kill);
    assert!(two.p_kill > facing.p_kill, "adults facing the hound: {} > {}", two.p_kill, facing.p_kill);
    assert!(alone.value > two.value && two.value > facing.value, "values {} > {} > {}", alone.value, two.value, facing.value);
    assert!(alone.risk <= two.risk && two.risk <= facing.risk, "risk rises with kickers about it, more facing the hound");
}

/// **A lame adult outscores a sound one** (§7); a bigger body and a body standing facing the
/// hound score lower, one running away from it higher.
#[test]
fn a_lame_adult_outscores_a_sound_one() {
    let f = Fauna::new(config());
    let adult = f.config.founder(LS).adult_length_m;
    let hound = (15.0, 2.0);
    let (a, b) = ((10.0, 8.0), (20.0, 8.0));
    let sound = tr(1, LS, class::PREY, adult, a, bearing(hound, a));
    let lame = Track { lame: true, ..tr(2, LS, class::PREY, adult, b, bearing(hound, b)) };
    let s = value_of(&f, &sound, &[sound, lame]);
    let l = value_of(&f, &lame, &[sound, lame]);
    assert!(l.lame && !s.lame && l.p_kill > s.p_kill && l.value > s.value, "lame {} > sound {}", l.value, s.value);
    // Running away from the hound: easier. Facing it: harder.
    let running = value_of(&f, &Track { moving: true, ..sound }, &[sound, lame]);
    let facing = value_of(&f, &Track { heading: bearing(a, hound), ..sound }, &[sound, lame]);
    assert!(running.fleeing && running.p_kill > s.p_kill);
    assert!(facing.facing == 1 && facing.p_kill < s.p_kill);
    // Still, facing the hound: at bay, not resting.
    let bay = value_of(&f, &Track { heading: bearing(a, hound), posture: posture::REST, ..sound }, &[sound, lame]);
    assert!(bay.at_bay && bay.p_kill == facing.p_kill, "a still adult facing the pack is not taken as resting");
    let asleep = value_of(&f, &Track { posture: posture::ASLEEP, ..sound }, &[sound, lame]);
    assert!(asleep.p_kill > s.p_kill);
    // A bigger body is harder to pull down.
    let big = value_of(&f, &Track { size_m: 1.5 * adult, ..sound }, &[sound, lame]);
    assert!(big.p_one < s.p_one);
}

// ------------------------------------------------------------------ giving up (§4.3)

/// **A hound gives up when its wound passes the configured threshold** (§7), and on each of
/// the other reasons by its own knob: winded, stalled, the value under `give_up_value`.
#[test]
fn the_give_up_rule_reads_its_own_wound_stamina_stall_and_value() {
    let f = Fauna::new(config());
    let t = tac(&f);
    let ok = Me { wound: 0.0, spent: 0.0, ..hound_me(&f, 0.0, 0.0) };
    let v = t.give_up_value + 1.0;
    assert_eq!(give_up(&t, &ok, v, 0.0), None);
    assert_eq!(give_up(&t, &Me { wound: t.give_up_wound - 1e-9, ..ok }, v, 0.0), None, "just under the wound threshold");
    assert_eq!(give_up(&t, &Me { wound: t.give_up_wound, ..ok }, v, 0.0), Some(GiveUp::Wound));
    assert_eq!(give_up(&t, &Me { spent: t.give_up_spent, ..ok }, v, 0.0), Some(GiveUp::Winded));
    assert_eq!(give_up(&t, &ok, v, t.give_up_stall_s), Some(GiveUp::Stalled));
    assert_eq!(give_up(&t, &ok, t.give_up_value - 1e-9, 0.0), Some(GiveUp::Value));
    // A wound raises the risk it reads: the same target is worth less to a wounded hound.
    let pk = f.config.founder(CH).pack.unwrap();
    let adult = f.config.founder(LS).adult_length_m;
    let target = tr(1, LS, class::PREY, adult, (10.0, 8.0), 0.0);
    let sound = assess(&f.config, &t, &pk, &ok, &Hound::default(), &target, &[target], &[], 0, cubarium_voxel::WrapM::ring(RING, f64::INFINITY));
    let hurt = assess(&f.config, &t, &pk, &Me { wound: 0.5 * t.give_up_wound, ..ok }, &Hound::default(), &target, &[target], &[], 0, cubarium_voxel::WrapM::ring(RING, f64::INFINITY));
    assert!(hurt.risk > sound.risk && hurt.value < sound.value);
}

// ------------------------------------------------------------------ the hunt cue (§2.1, §11.2)

/// A hearer's record of `tracks`, without a body (the cue rules read only the record).
fn hearer(tracks: &[Track]) -> (Fauna, u64) {
    hearer_of(tracks, true)
}

/// A lone founded hound whose percept holds `tracks`; with `bonded`, the caller (track id 50)
/// is its packmate by its bonds (BONDS stage 1: only a packmate's cue is followed). Returns
/// the fauna and the hearer's id.
fn hearer_of(tracks: &[Track], bonded: bool) -> (Fauna, u64) {
    let w = arena(7);
    let mut f = Fauna::new(config());
    f.world_geometry = Some((RING, VOXEL_M));
    pack(&mut f, &w, 1);
    let me = f.animals().iter().find(|a| a.founder == Some(CH)).expect("the hearer").id;
    if bonded {
        crate::test_social::tie(&mut f, me, 50, crate::bonds::BondKind::Companion);
    }
    set_percept(&mut f, me, tracks);
    (f, me)
}

/// **A hunt cue gives the hearer the caller's bearing only; it adopts the quarry only with
/// its own track on it and the caller seen heading at it** (§11.2).
#[test]
fn a_hunt_cue_is_adopted_only_with_the_hearers_own_track_and_the_caller_seen_heading_at_it() {
    let base = Fauna::new(config());
    let t = tac(&base);
    let lost = base.config.founder(CH).intent.subject_lost_s;
    let hl = base.config.founder(CH).adult_length_m;
    let calf_len = 0.5 * t.young_length_fraction * base.config.founder(LS).adult_length_m;
    let caller_at = (12.0, 8.0);
    let (q, other) = ((18.0, 8.0), (12.0, 14.0));
    let cue = crate::calls::CallRecord { kind: HUNT_CUE as u8, relation: crate::calls::PACKMATE, x: caller_at.0, z: caller_at.1, tick: 0, ..Default::default() };
    let caller = |heading: f64, modes: u8| Track { modes, ..tr(50, CH, class::KIN, hl, caller_at, heading) };
    let quarry = tr(60, LS, class::PREY, calf_len, q, 0.0);
    let bystander = tr(61, LS, class::PREY, calf_len, other, 0.0);
    let at_q = bearing(caller_at, q);
    // Its own track on the quarry, the caller seen heading at it: adopted.
    let (f, me) = hearer(&[caller(at_q, SIGHT), quarry, bystander]);
    assert_eq!(adopt_from_cue(&f, me, &cue, &t, lost, cubarium_voxel::WrapM::ring(RING, f64::INFINITY)), Some(60));
    // No track of its own on the quarry: nothing (the cue carries no subject; the bystander is
    // not where the caller heads).
    let (f, me) = hearer(&[caller(at_q, SIGHT), bystander]);
    assert_eq!(adopt_from_cue(&f, me, &cue, &t, lost, cubarium_voxel::WrapM::ring(RING, f64::INFINITY)), None);
    // The caller only heard, not seen: nothing.
    let (f, me) = hearer(&[caller(at_q, crate::perception::HEARING), quarry, bystander]);
    assert_eq!(adopt_from_cue(&f, me, &cue, &t, lost, cubarium_voxel::WrapM::ring(RING, f64::INFINITY)), None);
    // The caller seen heading elsewhere: the prey it heads at, if the hearer tracks it.
    let (f, me) = hearer(&[caller(bearing(caller_at, other), SIGHT), quarry, bystander]);
    assert_eq!(adopt_from_cue(&f, me, &cue, &t, lost, cubarium_voxel::WrapM::ring(RING, f64::INFINITY)), Some(61));
    // No packmate in sight where the cue came from: nothing.
    let far = crate::calls::CallRecord { x: caller_at.0 - 3.0 * t.cue_caller_m - 1.0, ..cue };
    let (f, me) = hearer(&[caller(at_q, SIGHT), quarry, bystander]);
    assert_eq!(adopt_from_cue(&f, me, &far, &t, lost, cubarium_voxel::WrapM::ring(RING, f64::INFINITY)), None);
    // BONDS stage 1: the caller seen heading at the quarry but not a packmate by the hearer's
    // bonds: nothing.
    let (f, me) = hearer_of(&[caller(at_q, SIGHT), quarry, bystander], false);
    assert_eq!(adopt_from_cue(&f, me, &cue, &t, lost, cubarium_voxel::WrapM::ring(RING, f64::INFINITY)), None);
}

// ------------------------------------------------------------------ scenes: the tactic itself

/// A pack of two on the arena, hound `h` at `(10, MID_Z)` facing east, its packmate far east;
/// a lone calf at `(16, MID_Z)`. Returns the world, plants, fauna, `[h, mate]` and the calf.
fn lone_calf_scene() -> (World, Flora, Fauna, [u64; 2], u64) {
    let w = arena(7);
    let flora = Flora::new(FloraConfig::default());
    let mut f = Fauna::new(config());
    let hs = pack(&mut f, &w, 2);
    place(&mut f, hs[0], 10.0, MID_Z, EAST);
    place(&mut f, hs[1], 28.0, MID_Z, WEST);
    let calf = strider(&mut f, &w, true, 16.0, MID_Z, EAST);
    (w, flora, f, [hs[0], hs[1]], calf)
}

/// Everything the tactic decided for hound `h` this sample: its action, memory, teacher label
/// and the calls it made.
fn decision(f: &Fauna, act: Actions, h: u64) -> String {
    format!("{act:?} {:?} {:?} {:?}", f.side().hounds.get(&h), f.side().hound_teach.get(&h), f.calls.iter().filter(|c| c.caller == h).collect::<Vec<_>>())
}

/// **Focal invariance** (§11.2, replacing "the pack never targets prey no member senses"):
/// with the hound's record and call history fixed, moving the bodies it does not sense — a
/// grown loftstrider and a calf beside it, its packmate — and pointing the pack's record at
/// one of them changed nothing it decides, sample after sample (BONDS stage 1: the record is
/// gone; the bodies alone are moved).
#[test]
fn moving_bodies_a_hound_does_not_sense_does_not_change_its_decision() {
    let (w, flora, mut f, [h, mate], calf) = lone_calf_scene();
    let near_adult = strider(&mut f, &w, false, 11.0, MID_Z + 2.5, WEST);
    let near_calf = strider(&mut f, &w, true, 9.0, MID_Z, EAST);
    let tracks = [seen(&f, h, calf, class::PREY)];
    let mut b = f.clone();
    place(&mut b, near_adult, 20.0, MID_Z - 4.0, EAST);
    place(&mut b, near_calf, 12.5, MID_Z + 1.0, WEST);
    place(&mut b, mate, 11.0, MID_Z - 1.0, EAST);
    // BONDS stage 1: there is no pack record to point at a body (its target and feast are the
    // hound's own state now), so only the bodies move.
    let period = cubarium_voxel::ticks_at_least_one(f.config.manifest(CH).controller_period_s);
    let mut decided = Vec::new();
    for sample in 0..8 {
        for x in [&mut f, &mut b] {
            set_percept(x, h, &tracks.map(|t| Track { tick: x.tick, ..t }));
            x.side_mut(|s| { s.percepts.entry(mate).or_default(); });
        }
        let (aa, ab) = (decide(&mut f, &w, &flora, h), decide(&mut b, &w, &flora, h));
        assert_eq!(decision(&f, aa, h), decision(&b, ab, h), "sample {sample}: the same decision");
        decided.push(f.side().hounds.get(&h).and_then(|m| m.target));
        f.tick += period;
        b.tick += period;
    }
    assert!(decided.iter().all(|t| *t == Some(calf)), "it hunts the calf it senses: {decided:?}");
}

/// **A hound gives up when its wound passes the configured threshold** (§7), in the tactic:
/// committed to a calf, its wound set at `give_up_wound`, its next sample breaks off: the hunt
/// is dropped and the calf shunned, the give-up is counted, it howls the regroup howl and
/// turns from the calf; one hair under the threshold it hunts on.
#[test]
fn a_committed_hound_gives_up_when_its_wound_reaches_the_threshold() {
    for (under, label) in [(true, "under"), (false, "at")] {
        let (w, flora, mut f, [h, _], calf) = lone_calf_scene();
        let t = tac(&f);
        sees(&mut f, h, &[(calf, class::PREY)]);
        decide(&mut f, &w, &flora, h);
        let m = f.side().hounds[&h];
        assert!(m.target == Some(calf) && m.committed, "{label}: committed to the lone calf: {m:?}");
        animal_mut(&mut f, h).wound = if under { t.give_up_wound - 1e-6 } else { t.give_up_wound };
        f.tick += 1;
        f.last_call.clear();
        sees(&mut f, h, &[(calf, class::PREY)]);
        let act = decide(&mut f, &w, &flora, h);
        let m = f.side().hounds[&h];
        if under {
            assert_eq!(m.target, Some(calf), "under the threshold it hunts on");
            assert_eq!(f.ledger.hound_give_ups, 0);
            continue;
        }
        assert_eq!(m.target, None, "the hunt is dropped");
        assert!(m.gave_up_tick == f.tick && m.shuns(calf, f.tick), "the calf shunned: {m:?}");
        assert_eq!(f.ledger.hound_give_ups, 1);
        assert!(f.calls.iter().any(|c| c.caller == h && usize::from(c.kind) == REGROUP_HOWL), "the regroup howl");
        assert_eq!(f.side().hound_teach[&h].held, "give_up");
        // It holds no bite as it goes.
        assert_eq!(act.feed, 0.0, "{act:?}");
        // The shunned calf is not taken again in the shun.
        f.tick += 1;
        sees(&mut f, h, &[(calf, class::PREY)]);
        decide(&mut f, &w, &flora, h);
        assert_eq!(f.side().hounds[&h].target, None, "not taken again in the shun");
    }
}

/// A family on the arena: two grown loftstriders and a calf between them, standing; hound `h`
/// of a pack of two at `(8, MID_Z)` sees all three.
fn family_scene() -> (World, Flora, Fauna, u64, [u64; 3]) {
    let w = arena(9);
    let flora = Flora::new(FloraConfig::default());
    let mut f = Fauna::new(config());
    let hs = pack(&mut f, &w, 2);
    place(&mut f, hs[0], 8.0, MID_Z, EAST);
    place(&mut f, hs[1], 28.0, MID_Z, WEST);
    let a1 = strider(&mut f, &w, false, 16.0, MID_Z - 1.5, EAST);
    let calf = strider(&mut f, &w, true, 16.5, MID_Z, EAST);
    let a2 = strider(&mut f, &w, false, 16.0, MID_Z + 1.5, EAST);
    (w, flora, f, hs[0], [a1, calf, a2])
}

/// **The test** (§4.2, §4.3: the choice is made there): a group is tested, not chased; at the
/// rush's end the hound commits to the group's best when it is worth `commit_value`, and else
/// breaks off — the whole group shunned, the give-up counted, the regroup howl.
#[test]
fn a_test_ends_in_a_commitment_or_a_break_off_by_the_commit_value() {
    for (commit_value, commits) in [(f64::MIN, true), (f64::MAX, false)] {
        let (w, flora, mut f, h, fam) = family_scene();
        if let Some(p) = f.config_mut().founders[CH.index()].pack.as_mut() {
            p.tactics.commit_value = commit_value;
            p.tactics.test_floor = f64::MIN;
        }
        let t = tac(&f);
        let all: Vec<(u64, u8)> = fam.iter().map(|&id| (id, class::PREY)).collect();
        sees(&mut f, h, &all);
        decide(&mut f, &w, &flora, h);
        let m = f.side().hounds[&h];
        assert_eq!(f.ledger.hound_tests, 1, "a group is tested");
        assert!(!m.committed && m.test == TestPhase::Approach && fam.contains(&m.target.unwrap()));
        assert_eq!(f.side().hound_teach[&h].held, "test");
        assert_eq!(f.ledger.pack_chases, 0, "a test is not a chase");
        // At the rush's end.
        let rush = cubarium_voxel::ticks_at_least_one(t.test_rush_s);
        f.tick += rush + 1;
        f.side_mut(|s| { s.hounds.get_mut(&h).unwrap().test = TestPhase::Rush; });
        let side_value = f.tick - rush - 1;
        f.side_mut(|s| { s.hounds.get_mut(&h).unwrap().phase_tick = side_value; });
        sees(&mut f, h, &all);
        decide(&mut f, &w, &flora, h);
        let m = f.side().hounds[&h];
        if commits {
            assert!(m.committed && fam.contains(&m.target.unwrap()), "committed: {m:?}");
            assert_eq!(f.ledger.hound_test_commits, 1);
            assert_eq!(f.ledger.pack_chases, 1, "a chase starts");
        } else {
            assert_eq!(m.target, None, "broken off");
            assert!(fam.iter().all(|&id| m.shuns(id, f.tick)), "the group shunned");
            assert_eq!(f.ledger.hound_give_ups, 1);
            assert!(f.calls.iter().any(|c| c.caller == h && usize::from(c.kind) == REGROUP_HOWL));
            // Not tested again within the shun.
            f.tick += 1;
            sees(&mut f, h, &all);
            decide(&mut f, &w, &flora, h);
            assert_eq!((f.side().hounds[&h].target, f.ledger.hound_tests), (None, 1));
        }
    }
}

/// Hound `h`'s test brought to its rush's end (the rush's time spent), seeing `all`; one sample.
fn end_rush(f: &mut Fauna, w: &World, flora: &Flora, h: u64, all: &[(u64, u8)]) {
    let rush = cubarium_voxel::ticks_at_least_one(tac(f).test_rush_s);
    f.tick += rush + 1;
    let now = f.tick;
    f.side_mut(|s| {
        let m = s.hounds.get_mut(&h).unwrap();
        m.test = TestPhase::Rush;
        m.phase_tick = now - rush - 1;
    });
    sees(f, h, all);
    decide(f, w, flora, h);
}

/// **The standoff readout counts a pack's hunt once** (HOUND-KICKS, topic 8): two hounds of a
/// pack test one loftstrider family — one hunt begun. The first to break off leaves its
/// packmate on the family: no standoff yet, though its own give-up is counted. When the second
/// breaks off, nobody of the pack holds a loftstrider: the hunt ended given up, one standoff.
/// A lone calf taken by one hound and given up (its wound) is a second hunt and a second
/// standoff; one dropped for another reason (fed) is a hunt that is no standoff.
#[test]
fn a_pack_hunt_given_up_is_one_standoff_however_many_hounds_gave_up() {
    let ls = LS.index();
    let w = arena(9);
    let flora = Flora::new(FloraConfig::default());
    let mut f = Fauna::new(config());
    let hs = pack(&mut f, &w, 2);
    if let Some(p) = f.config_mut().founders[CH.index()].pack.as_mut() {
        p.tactics.commit_value = f64::MAX;
        p.tactics.test_floor = f64::MIN;
    }
    place(&mut f, hs[0], 8.0, MID_Z, EAST);
    place(&mut f, hs[1], 8.0, MID_Z + 3.0, EAST);
    let fam = [
        strider(&mut f, &w, false, 16.0, MID_Z - 1.5, EAST),
        strider(&mut f, &w, true, 16.5, MID_Z, EAST),
        strider(&mut f, &w, false, 16.0, MID_Z + 1.5, EAST),
    ];
    let all: Vec<(u64, u8)> = fam.iter().map(|&id| (id, class::PREY)).collect();
    for &h in &hs {
        sees(&mut f, h, &all);
        decide(&mut f, &w, &flora, h);
        assert!(f.side().hounds[&h].target.is_some_and(|t| fam.contains(&t)), "hound {h} tests the family: {:?}", f.side().hounds.get(&h));
    }
    assert_eq!(f.ledger.hound_tests, 2, "each hound tests");
    assert_eq!(f.ledger.pack_hunts_by_prey[ls], 1, "one pack hunt on the family");
    f.tick += 1;
    end_rush(&mut f, &w, &flora, hs[0], &all);
    assert_eq!(f.side().hounds[&hs[0]].target, None, "the first breaks off");
    assert_eq!(f.ledger.hound_give_ups, 1);
    assert_eq!(f.ledger.pack_standoffs_by_prey[ls], 0, "its packmate still tests the family");
    f.tick += 1;
    end_rush(&mut f, &w, &flora, hs[1], &all);
    assert_eq!(f.side().hounds[&hs[1]].target, None, "the second breaks off");
    assert_eq!(f.ledger.hound_give_ups, 2);
    assert_eq!(f.ledger.pack_standoffs_by_prey[ls], 1, "the pack's hunt ended given up: one standoff");

    // A lone calf: a chase by one hound, given up on its wound.
    let (w, flora, mut f, [h, _], calf) = lone_calf_scene();
    let t = tac(&f);
    sees(&mut f, h, &[(calf, class::PREY)]);
    decide(&mut f, &w, &flora, h);
    assert!(f.side().hounds[&h].committed, "a chase on the lone calf");
    assert_eq!((f.ledger.pack_hunts_by_prey[ls], f.ledger.pack_standoffs_by_prey[ls]), (1, 0));
    animal_mut(&mut f, h).wound = t.give_up_wound;
    f.tick += 1;
    sees(&mut f, h, &[(calf, class::PREY)]);
    decide(&mut f, &w, &flora, h);
    assert_eq!(f.side().hounds[&h].target, None, "given up");
    assert_eq!((f.ledger.pack_hunts_by_prey[ls], f.ledger.pack_standoffs_by_prey[ls]), (1, 1));

    // The same chase dropped because the hound is fed: a hunt, no standoff.
    let (w, flora, mut f, [h, _], calf) = lone_calf_scene();
    sees(&mut f, h, &[(calf, class::PREY)]);
    decide(&mut f, &w, &flora, h);
    animal_mut(&mut f, h).eating = false;
    f.tick += 1;
    sees(&mut f, h, &[(calf, class::PREY)]);
    decide(&mut f, &w, &flora, h);
    assert_eq!(f.side().hounds[&h].target, None, "dropped, fed");
    assert_eq!((f.ledger.pack_hunts_by_prey[ls], f.ledger.pack_standoffs_by_prey[ls]), (1, 0));
}

/// The hound `h` (facing east at `x0`) and points along its lunge: the jaw where the lunge
/// begins and the reach it sweeps.
fn jaw_line(f: &Fauna, h: u64) -> (f64, f64) {
    let hunter = f.config.founder(CH).active_hunter().unwrap();
    let len = length(f, h);
    (animal(f, h).pose.x + hunter.jaw_forward_length_fraction * len, hunter.strike_reach_length_fraction * len)
}

/// **Strikes go to the target** (§4.2, §11.4): of two bodies in the capsule the hound strikes
/// its target, not the nearer; a grown bystander alone in the capsule is not struck; a young
/// body is struck in its place only as an explicit substitution (counted).
#[test]
fn a_strike_takes_the_target_not_the_nearer_bystander() {
    let (w, _, mut f, [h, mate], calf) = lone_calf_scene();
    let hunter = f.config.founder(CH).active_hunter().unwrap();
    let (jaw, reach) = jaw_line(&f, h);
    let hx = animal(&f, h).pose.x;
    place(&mut f, mate, hx - 1.0, MID_Z, EAST);
    // The calf at the capsule's far end, a grown loftstrider nearer the jaw beside the line.
    place(&mut f, calf, jaw + 0.9 * reach, MID_Z, EAST);
    let adult = strider(&mut f, &w, false, jaw + 0.2 * reach, MID_Z + 0.4, EAST);
    let i = index(&f, h);
    let geometry = f.config.founder(CH).body_at(animal(&f, h).body);
    let view = w.view();
    let mut m = Hound { target: Some(calf), committed: true, ..Hound::default() };
    f.side_mut(|s| { s.hounds.insert(h, m); });
    sees(&mut f, h, &[(calf, class::PREY), (adult, class::PREY)]);
    assert_eq!(crate::step::prey_in_capsule(&f, i, &view, &geometry, &hunter), Some(calf), "the target, not the nearer adult");
    // Committed to nothing: the grown bystander is not struck.
    m.target = None;
    f.side_mut(|s| { s.hounds.insert(h, m); });
    sees(&mut f, h, &[(adult, class::PREY)]);
    place(&mut f, calf, 30.0, MID_Z + 5.0, EAST);
    assert_eq!(crate::step::prey_in_capsule(&f, i, &view, &geometry, &hunter), None, "no bite on a bystander adult");
    // A young body it senses with a high enough one-hound p_kill may be substituted.
    place(&mut f, calf, jaw + 0.9 * reach, MID_Z, EAST);
    sees(&mut f, h, &[(calf, class::PREY), (adult, class::PREY)]);
    let p = assess_of(&f, i, calf).unwrap().assess.p_one;
    let sub = crate::step::prey_in_capsule(&f, i, &view, &geometry, &hunter);
    assert_eq!(sub, (p >= tac(&f).substitute_p_kill).then_some(calf), "a substitution only past substitute_p_kill");
}

/// **Bodies block** (§11.4): a lunge at a calf with a grown loftstrider standing between hound
/// and calf meets the adult first, which takes it or blocks it — the calf is unhurt; with
/// nobody between, the same lunge wounds the calf.
#[test]
fn an_adult_between_hound_and_calf_takes_or_blocks_the_lunge() {
    for between in [false, true] {
        let (w, mut flora, mut f, [h, mate], calf) = lone_calf_scene();
        let (jaw, reach) = jaw_line(&f, h);
        let hx = animal(&f, h).pose.x;
    place(&mut f, mate, hx - 1.0, MID_Z, EAST);
        place(&mut f, calf, jaw + reach + 0.1, MID_Z, EAST);
        strider(&mut f, &w, false, if between { jaw + 0.5 * reach } else { 30.0 }, if between { MID_Z } else { 2.0 }, EAST);
        f.side_mut(|s| { s.hounds.insert(h, Hound { target: Some(calf), committed: true, ..Hound::default() }); });
        let (x, z) = (animal(&f, h).pose.x, animal(&f, h).pose.z);
        animal_mut(&mut f, h).strike = Some(crate::Strike { phase: StrikePhase::Windup, ticks_left: 1, prey: calf, from_x: x, from_z: z, lure: false });
        let lunge = crate::Hunter::ticks(f.config.founder(CH).active_hunter().unwrap().lunge_s);
        let mut through_windup = true;
        for _ in 0..lunge + 2 {
            f.step_with(&w, &mut flora, 1);
            if let Some(s) = animal(&f, h).strike {
                through_windup &= s.prey == calf;
            }
            if animal(&f, h).strike.is_some_and(|s| s.phase == StrikePhase::Recovery) {
                break;
            }
        }
        assert!(through_windup, "the strike keeps its target");
        let calf_wound = f.view().animal(calf).map_or(1.0, |a| a.wound);
        if between {
            assert_eq!(calf_wound, 0.0, "the adult between takes or blocks the lunge");
            assert_eq!(f.ledger.lunges_blocked, 1);
        } else {
            assert!(calf_wound > 0.0, "nobody between: the calf is struck");
            assert_eq!(f.ledger.lunges_blocked, 0);
        }
    }
}

// ------------------------------------------------------------------ confined and occluded scenes

/// The committed hound `h`'s options on `target` in world `w` (its record as `sees` set it).
fn options_of(f: &mut Fauna, w: &World, h: u64, target: u64) -> Options {
    let i = index(f, h);
    let phys = *f.config.founder(CH);
    let (pk, hunter) = (phys.pack.unwrap(), phys.active_hunter().unwrap());
    let geometry = phys.body_at(animal(f, h).body);
    let mem = f.side().hounds.get(&h).copied().unwrap_or_default();
    let p = assess_of(f, i, target).expect("a target it senses");
    f.lane(|cx| options(cx, i, &w.view(), &pk.tactics, &pk, &hunter, &geometry, &mem, &p))
}

fn inside(p: (f64, f64), (x0, x1): (i64, i64), (z0, z1): (u32, u32)) -> bool {
    let (x, z) = ((p.0 / VOXEL_M).floor() as i64, (p.1 / VOXEL_M).floor() as i64);
    (x0..=x1).contains(&x) && (i64::from(z0)..=i64::from(z1)).contains(&z)
}

/// **A cut-off point is reachable** (§11.5), in an asymmetric, confined scene: a calf with its
/// grown kin off to one side. On open ground the hound's cut-off point lies between them; with
/// a closed pen of rock over the stretch between them, the point the hound takes is never in
/// the pen (passed over for a reachable one, or none).
#[test]
fn a_cut_off_point_is_reachable_and_not_in_a_closed_pen() {
    let pen = ((66i64, 90i64), (D / 2 - 6, D / 2 + 10));
    for penned in [false, true] {
        let mut w = arena(13);
        if penned {
            let ((x0, x1), (z0, z1)) = pen;
            wall(&mut w, (x0, x1), (z0, z0), 5);
            wall(&mut w, (x0, x1), (z1, z1), 5);
            wall(&mut w, (x0, x0), (z0, z1), 5);
            wall(&mut w, (x1, x1), (z0, z1), 5);
        }
        let mut f = Fauna::new(config());
        let hs = pack(&mut f, &w, 2);
        let h = hs[0];
        place(&mut f, h, 8.0, MID_Z - 4.0, EAST);
        place(&mut f, hs[1], 28.0, 2.0, WEST);
        let calf = strider(&mut f, &w, true, 16.0, MID_Z, EAST);
        let adult = strider(&mut f, &w, false, 23.5, MID_Z + 1.5, WEST);
        f.side_mut(|s| { s.hounds.insert(h, Hound { target: Some(calf), committed: true, ..Hound::default() }); });
        sees(&mut f, h, &[(calf, class::PREY), (adult, class::PREY)]);
        let o = options_of(&mut f, &w, h, calf);
        let calf_at = (16.0, MID_Z);
        let adult_at = (23.5, MID_Z + 1.5);
        if !penned {
            let c = o.cut.expect("a cut-off point on open ground");
            assert!((dist(calf_at, c) + dist(c, adult_at) - dist(calf_at, adult_at)).abs() < 1e-6, "between them");
            assert!(o.scores[ix("cut_off")].is_finite());
        } else if let Some(c) = o.cut {
            assert!(!inside(c, pen.0, pen.1), "never in the pen: {c:?}");
        } else {
            assert!(o.scores[ix("cut_off")] == f64::NEG_INFINITY, "no point, no option");
        }
    }
}

/// **Interceptions in terrain** (§11.5, feasible and failed apart): a calf running across the
/// hound's front is intercepted on open ground; with a rock wall across its line the point
/// the hound aims at is never beyond the wall (the lead is replanned short of it, or none).
#[test]
fn an_interception_is_bounded_by_terrain() {
    let wall_z = D / 2 + 4;
    for walled in [false, true] {
        let mut w = arena(17);
        if walled {
            wall(&mut w, (0, i64::from(W) - 1), (wall_z, wall_z + 1), 5);
        }
        let mut f = Fauna::new(config());
        let hs = pack(&mut f, &w, 2);
        let h = hs[0];
        place(&mut f, h, 10.0, MID_Z, EAST);
        place(&mut f, hs[1], 28.0, 2.0, WEST);
        let calf = strider(&mut f, &w, true, 14.0, MID_Z - 0.5, 0.0);
        // Its last two sightings: running +z (north) at a walk's pace.
        let v = f.config.manifest(LS).cruise_m_per_s;
        let now = f.tick;
        f.side_mut(|s| { s.hounds.insert(h, Hound { target: Some(calf), committed: true, vel: [0.0, v], last_tick: now, ..Hound::default() }); });
        let mut t = seen(&f, h, calf, class::PREY);
        t.moving = true;
        set_percept(&mut f, h, &[t]);
        let o = options_of(&mut f, &w, h, calf);
        if !walled {
            let p = o.intercept.expect("a feasible interception on open ground");
            assert!(p.1 > MID_Z - 0.5, "ahead of the calf");
            assert!(o.scores[ix("intercept")].is_finite());
        } else if let Some(p) = o.intercept {
            assert!(p.1 < f64::from(wall_z) * VOXEL_M, "never beyond the wall: {p:?}");
        }
    }
}

/// **Occlusion** (§11.5): a hound that hunts by sight alone takes a lone calf in the open; with
/// a rock wall between them it does not (it reads only what it senses).
#[test]
fn a_calf_behind_rock_is_not_taken_by_a_hound_that_cannot_sense_it() {
    for walled in [false, true] {
        let mut w = arena(19);
        if walled {
            wall(&mut w, (52, 54), (0, D - 1), 8);
        }
        let mut flora = Flora::new(FloraConfig::default());
        let mut c = config();
        c.founders[CH.index()].senses = crate::SenseTable {
            live: true,
            sight_m: 12.0,
            sight_night_m: 12.0,
            sight_still_fraction: 1.0,
            sight_half_angle_deg: 180.0,
            hearing_m: 0.0,
            hearing_min: 1e-12,
            ..crate::SenseTable::default()
        };
        c.perception.remote_hz = f64::from(crate::TICK_HZ);
        let mut f = Fauna::new(c);
        let hs = pack(&mut f, &w, 2);
        place(&mut f, hs[0], 10.0, MID_Z, EAST);
        place(&mut f, hs[1], 9.0, MID_Z + 1.0, EAST);
        let calf = strider(&mut f, &w, true, 17.0, MID_Z, EAST);
        let period = cubarium_voxel::ticks_at_least_one(f.config.manifest(CH).controller_period_s) as u32;
        let mut took = false;
        for _ in 0..3 * period {
            f.step_with(&w, &mut flora, 1);
            took |= hs.iter().any(|h| f.side().hounds.get(h).is_some_and(|m| m.target == Some(calf)));
        }
        let sensed = hs.iter().any(|&h| f.percept(h).is_some_and(|p| p.track(calf).is_some()));
        assert_eq!(took, !walled, "walled {walled}: taken only when sensed (sensed now: {sensed})");
    }
}

/// **The stalk's rush reads the track** (§2.1): with tactics on, a prey is running only when
/// the hound's track shows it moving away, whatever its own flight state; with tactics off the
/// old tactic keeps its own read (`None`).
#[test]
fn a_prey_is_seen_running_only_from_the_hounds_track() {
    let (_, _, mut f, [h, _], calf) = lone_calf_scene();
    let mut t = seen(&f, h, calf, class::PREY);
    f.side_mut(|s| { s.percepts.entry(calf).or_default().vigil.fleeing = true; });
    let a = animal(&f, h);
    assert_eq!(seen_running(&f, &a, &t), Some(false), "a still track is not running, whatever its flight state");
    t.moving = true;
    t.heading = EAST;
    assert_eq!(seen_running(&f, &a, &t), Some(true), "moving away from the hound");
    t.heading = WEST;
    assert_eq!(seen_running(&f, &a, &t), Some(false), "moving at the hound");
}

// ------------------------------------------------------------------ VH-FIX: the lone calf is catchable

/// **A lunge is timed to land** (VH-FIX step 1): a target in the capsule that stands is struck
/// at once; one fleeing straight down the lunge's line faster than the lunge covers its reach
/// (windup and lunge) is not — the lunge would end short — and one fleeing slower from near
/// the jaw still is; a target outside the capsule is not the timing's business. Speeds are
/// set from the config's strike numbers.
#[test]
fn a_lunge_is_timed_to_land_on_the_target_as_it_moves() {
    let (_, _, f, [h, _], _) = lone_calf_scene();
    let hunter = f.config.founder(CH).active_hunter().unwrap();
    let geometry = f.config.founder(CH).body_at(animal(&f, h).body);
    let (jaw, reach) = jaw_line(&f, h);
    let lunge_pace = reach / (hunter.windup_s + hunter.lunge_s);
    let calf_len = 0.5 * tac(&f).young_length_fraction * f.config.founder(LS).adult_length_m;
    let at = |x: f64| Track { tick: f.tick, ..tr(9, LS, class::PREY, calf_len, (x, MID_Z), EAST) };
    let lands = |t: &Track, v: f64| lunge_lands(&f.config, &animal(&f, h), &geometry, &hunter, t, (v, 0.0), f.tick, cubarium_voxel::WrapM::ring(RING, f64::INFINITY));
    assert_eq!(lands(&at(jaw + 0.9 * reach), 0.0), Some(true), "a standing target in the capsule");
    assert_eq!(lands(&at(jaw + 0.9 * reach), 2.0 * lunge_pace), Some(false), "fleeing faster than the lunge: held");
    assert_eq!(lands(&at(jaw + 0.1 * reach), 0.5 * lunge_pace), Some(true), "fleeing slower, near the jaw: struck");
    assert_eq!(lands(&at(jaw + 4.0 * reach + 4.0), 0.0), None, "out of the capsule");
    // In the tactic's hands: the strike (feed) is held exactly when the lunge would miss.
    let t = tac(&f);
    let run = Actions { forward: 1.0, turn: 0.0, feed: 1.0 };
    let mem = Hound { vel: [2.0 * lunge_pace, 0.0], ..Hound::default() };
    let moving = Track { moving: true, ..at(jaw + 0.9 * reach) };
    assert_eq!(timed(&f, &t, &animal(&f, h), &geometry, &hunter, &moving, &mem, cubarium_voxel::WrapM::ring(RING, f64::INFINITY), run).feed, 0.0, "held");
    let off = Tactics { time_strikes: false, ..t };
    assert_eq!(timed(&f, &off, &animal(&f, h), &geometry, &hunter, &moving, &mem, cubarium_voxel::WrapM::ring(RING, f64::INFINITY), run).feed, 1.0, "the switch off strikes at once");
}

/// **A lone calf in the open within a hound's reach is caught** (VH-FIX step 1, "Checks"): a
/// calf running straight away at its cruise, a hungry hound a few metres behind it on open
/// ground, every knob from the config except the commitment and value floors (set so the case
/// does not hang on the value placeholders); within a few hundred ticks the calf is struck.
#[test]
fn a_lone_calf_in_the_open_within_a_hounds_reach_is_caught() {
    let (w, mut flora, mut f, [h, mate], calf) = lone_calf_scene();
    if let Some(p) = f.config_mut().founders[CH.index()].pack.as_mut() {
        p.tactics.commit_value = f64::MIN;
        p.tactics.test_floor = f64::MIN;
        p.tactics.give_up_value = f64::MIN;
    }
    // Its packmate is fed and rests at the den: one hound on the calf.
    animal_mut(&mut f, mate).eating = false;
    place(&mut f, mate, 1.0, MID_Z, EAST);
    let (jaw, reach) = jaw_line(&f, h);
    let hx = animal(&f, h).pose.x;
    // The calf just beyond the capsule, running east at its cruise.
    place(&mut f, calf, jaw + reach + 1.5, MID_Z, EAST);
    drive(&mut f, calf, 1.0, false);
    assert!(animal(&f, calf).pose.x - hx < f.config.founder(CH).pack.unwrap().close_in_m + reach);
    let mut struck = false;
    for _ in 0..400 {
        f.step_with(&w, &mut flora, 1);
        if f.view().animal(calf).is_none_or(|a| a.wound > 0.0) {
            struck = true;
            break;
        }
    }
    assert!(struck, "the calf is struck: hound {:?}, calf {:?}", f.side().hounds.get(&h), f.view().animal(calf).map(|a| (a.pose, a.wound)));
}

// ------------------------------------------------------------------ VH-FIX: usable meals

/// Hound `h`'s stomach holds `s` of its capacity in carrion and its reserve `r` of its cap.
fn fill(f: &mut Fauna, h: u64, s: f64, r: f64) {
    let a = animal(f, h);
    let cap = crate::body::effective_config(&f.config, &a).reserve_of(a.body);
    let k = f.config.founder(CH).gut.capacity(a.body);
    let mut m = animal_mut(f, h);
    m.stomach = crate::Stomach::default();
    m.stomach.pools[crate::Food::Carrion.index()].organic = s * k;
    m.reserve = r * cap;
}

/// **The meals a hound can use from one carcass** (VH-FIX step 2) come from its own body:
/// with no time to come back (`carcass_keep_s` 0) they are its stomach's room now; given time
/// they grow by what its gut takes, until its reserve's room bounds them; a fuller reserve
/// leaves fewer; a full stomach and a full reserve with no time leave none.
#[test]
fn the_usable_meals_are_the_hounds_gut_room_and_what_it_can_absorb_in_the_keep() {
    let (_, _, mut f, [h, _], _) = lone_calf_scene();
    let usable = |f: &Fauna, keep: f64| {
        let mut g = f.clone();
        g.config_mut().founders[CH.index()].pack.as_mut().unwrap().tactics.carcass_keep_s = keep;
        Me::usable_meals(&g, &animal(&g, h))
    };
    fill(&mut f, h, 0.25, 0.2);
    let k = f.config.founder(CH).gut.stomach_k;
    assert!((usable(&f, 0.0) - 0.75 * k).abs() < 1e-9, "no keep: the stomach's room, {} of k {}", usable(&f, 0.0), k);
    let tau = f.config.founder(CH).gut.digestion_s[crate::Food::Carrion.index()];
    let (short, long, longer) = (usable(&f, 0.5 * tau), usable(&f, 50.0 * tau), usable(&f, 500.0 * tau));
    assert!(usable(&f, 0.0) < short && short < long, "the gut's take grows with the keep");
    assert!(longer < usable(&f, 0.0) + 500.0 * k, "the reserve's room bounds it, not the gut alone");
    let mut fuller = f.clone();
    fill(&mut fuller, h, 0.25, 0.9);
    assert!(usable(&fuller, 50.0 * tau) < long, "a fuller reserve uses less");
    fill(&mut f, h, 1.0, 1.0);
    assert_eq!(usable(&f, 0.0), 0.0, "full and no keep: nothing");
    let mut off = f.clone();
    off.config_mut().founders[CH.index()].pack.as_mut().unwrap().tactics.usable_meals = false;
    assert_eq!(Me::usable_meals(&off, &animal(&off, h)), f64::INFINITY, "the switch off: no bound");
}

/// **With usable meat counted, a pack that cannot eat an adult values an exposed calf above
/// a guarded adult** (VH-FIX step 2, "Checks"): the hounds at hand can use no more than the
/// calf's meat; the adult's counted meat is cut to that, not its whole carcass, and the calf,
/// alone and young, with the adult standing with another and facing the hound, is worth
/// more. Config weights; only the hound's gut room is set by the case.
#[test]
fn a_pack_that_cannot_eat_an_adult_values_an_exposed_calf_above_a_guarded_adult() {
    let f = Fauna::new(config());
    let t = tac(&f);
    let pk = f.config.founder(CH).pack.unwrap();
    let adult_len = f.config.founder(LS).adult_length_m;
    let hound = (15.0, 2.0);
    let calf = tr(1, LS, class::PREY, 0.5 * t.young_length_fraction * adult_len, (10.0, 8.0), 0.0);
    let at = (20.0, 8.0);
    let adult = tr(2, LS, class::PREY, adult_len, at, bearing(at, hound));
    let other = tr(3, LS, class::PREY, adult_len, (at.0 + 0.4 * t.guard_m, at.1), bearing(at, hound));
    let prey = [calf, adult, other];
    let mut me = hound_me(&f, hound.0, hound.1);
    let whole = |x: &Track| assess(&f.config, &t, &pk, &me, &Hound::default(), x, &prey, &[], 0, cubarium_voxel::WrapM::ring(RING, f64::INFINITY)).meat_raw;
    assert!(whole(&adult) > whole(&calf), "an adult carries more meat than a calf");
    me.usable = whole(&calf);
    let (c, a) = (
        assess(&f.config, &t, &pk, &me, &Hound::default(), &calf, &prey, &[], 0, cubarium_voxel::WrapM::ring(RING, f64::INFINITY)),
        assess(&f.config, &t, &pk, &me, &Hound::default(), &adult, &prey, &[], 0, cubarium_voxel::WrapM::ring(RING, f64::INFINITY)),
    );
    assert!(a.meat < a.meat_raw && (a.meat - me.usable).abs() < 1e-12, "the adult counts only what the pack can eat: {a:?}");
    assert!((c.meat - c.meat_raw).abs() < 1e-12, "the calf is eaten whole");
    assert!(c.value > a.value, "the exposed calf {} over the guarded adult {}", c.value, a.value);
    let off = Tactics { usable_meals: false, ..t };
    assert_eq!(assess(&f.config, &off, &pk, &me, &Hound::default(), &adult, &prey, &[], 0, cubarium_voxel::WrapM::ring(RING, f64::INFINITY)).meat, a.meat_raw, "the switch off counts the whole carcass");
}

/// **A break-off when the value falls below zero during a test** (VH-FIX step 2, "Checks"):
/// a hound tests a family; by the rush's end it has nothing left to eat a kill with (its gut
/// and reserve full, no time to come back), so every member's value is under the configured
/// `commit_value` and it breaks off — the break-off counted, the group shunned, the howl —
/// with the configured commitment, not one set by the case.
#[test]
fn a_test_breaks_off_when_the_value_falls_below_zero() {
    let (w, flora, mut f, h, fam) = family_scene();
    let t = tac(&f);
    assert!(t.chase_cost_per_m > 0.0 && t.commit_value >= 0.0, "a chase costs and a commitment needs a positive value");
    let all: Vec<(u64, u8)> = fam.iter().map(|&id| (id, class::PREY)).collect();
    sees(&mut f, h, &all);
    decide(&mut f, &w, &flora, h);
    assert!(f.side().hounds[&h].test == TestPhase::Approach, "a group is tested");
    // Mid-test it has eaten its fill, with no time to come back for more.
    f.config_mut().founders[CH.index()].pack.as_mut().unwrap().tactics.carcass_keep_s = 0.0;
    fill(&mut f, h, 1.0, 1.0);
    let rush = cubarium_voxel::ticks_at_least_one(t.test_rush_s);
    f.tick += rush + 1;
    f.side_mut(|s| { s.hounds.get_mut(&h).unwrap().test = TestPhase::Rush; });
    let side_value = f.tick - rush - 1;
    f.side_mut(|s| { s.hounds.get_mut(&h).unwrap().phase_tick = side_value; });
    sees(&mut f, h, &all);
    let i = index(&f, h);
    assert!(fam.iter().all(|&id| assess_of(&f, i, id).unwrap().assess.value < 0.0), "every member below zero");
    decide(&mut f, &w, &flora, h);
    let m = f.side().hounds[&h];
    assert_eq!(m.target, None, "broken off");
    assert!(fam.iter().all(|&id| m.shuns(id, f.tick)), "the group shunned");
    assert_eq!(f.ledger.hound_give_ups, 1);
    assert!(f.take_pack_events().iter().any(|e| matches!(e, crate::PackEvent::ChaseEnd { why: crate::ChaseEnd::BrokeOff, .. })), "logged as a break-off");
}

// ------------------------------------------------------------------ facing (BALANCE step 1)

/// **A hound reads facing from the body's own heading at its last sighting** (BALANCE, the
/// `facing 0` trace): the engagement traces showed `facing 0` only while the adults had truly
/// turned their backs (`move_off`, or turning into `guard`), and for at most one sight interval
/// (`perception.remote_hz`) after a turn. This fixes the cause found: the heading `faces()`
/// judges is the body's own, as the senses wrote it at the hound's last sighting; a body that
/// turns to face the hound reads as facing from the hound's next sighting on, and a
/// neighbour's heading never stands in for it.
#[test]
fn a_body_that_turns_to_face_the_hound_reads_facing_from_its_next_sighting() {
    let w = arena(11);
    let mut f = Fauna::new(config());
    let h = pack(&mut f, &w, 1)[0];
    let hound = (10.0, MID_Z);
    place(&mut f, h, hound.0, hound.1, EAST);
    let at = (15.0, MID_Z);
    let beside = (15.0, MID_Z + 1.5 * f.config.founder(LS).adult_length_m);
    let away = bearing(hound, at);
    let a = strider(&mut f, &w, false, at.0, at.1, away);
    let b = strider(&mut f, &w, false, beside.0, beside.1, bearing(hound, beside));
    let stagger = f.config.perception.stagger_ticks();
    let sight = |f: &mut Fauna| {
        for _ in 0..stagger {
            f.tick += 1;
            crate::perception::sense_pass_on(f, &w.view(), false, 1.0, 1);
        }
    };
    let i = index(&f, h);
    sight(&mut f);
    let turned_away = assess_of(&f, i, a).expect("the hound sees it");
    assert_eq!(turned_away.assess.facing, 0, "both backs to the hound");
    // It turns to face the hound; its neighbour keeps its back turned.
    animal_mut(&mut f, a).pose.heading_rad = bearing(at, hound);
    sight(&mut f);
    let p = assess_of(&f, i, a).expect("the hound sees it");
    assert_eq!(p.track.heading, animal(&f, a).pose.heading_rad, "the track carries the body's own heading");
    assert_eq!(p.assess.facing, 1, "it faces the hound, its neighbour does not");
    assert!(p.assess.guards >= 1, "the neighbour stands by it");
    // The neighbour's assessment counts the same one facing body.
    assert_eq!(assess_of(&f, i, b).expect("seen").assess.facing, 1);
}

// ------------------------------------------------------------------ BONDS-STAY: the den hold

/// The hold share the den-hold cases set (`pack.tactics.hold_term_share`): explicit, not the
/// shipped placeholder.
const HOLD_SHARE: f64 = 0.5;

/// A pack of `n` on the arena, the first hound its breeder carrying a litter, standing at the
/// den's centre, hungry with its reserve at `1 − hunger` of its cap; `near_term`: on the last
/// instalment before term (inside any positive hold share), else on its first (outside any
/// share under 1). The hold share is [`HOLD_SHARE`]. The others placed by the case. Returns
/// the world, plants, fauna, the hounds (breeder first) and the den's centre.
fn whelping_at(n: usize, hunger: f64, near_term: bool) -> (World, Flora, Fauna, Vec<u64>, (f64, f64)) {
    let w = arena(13);
    let flora = Flora::new(FloraConfig::default());
    let mut f = Fauna::new(config());
    f.config_mut().founders[CH.index()].pack.as_mut().expect("the pack table").tactics.hold_term_share = HOLD_SHARE;
    let hs = pack(&mut f, &w, n);
    let den = f.den_of(hs[0]).expect("a den");
    let (dx, dz) = centre(den, VOXEL_M);
    place(&mut f, hs[0], dx, dz, EAST);
    let a = animal(&f, hs[0]);
    let sc = crate::body::effective_config(&f.config, &a);
    let (cap, term) = (sc.reserve_of(a.body), sc.reproduction.gestation_ticks());
    assert!(term > 1, "fixture: a gestation of more than one tick");
    let mut b = animal_mut(&mut f, hs[0]);
    b.reproduction.escrow = Some(crate::Escrow { young: 1, ticks: if near_term { term - 1 } else { 0 }, ..crate::Escrow::default() });
    b.reserve = (1.0 - hunger) * cap;
    b.eating = true;
    b.emergency = false;
    drop(b);
    (w, flora, f, hs, (dx, dz))
}

/// [`whelping_at`] near term.
fn whelping(n: usize, hunger: f64) -> (World, Flora, Fauna, Vec<u64>, (f64, f64)) {
    whelping_at(n, hunger, true)
}

/// One sample of hound `me`'s tactic over its own heuristic walking on (`held`), and the intent
/// it was labelled with.
fn decide_walking(f: &mut Fauna, w: &World, flora: &Flora, me: u64) -> (Actions, &'static str) {
    let held = Actions { forward: 1.0, turn: 0.0, feed: 0.0 };
    let i = index(f, me);
    let act = f.lane(|cx| tactic(cx, i, &w.view(), &flora.view(), false, 1.0, held, None)).expect("a pack body samples");
    (act, f.side().hound_teach.get(&me).map_or("", |t| t.held))
}

/// Packmate `mate` as hound `me` sees it now, walking (`moving`) or standing.
fn kin_seen(f: &Fauna, me: u64, mate: u64, moving: bool) -> Track {
    Track { moving, ..seen(f, me, mate, class::KIN) }
}

/// **A breeder near term holds while it sees its packmates leave** (BONDS-STAY, Wrysk
/// 2026-12-05: "she stays and is fed like wolves do"; it replaces VH-HOLD's release by a
/// departure it sees). Hungry at half its reserve: its packmate standing at the den, walking
/// away inside the den radius, coming home, standing off the den, walking away outside the den
/// radius heard or seen — in every case it rests at the den (labelled `den`).
#[test]
fn a_breeder_near_term_holds_while_it_sees_a_packmate_leave() {
    let probe = Fauna::new(config());
    let pk = probe.config.founder(CH).pack.expect("the pack table");
    let (w, flora, mut f, hs, (dx, dz)) = whelping(2, 0.5);
    let (b, mate) = (hs[0], hs[1]);
    // Out past the den radius and the follow radius both.
    let out = dx + pk.den_radius_m + pk.follow_radius_m + 1.0;
    let inside = dx + 0.5 * pk.den_radius_m;
    let held = |f: &mut Fauna, mate_x: f64, heading: f64, moving: bool, modes: u8| {
        place(f, mate, mate_x, dz, heading);
        let k = Track { modes, ..kin_seen(f, b, mate, moving) };
        set_percept(f, b, &[k]);
        decide_walking(f, &w, &flora, b)
    };
    for (x, heading, moving, modes, case) in [
        (inside, EAST, false, SIGHT, "its packmate stands at the den"),
        (inside, EAST, true, SIGHT, "its packmate walks off inside the den radius"),
        (out, WEST, true, SIGHT, "its packmate comes home"),
        (out, EAST, false, SIGHT, "its packmate stands off the den"),
        (out, EAST, true, crate::perception::HEARING, "its packmate leaves, heard"),
        (out, EAST, true, SIGHT, "its packmate leaves, seen"),
    ] {
        let (act, label) = held(&mut f, x, heading, moving, modes);
        assert_eq!((act, label), (Actions::REST, "den"), "held: {case}");
    }
}

/// **A breeder near term holds with a hunt cue it hears** (BONDS-STAY; it replaces VH-HOLD's
/// release by a cue): hungry at half its reserve, nobody in sight, a fresh hunt cue of a
/// packmate's from beyond the den: it rests at the den.
#[test]
fn a_breeder_near_term_holds_with_a_hunt_cue_it_hears() {
    let probe = Fauna::new(config());
    let t = tac(&probe);
    let pk = probe.config.founder(CH).pack.expect("the pack table");
    assert!(t.heed_cue, "the premise: cues are heeded");
    let (w, flora, mut f, hs, (dx, dz)) = whelping(1, 0.5);
    let b = hs[0];
    let at = (dx + pk.den_radius_m + t.follow_m + 2.0, dz);
    let now = f.tick;
    let cue = crate::calls::CallRecord { kind: HUNT_CUE as u8, relation: crate::calls::PACKMATE, x: at.0, z: at.1, tick: now, ..Default::default() };
    f.side_mut(|s| { s.heard.insert(b, crate::calls::Heard { records: vec![cue] }); });
    set_percept(&mut f, b, &[]);
    let (act, label) = decide_walking(&mut f, &w, &flora, b);
    assert_eq!((act, label), (Actions::REST, "den"), "a fresh cue does not move it");
}

/// **Only its emergency takes a breeder near term out** (BONDS-STAY): its packmates came back
/// sated and lie at the den, still, and it hears no cue. Hungry at a quarter, half, nine
/// tenths of its reserve gone, it holds (resting, labelled `den`); in its emergency it hunts on
/// its own (its own heuristic's walk, labelled `search`).
#[test]
fn a_breeder_near_term_holds_at_any_hunger_and_leaves_only_in_its_emergency() {
    for (hunger, emergency) in [(0.25, false), (0.5, false), (0.9, false), (0.9, true)] {
        let (w, flora, mut f, hs, (dx, dz)) = whelping(3, hunger);
        let b = hs[0];
        for (k, &m) in hs[1..].iter().enumerate() {
            place(&mut f, m, dx + 0.5, dz + 0.5 * k as f64, WEST);
            let mut a = animal_mut(&mut f, m);
            a.eating = false;
            a.emergency = false;
        }
        animal_mut(&mut f, b).emergency = emergency;
        let tracks: Vec<Track> = hs[1..].iter().map(|&m| kin_seen(&f, b, m, false)).collect();
        set_percept(&mut f, b, &tracks);
        let (act, label) = decide_walking(&mut f, &w, &flora, b);
        if emergency {
            assert_eq!(label, "search", "hunger {hunger}, in its emergency: out ({act:?})");
            assert!(act.forward > 0.0, "hunger {hunger}, in its emergency: it walks on ({act:?})");
        } else {
            assert_eq!((act, label), (Actions::REST, "den"), "hunger {hunger}: held");
        }
    }
}

/// **The hold is near term only** (BONDS-STAY): the same hungry breeder (half its reserve gone,
/// under its search line), its packmates sated at the den, early in its gestation (its first
/// instalment, outside the hold share) is not held: it hunts on its own (`search`).
#[test]
fn a_breeder_early_in_its_gestation_is_not_held() {
    let (w, flora, mut f, hs, (dx, dz)) = whelping_at(2, 0.5, false);
    let b = hs[0];
    let t = tac(&f);
    assert!(0.5 < t.search_reserve, "fixture: its reserve under its search line");
    place(&mut f, hs[1], dx + 0.5, dz, WEST);
    animal_mut(&mut f, hs[1]).eating = false;
    let k = kin_seen(&f, b, hs[1], false);
    set_percept(&mut f, b, &[k]);
    let (act, label) = decide_walking(&mut f, &w, &flora, b);
    assert_eq!(label, "search", "early in its gestation it hunts ({act:?})");
    assert!(act.forward > 0.0, "it walks on ({act:?})");
}

/// **A breeder near term out of its emergency walks home** (BONDS-STAY: "comes back when it
/// clears"): hungry, no longer in its emergency, standing beyond its den: it walks toward the
/// den (labelled `den`).
#[test]
fn a_breeder_near_term_off_its_den_walks_home_once_its_emergency_clears() {
    let probe = Fauna::new(config());
    let pk = probe.config.founder(CH).pack.expect("the pack table");
    let (w, flora, mut f, hs, (dx, dz)) = whelping(1, 0.5);
    let b = hs[0];
    let away = (dx + 3.0 * pk.den_radius_m, dz);
    place(&mut f, b, away.0, away.1, WEST);
    set_percept(&mut f, b, &[]);
    let (act, label) = decide_walking(&mut f, &w, &flora, b);
    assert_eq!(label, "den", "held: home ({act:?})");
    assert!(act.forward > 0.0, "it walks ({act:?})");
    let want = bearing(away, (dx, dz));
    let h = animal(&f, b).pose.heading_rad;
    assert!(angle_between(h + act.turn, want) <= angle_between(h, want) + 1e-9, "it turns toward its den: {act:?}");
}

/// **A nursing mother holds** (BONDS-STAY: "near term and while nursing"): the breeder, no
/// longer carrying, with a pup of its own born at the den still under the travel age, hungry
/// at half its reserve with a packmate seen leaving: it rests at the den. The same pup aged to
/// the travel age: the mother hunts on its own (`search`). Her packmate (the pup's father when it
/// is her mate) is not held by her pup.
#[test]
fn a_mother_with_a_pup_under_the_travel_age_holds_and_one_with_a_travelling_pup_does_not() {
    let probe = Fauna::new(config());
    let pk = probe.config.founder(CH).pack.expect("the pack table");
    let (w, flora, mut f, hs, (dx, dz)) = whelping(2, 0.0);
    let (b, mate) = (hs[0], hs[1]);
    animal_mut(&mut f, b).reproduction.escrow = None;
    let pup = f.whelp(&w.view(), b, 1).expect("fixture: the mother pays")[0];
    assert_eq!(animal(&f, pup).mother, Some(b), "fixture: its own pup");
    let cap = |f: &Fauna, id: u64| crate::body::effective_config(&f.config, &animal(f, id)).reserve_of(animal(f, id).body);
    for id in [b, mate] {
        let c = cap(&f, id);
        let mut a = animal_mut(&mut f, id);
        a.reserve = 0.5 * c;
        a.eating = true;
        a.emergency = false;
    }
    place(&mut f, b, dx, dz, EAST);
    place(&mut f, pup, dx, dz + 0.5, EAST);
    let out = dx + pk.den_radius_m + pk.follow_radius_m + 1.0;
    let travel = pk.pup_travel_age_fraction * pk.independence_age_s;
    assert!(travel > 0.0 && travel < pk.independence_age_s, "fixture: a travel age inside dependence");
    // The pup a newborn: the mother holds while her packmate leaves.
    place(&mut f, mate, out, dz, EAST);
    let k = kin_seen(&f, b, mate, true);
    set_percept(&mut f, b, &[k]);
    let (act, label) = decide_walking(&mut f, &w, &flora, b);
    assert_eq!((act, label), (Actions::REST, "den"), "a nursing mother holds");
    // The father is not held by the pup: hungry under its search line, it hunts.
    place(&mut f, mate, dx + 0.5, dz, EAST);
    set_percept(&mut f, mate, &[]);
    let (act, label) = decide_walking(&mut f, &w, &flora, mate);
    assert_eq!(label, "search", "the father hunts ({act:?})");
    // The pup at the travel age: the mother hunts.
    animal_mut(&mut f, pup).age_ticks = (travel / crate::DT).ceil() as u64;
    place(&mut f, mate, dx + 0.5, dz, WEST);
    animal_mut(&mut f, mate).eating = false;
    let k = kin_seen(&f, b, mate, false);
    set_percept(&mut f, b, &[k]);
    let (act, label) = decide_walking(&mut f, &w, &flora, b);
    assert_eq!(label, "search", "its pup travels: the mother hunts ({act:?})");
}

/// **The den hold still holds a sated breeder** (PIT-2 kept): carrying a litter but not
/// wanting food, it rests at the den even with a packmate seen leaving, a fresh hunt cue, and
/// its reserve at half its cap.
#[test]
fn the_den_hold_still_holds_a_sated_breeder() {
    let probe = Fauna::new(config());
    let pk = probe.config.founder(CH).pack.expect("the pack table");
    let (w, flora, mut f, hs, (dx, dz)) = whelping(2, 0.5);
    let (b, mate) = (hs[0], hs[1]);
    animal_mut(&mut f, b).eating = false;
    let out = dx + pk.den_radius_m + pk.follow_radius_m + 1.0;
    place(&mut f, mate, out, dz, EAST);
    let k = kin_seen(&f, b, mate, true);
    set_percept(&mut f, b, &[k]);
    let cue = crate::calls::CallRecord { kind: HUNT_CUE as u8, relation: crate::calls::PACKMATE, x: out, z: dz, tick: f.tick, ..Default::default() };
    f.side_mut(|s| { s.heard.insert(b, crate::calls::Heard { records: vec![cue] }); });
    let (act, label) = decide_walking(&mut f, &w, &flora, b);
    assert_eq!((act, label), (Actions::REST, "rest"), "a sated breeder rests at its den");
}

// ------------------------------------------------------------------ VH-TEACH: the Reach block

/// The arena with two rock walls across its whole depth (columns 52–54 and 100–102): a pen
/// between them the rest of the ring cannot walk into.
fn penned(seed: u64) -> World {
    let mut w = arena(seed);
    wall(&mut w, (52, 54), (0, D - 1), 8);
    wall(&mut w, (100, 102), (0, D - 1), 8);
    w
}

/// Hound `me`'s record with `t` on its Prey slot.
fn on_prey_slot(f: &mut Fauna, me: u64, t: Track) {
    set_percept(f, me, &[t]);
    f.side_mut(|s| { s.percepts.get_mut(&me).expect("its record").best[usize::from(class::PREY)] = t; });
}

/// **VH-TEACH, the Reach block reads what the rules read**: `prey` is the choice's own reach
/// ([`reachable`]) for the prey on its Prey slot — a calf in the open reads a way, the same
/// calf in a pen it cannot walk into none; `prey_lost` is its shun of that prey, until the
/// shun ends; `den` is a way home on its pack's den route field — at the den, from open
/// ground, and none from inside the pen, where the walk home refuses too ([`must_walk_home`]).
#[test]
fn the_reach_block_reads_the_ways_and_the_lost_chase_the_tactic_reads() {
    for walled in [false, true] {
        let w = if walled { penned(23) } else { arena(23) };
        let view = w.view();
        let mut f = Fauna::new(config());
        let h = pack(&mut f, &w, 1)[0];
        place(&mut f, h, 10.0, MID_Z, EAST);
        let calf = strider(&mut f, &w, true, 17.0, MID_Z, EAST);
        let fresh = f.config.manifest(CH).fresh_s;
        let t = seen(&f, h, calf, class::PREY);
        on_prey_slot(&mut f, h, t);
        let i = index(&f, h);
        assert_eq!(reach(&f, i, &view, &t, fresh), [0.0; 3], "walled {walled}: no route graph built yet, no way known");

        f.pack_routes(&view, CH);
        f.lane(|cx| super::warm_den_paths(cx));
        let a = f.animals()[i];
        let phys = *f.config.founder(CH);
        let (pk, hunter) = (phys.pack.unwrap(), phys.active_hunter().unwrap());
        let rule = f.lane(|cx| reachable(cx, &view, CH, &pk, &phys.body_at(a.body), &hunter, &a, &t));
        assert_eq!(rule, !walled, "the fixture: the calf is reachable only in the open");
        let r = reach(&f, i, &view, &t, fresh);
        assert_eq!(r[1], f64::from(rule), "walled {walled}: Reach.prey is the choice's reach");
        assert_eq!(r[0], 1.0, "walled {walled}: open ground outside the pen has a way home");
        assert_eq!(r[2], 0.0, "not lost");

        let shun = cubarium_voxel::ticks_at_least_one(tac(&f).shun_s);
        let now = f.tick;
        f.side_mut(|s| { s.hounds.entry(h).or_default().shun(calf, now + shun); });
        assert_eq!(reach(&f, i, &view, &t, fresh)[2], 1.0, "lost within its shun");
        let mut later = seen(&f, h, calf, class::PREY);
        f.tick += shun;
        later.tick = f.tick;
        on_prey_slot(&mut f, h, later);
        assert_eq!(reach(&f, i, &view, &later, fresh)[2], 0.0, "the shun over");

        // The den: on its face, and (walled) from inside the pen.
        let den = f.den_of(h).expect("its den");
        let (dx, dz) = crate::pack::centre(den, VOXEL_M);
        place(&mut f, h, dx, dz, EAST);
        assert_eq!(reach(&f, i, &view, &later, fresh)[0], 1.0, "at its den");
        if walled {
            place(&mut f, h, 17.0, MID_Z + 2.0, EAST);
            animal_mut(&mut f, h).eating = false;
            assert_eq!(reach(&f, i, &view, &later, fresh)[0], 0.0, "inside the pen: no way home");
            assert!(f.lane(|cx| !crate::pack::must_walk_home(cx, i, &view)), "and the walk home refuses");
        }
    }
}

/// **VH-TEACH, the warm den field is the walk home's own**: [`super::warm_den_paths`] caches
/// the field [`Fauna::den_path`] serves for the same graph and den node (the walk home reads
/// that very field, not a recomputed one), equal to a fresh computation, and builds no graph.
#[test]
fn the_warmed_den_field_is_the_one_the_walk_home_reads() {
    let w = penned(29);
    let view = w.view();
    let mut f = Fauna::new(config());
    let h = pack(&mut f, &w, 1)[0];
    let own = crate::pack::den_key(f.den_of(h).expect("a den"));
    f.lane(|cx| super::warm_den_paths(cx));
    assert!(f.pack_routes.is_empty() && f.den_paths.is_empty(), "no graph built, nothing warmed");
    let graph = f.pack_routes(&view, CH);
    f.lane(|cx| super::warm_den_paths(cx));
    let goal = graph.face(f.den_of(h).expect("a den")).expect("the den on the graph");
    let warmed = f.den_paths.get(&own).expect("warmed").field.clone();
    let (_, served) = f.den_path(&view, CH, own, goal);
    assert!(std::sync::Arc::ptr_eq(&warmed, &served), "den_path serves the warmed field");
    assert_eq!(*served, graph.distances(goal, u32::MAX), "the field a fresh computation gives");
}

/// A brain that stands where it is, holding its menu's first intent.
struct Stander;

impl crate::Controller for Stander {
    fn drive(&mut self, _o: &[f64]) -> crate::Response {
        crate::Response::Bounded(Actions { forward: 0.0, turn: 0.0, feed: 0.0 })
    }
    fn reset(&mut self) {}
    fn decide(&mut self, o: &[f64], _input: &crate::DecisionInput<'_>) -> (crate::Response, Option<crate::Decision>) {
        (self.drive(o), Some(crate::Decision { intent: 0, ..crate::Decision::default() }))
    }
}

/// **VH-TEACH, the dry teacher remembers its hunt** (`crate::dry`): beside a brain-driven hound
/// that stands, sensing a lone calf with its wound at `give_up_wound`, the dry tactic commits at
/// one sample and gives up at the next — the hunt in hand is its memory of the sample before —
/// and holds the give-up through the samples after it, as the real teacher would; a teacher
/// that forgot its hunt between samples would commit afresh every sample and never give up.
#[test]
fn the_dry_teacher_keeps_a_brain_hounds_hunt_between_samples() {
    let w = arena(7);
    let mut flora = Flora::new(FloraConfig::default());
    let mut c = config();
    c.founders[CH.index()].senses = crate::SenseTable {
        live: true,
        sight_m: 12.0,
        sight_night_m: 12.0,
        sight_still_fraction: 1.0,
        sight_half_angle_deg: 180.0,
        hearing_m: 0.0,
        hearing_min: 1e-12,
        ..crate::SenseTable::default()
    };
    c.perception.remote_hz = f64::from(crate::TICK_HZ);
    // HOUND-WOUND off: a hound this wounded would lie up and take no hunt to give up.
    c.founders[CH.index()].pack.as_mut().expect("the pack table").tactics.lie_up_wound = 1.0;
    let mut f = Fauna::new(c);
    let hs = pack(&mut f, &w, 2);
    let h = hs[0];
    place(&mut f, h, 10.0, MID_Z, EAST);
    place(&mut f, hs[1], 28.0, MID_Z, WEST);
    let _calf = strider(&mut f, &w, true, 16.0, MID_Z, EAST);
    let t = tac(&f);
    // Past the threshold by enough that the wound's healing over the samples keeps it there.
    animal_mut(&mut f, h).wound = 0.5 * (t.give_up_wound + 1.0);
    f.controllers.set(h, Box::new(Stander));
    f.dry_teach(CH, Some(crate::DryScope::Brains));
    f.start_tap();
    let period = cubarium_voxel::ticks_at_least_one(f.config.manifest(CH).controller_period_s);
    let rest = cubarium_voxel::ticks_at_least_one(t.rest_s);
    let samples = 6u64.min(rest / period.max(1)).max(4);
    for _ in 0..(samples + 1) * period {
        f.step_with(&w, &mut flora, 1);
    }
    let tap = f.take_tap().expect("the tap");
    let held: Vec<&str> = tap.teacher_labels(h).unwrap_or_default().iter().map(|l| VEILHOUND.name(usize::from(l.held))).collect();
    let first = held.iter().position(|&n| n == "give_up").unwrap_or_else(|| panic!("the dry teacher gave up: {held:?}"));
    assert!(first > 0 && matches!(held[first - 1], "stalk" | "drive" | "test"), "after a sample of the hunt: {held:?}");
    assert!(held[first..].iter().all(|&n| n == "give_up"), "and holds the give-up: {held:?}");
}

// ------------------------------------------------------------------ VH-FEED-KICK: keep clear

/// Hound `h` (of a pack of two) at `(8, MID_Z)` facing east, its mouth over a carcass it knows,
/// hungry; a grown loftstrider `ls` at `ls_at` facing `ls_heading`, standing, which the hound
/// sees. Returns the world, flora, fauna, the hound and the loftstrider.
fn kicker_scene(ls_at: (f64, f64), ls_heading: f64) -> (World, Flora, Fauna, u64, u64) {
    let w = arena(11);
    let flora = Flora::new(FloraConfig::default());
    let mut f = Fauna::new(config());
    let hs = pack(&mut f, &w, 2);
    let h = hs[0];
    place(&mut f, h, 8.0, MID_Z, EAST);
    place(&mut f, hs[1], 28.0, MID_Z, WEST);
    let ls = strider(&mut f, &w, false, ls_at.0, ls_at.1, ls_heading);
    let a = animal(&f, h);
    let geometry = crate::body_of(&f.config, &a).expect("a body");
    let (x, z) = crate::body::mouth_columns(&w.view(), &a.pose, &geometry)[0];
    let site = Site { x: x.rem_euclid(i64::from(W)) as u32, y: a.site.y, z };
    // REMAINS: a dead frondgrazer under its mouth.
    let kill = f.lay_remains(site, Founder::Browser, 5.0, 0.0, VOXEL_M).expect("a body is laid");
    f.side_mut(|s| { s.hounds.entry(h).or_default().carcass = Some(kill); });
    // A kick costs more than any meal: the carcass is never worth the kicker's kicks (follow-up
    // 2 weighs it, [`weigh_carcass`]; these cases are the keeping clear).
    f.config_mut().founders[CH.index()].pack.as_mut().expect("the pack table").tactics.wound_cost = 1e9;
    sees(&mut f, h, &[(ls, class::PREY)]);
    (w, flora, f, h, ls)
}

/// The loftstrider `ls` in hound `h`'s record shown in guard stance.
fn shows_guard(f: &mut Fauna, h: u64, ls: u64) {
    f.side_mut(|s| {
        let p = s.percepts.get_mut(&h).expect("a record");
        let k = p.tracks[..usize::from(p.n)].iter_mut().find(|t| t.id == ls).expect("its track");
        k.stance = crate::perception::stance::GUARD;
    });
}

/// The distance hound `h` keeps from loftstrider `ls` under `keep_clear`, from its track.
fn keep_of(f: &Fauna, ls: u64) -> f64 {
    tac(f).clear_lengths * length(f, ls)
}

/// **A hound eating at its carcass beside a kicker that kicked it leaves the carcass** (VH-FEED-KICK):
/// with the kick felt (the step's hook, [`felt_kick`]) and the kicker inside `clear_lengths` of its
/// lengths behind it, its next sample walks away from the kicker, feeding off, labelled a give-up
/// on the kicker; with the switch off, the kicker past that distance, or the felt kick older than
/// `kick_memory_s`, it eats on.
#[test]
fn a_hound_eating_beside_a_kicker_that_kicked_it_walks_away_from_it() {
    let leaves = |f: &mut Fauna, w: &World, flora: &Flora, h: u64| {
        let act = decide(f, w, flora, h);
        (act, f.side().hound_teach.get(&h).map(|t| (t.held, t.subject)))
    };
    // The kicker behind it (west), inside the distance: away is the way it faces.
    let probe = kicker_scene((8.0 - 1.0, MID_Z), EAST);
    let inside = 0.5 * keep_of(&probe.2, probe.4);
    let (w, flora, mut f, h, ls) = kicker_scene((8.0 - inside, MID_Z), EAST);
    let (act, _) = leaves(&mut f, &w, &flora, h);
    assert_eq!(act.feed, 1.0, "before any kick it eats: {act:?}");
    f.lane(|cx| felt_kick(cx, h, ls));
    assert_eq!(f.side().hounds[&h].kick_seen(ls), Some(f.tick), "the kick felt is remembered with its kicker");
    sees(&mut f, h, &[(ls, class::PREY)]);
    let (act, label) = leaves(&mut f, &w, &flora, h);
    assert_eq!(act.feed, 0.0, "off the carcass: {act:?}");
    assert!(act.forward > 0.0 && act.turn.abs() < 1e-9, "straight on, away from the kicker behind it: {act:?}");
    let (held, subject) = label.expect("a label");
    assert_eq!(held, "give_up");
    assert!(matches!(subject, Subject::Body { id, .. } if id == ls), "on the kicker: {subject:?}");

    // The kicker ahead of it: it turns away, standing (no step toward the hoof), not eating.
    let (w, flora, mut f, h, ls) = kicker_scene((8.0 + inside, MID_Z + 0.1), WEST);
    f.lane(|cx| felt_kick(cx, h, ls));
    sees(&mut f, h, &[(ls, class::PREY)]);
    let act = decide(&mut f, &w, &flora, h);
    assert!(act.feed == 0.0 && act.forward == 0.0 && act.turn.abs() > 0.0, "turning from it: {act:?}");

    // The switch off: it eats on (and the felt kick is not remembered).
    let (w, flora, mut f, h, ls) = kicker_scene((8.0 - inside, MID_Z), EAST);
    f.config_mut().founders[CH.index()].pack.as_mut().unwrap().tactics.keep_clear = false;
    f.lane(|cx| felt_kick(cx, h, ls));
    assert_eq!(f.side().hounds[&h].kick_seen(ls), None, "off: no felt kick");
    let now = f.tick;
    f.side_mut(|s| { s.hounds.entry(h).or_default().saw_kick(ls, now); });
    sees(&mut f, h, &[(ls, class::PREY)]);
    assert_eq!(decide(&mut f, &w, &flora, h).feed, 1.0, "off: it eats on beside the kicker");

    // Past the distance: it eats on.
    let probe = kicker_scene((8.0 - 1.0, MID_Z), EAST);
    let past = keep_of(&probe.2, probe.4) + 0.25;
    let (w, flora, mut f, h, ls) = kicker_scene((8.0 - past, MID_Z), EAST);
    f.lane(|cx| felt_kick(cx, h, ls));
    sees(&mut f, h, &[(ls, class::PREY)]);
    assert_eq!(decide(&mut f, &w, &flora, h).feed, 1.0, "past the distance it eats on");

    // The kick older than the memory: it eats on.
    let (w, flora, mut f, h, ls) = kicker_scene((8.0 - inside, MID_Z), EAST);
    f.lane(|cx| felt_kick(cx, h, ls));
    f.tick += cubarium_voxel::ticks_at_least_one(tac(&f).kick_memory_s) + 1;
    sees(&mut f, h, &[(ls, class::PREY)]);
    assert_eq!(decide(&mut f, &w, &flora, h).feed, 1.0, "a kick past the memory: it eats on");
}

/// **A kicker in guard stance near is kept clear of before it kicks** (VH-FEED-KICK): no kick seen
/// or felt, the loftstrider shown in guard stance inside the distance, the hound leaves its
/// carcass; the same body standing without the stance is no reason to leave.
#[test]
fn a_hound_leaves_its_carcass_beside_a_kicker_in_guard_stance_and_not_beside_one_without() {
    let probe = kicker_scene((8.0 - 1.0, MID_Z), EAST);
    let inside = 0.5 * keep_of(&probe.2, probe.4);
    for guard in [false, true] {
        let (w, flora, mut f, h, ls) = kicker_scene((8.0 - inside, MID_Z), EAST);
        if guard {
            shows_guard(&mut f, h, ls);
        }
        let act = decide(&mut f, &w, &flora, h);
        if guard {
            assert!(act.feed == 0.0 && act.forward > 0.0, "guard stance: away: {act:?}");
        } else {
            assert_eq!(act.feed, 1.0, "no stance, no kick: it eats: {act:?}");
        }
    }
}

/// **A kicker out of its senses is kept clear of where it was last sensed** (VH-FEED-KICK
/// follow-up): walking away from a kicker puts it behind the hound, and a still body behind it
/// is neither seen nor heard. A hound that kicked-and-sensed kicker sent off its carcass walks on
/// away from it on the next sample with the kicker gone from its record, labelled a give-up on
/// it; once unsensed past its subject's expiry (`subject_lost_s`) it is forgotten and the hound
/// eats once its kick is no longer remembered either (`kick_memory_s`, follow-up 2). A guarding
/// kicker sensed again out of guard stance (no kick) is forgotten at once:
/// unsensed after that, it is no reason to leave.
#[test]
fn a_hound_keeps_clear_of_a_kicker_it_last_sensed_after_losing_it_from_its_senses() {
    let probe = kicker_scene((8.0 - 1.0, MID_Z), EAST);
    let inside = 0.5 * keep_of(&probe.2, probe.4);
    let off = |f: &mut Fauna, w: &World, flora: &Flora, h: u64| {
        let act = decide(f, w, flora, h);
        (act, f.side().hound_teach.get(&h).map(|t| (t.held, t.subject)))
    };

    // Kicked by the kicker behind it, sensing it: away.
    let (w, flora, mut f, h, ls) = kicker_scene((8.0 - inside, MID_Z), EAST);
    f.lane(|cx| felt_kick(cx, h, ls));
    sees(&mut f, h, &[(ls, class::PREY)]);
    let (act, _) = off(&mut f, &w, &flora, h);
    assert!(act.feed == 0.0 && act.forward > 0.0, "sensed: away: {act:?}");
    // Next sample the kicker is out of its senses: still away, on that kicker.
    f.tick += 1;
    sees(&mut f, h, &[]);
    let (act, label) = off(&mut f, &w, &flora, h);
    assert!(act.feed == 0.0 && act.forward > 0.0, "out of its senses: still away: {act:?}");
    let (held, subject) = label.expect("a label");
    assert_eq!(held, "give_up");
    assert!(matches!(subject, Subject::Body { id, .. } if id == ls), "on the kicker it last sensed: {subject:?}");
    // Unsensed past its subject's expiry with its kick still remembered (follow-up 2): still
    // away; past the kick's memory, forgotten, it eats.
    let lost = f.config.founder(CH).intent.subject_lost_s;
    let kick_memory = tac(&f).kick_memory_s;
    assert!(lost < kick_memory, "the case needs the kick remembered past the expiry");
    let kicked_at = f.tick - 1;
    f.tick += cubarium_voxel::ticks_at_least_one(lost) + 1;
    sees(&mut f, h, &[]);
    let act = decide(&mut f, &w, &flora, h);
    assert!(act.feed == 0.0 && act.forward > 0.0, "past the expiry, its kick remembered: still away: {act:?}");
    // Sent off the carcass it fed at by a kicker it judged not worth the kicks, it gave the
    // carcass up (follow-up 3): it eats past the kick's memory and the give-up's shun.
    let shun = tac(&f).shun_s.max(tac(&f).rest_s);
    f.tick = kicked_at + cubarium_voxel::ticks_at_least_one(kick_memory.max(shun)) + 1;
    sees(&mut f, h, &[]);
    assert_eq!(decide(&mut f, &w, &flora, h).feed, 1.0, "past the kick's memory it eats");

    // Guard stance only: away; sensed again standing plain it is no longer kept clear of, and
    // once out of its senses it is not remembered as guarding. (The carcass it was sent off is
    // given up, follow-up 3: the kicker's memory is read, not the meal.)
    let (w, flora, mut f, h, ls) = kicker_scene((8.0 - inside, MID_Z), EAST);
    shows_guard(&mut f, h, ls);
    assert_eq!(decide(&mut f, &w, &flora, h).feed, 0.0, "guard stance: away");
    let kept = |f: &Fauna| f.side().kickers_seen.get(&h).is_some_and(|v| v.iter().any(|k| k.id == ls));
    assert!(kept(&f), "guard stance: remembered");
    f.tick += 1;
    sees(&mut f, h, &[(ls, class::PREY)]);
    let _ = decide(&mut f, &w, &flora, h);
    assert!(!kept(&f) && keep_clear(&f, index(&f, h), &w.view(), &tac(&f), None, cubarium_voxel::WrapM::ring(RING, f64::INFINITY)).is_none(), "sensed out of the stance: not kept clear of");
    f.tick += 1;
    sees(&mut f, h, &[]);
    let _ = decide(&mut f, &w, &flora, h);
    assert!(!kept(&f) && keep_clear(&f, index(&f, h), &w.view(), &tac(&f), None, cubarium_voxel::WrapM::ring(RING, f64::INFINITY)).is_none(), "then unsensed: not remembered as guarding");

    // The switch off: nothing remembered.
    let (w, flora, mut f, h, ls) = kicker_scene((8.0 - inside, MID_Z), EAST);
    f.config_mut().founders[CH.index()].pack.as_mut().unwrap().tactics.keep_clear = false;
    shows_guard(&mut f, h, ls);
    let _ = decide(&mut f, &w, &flora, h);
    assert!(!f.side().kickers_seen.contains_key(&h), "off: no kicker remembered");
}

/// **Off its hunt every kicker counts; on a hunt, not the hunted lineage's** (VH-FEED-KICK):
/// [`keep_clear`] meets a guarding loftstrider near when the hound hunts nothing or another
/// lineage, and leaves it to the chase's own `dc` rule when the hound hunts loftstriders.
#[test]
fn keep_clear_skips_kickers_of_the_hunted_lineage() {
    let probe = kicker_scene((8.0 - 1.0, MID_Z), EAST);
    let inside = 0.5 * keep_of(&probe.2, probe.4);
    let (w, _flora, mut f, h, ls) = kicker_scene((8.0 - inside, MID_Z), EAST);
    shows_guard(&mut f, h, ls);
    let i = index(&f, h);
    let t = tac(&f);
    let (_, k) = keep_clear(&f, i, &w.view(), &t, None, cubarium_voxel::WrapM::ring(RING, f64::INFINITY)).expect("hunting nothing: kept clear of");
    assert_eq!(k.id, ls);
    assert!(keep_clear(&f, i, &w.view(), &t, Some(Founder::Browser.index() as u8), cubarium_voxel::WrapM::ring(RING, f64::INFINITY)).is_some(), "hunting another lineage: kept clear of");
    assert!(keep_clear(&f, i, &w.view(), &t, Some(LS.index() as u8), cubarium_voxel::WrapM::ring(RING, f64::INFINITY)).is_none(), "hunting its lineage: the chase meets it");
}

/// **At the strip's end a hound keeping clear walks along it, away from the kicker**
/// (HOUND-KICKS, the flight's EDGE rule, [`crate::vigil::along_end`]): a hound at the south end
/// with a guarding loftstrider inside its distance to its north-east (or north-west) is not
/// sent out through the end: facing along the end away from the kicker it walks; facing out
/// through the end (south), or along it toward the kicker's side, it turns first. Off the end,
/// the same scene facing south walks on (straight away is within its walking arc).
#[test]
fn at_the_strips_end_a_hound_keeping_clear_walks_along_it_away_from_the_kicker() {
    const SOUTH: f64 = std::f64::consts::PI;
    let probe = kicker_scene((8.0 - 1.0, MID_Z), EAST);
    let d = 0.4 * keep_of(&probe.2, probe.4);
    let r = crate::body_of(&probe.2.config, &animal(&probe.2, probe.3)).expect("a body").footprint_radius();
    for side in [-1.0, 1.0] {
        let (away, toward) = if side > 0.0 { (WEST, EAST) } else { (EAST, WEST) };
        for (z, label) in [(r, "at the end"), (MID_Z, "off the end")] {
            let (w, _flora, mut f, h, ls) = kicker_scene((8.0 + side * 0.6 * d, z + 0.8 * d), WEST);
            let mut facing = |heading: f64| {
                place(&mut f, h, 8.0, z, heading);
                sees(&mut f, h, &[(ls, class::PREY)]);
                shows_guard(&mut f, h, ls);
                keep_clear(&f, index(&f, h), &w.view(), &tac(&f), None, cubarium_voxel::WrapM::ring(RING, f64::INFINITY)).expect("inside its distance of a guard: kept clear of").0
            };
            let south = facing(SOUTH);
            if z > r {
                assert!(south.forward > 0.0, "{label}, kicker to side {side}: facing south it walks straight off ({south:?})");
                continue;
            }
            assert_eq!(south.forward, 0.0, "{label}, kicker to side {side}: facing out through the end it turns first ({south:?})");
            let along = facing(away);
            assert!(along.forward > 0.0 && along.turn.abs() < 1e-9, "{label}, kicker to side {side}: along the end away from it, it walks ({along:?})");
            let back = facing(toward);
            assert_eq!(back.forward, 0.0, "{label}, kicker to side {side}: along the end toward its side it turns first ({back:?})");
        }
    }
}

/// **A landed kick is felt** (VH-FEED-KICK, the step's hook): a loftstrider's kick that lands on a
/// hound (whose own controller reads nothing here) puts the kicker in the hound's kick memory at
/// the contact; with the switch off it does not.
#[test]
fn a_kick_that_lands_on_a_hound_is_remembered_with_its_kicker() {
    for on in [true, false] {
        let w = arena(13);
        let mut flora = Flora::new(FloraConfig::default());
        let mut c = config();
        c.founders[CH.index()].agility = 0.0;
        c.founders[CH.index()].pack.as_mut().unwrap().tactics.keep_clear = on;
        let mut f = Fauna::new(c);
        let hs = pack(&mut f, &w, 2);
        let h = hs[0];
        place(&mut f, hs[1], 28.0, MID_Z, WEST);
        let ls = strider(&mut f, &w, false, 8.0, MID_Z, EAST);
        let ahead = 8.0 + length(&f, ls) * 0.5 + 0.5;
        place(&mut f, h, ahead, MID_Z, EAST);
        drive(&mut f, h, 0.0, false);
        let k = f.config.founder(LS).kick.expect("the loftstrider kicks");
        let i = index(&f, ls);
        f.lane(|cx| crate::kick::request(cx, i, h, crate::kick::Source::Aimed)).expect("a kick starts");
        let w0 = animal(&f, h).wound;
        let mut contact = None;
        for _ in 0..cubarium_voxel::ticks_at_least_one(k.windup_s) + 1 {
            f.step(&w, &mut flora);
            if contact.is_none() && animal(&f, h).wound > w0 {
                contact = Some(f.tick);
            }
        }
        assert!(contact.is_some(), "the kick landed");
        let seen = f.side().hounds.get(&h).and_then(|m| m.kick_seen(ls));
        if on {
            assert!(seen.is_some(), "on: the kicker remembered");
        } else {
            assert_eq!(seen, None, "off: nothing remembered");
        }
    }
}

// ------------------------------------------------------------------ VH-FEED-KICK follow-up 2

/// A hound at x 8 facing east, its reserve at `1 − hunger` of its cap, with the carcass it knows
/// (a hound's body of carrion) ahead of it and a grown loftstrider in guard stance facing it
/// past the carcass: the carcass inside the loftstrider's kept distance (`clear_lengths` of its
/// lengths), the hound outside it. The hound sees the loftstrider. Returns the carcass's site and
/// its centre's x.
fn guarded_carcass_scene(hunger: f64) -> (World, Flora, Fauna, u64, u64, Site, f64) {
    let w = arena(17);
    let flora = Flora::new(FloraConfig::default());
    let mut f = Fauna::new(config());
    let hs = pack(&mut f, &w, 2);
    let h = hs[0];
    place(&mut f, h, 8.0, MID_Z, EAST);
    place(&mut f, hs[1], 28.0, MID_Z, WEST);
    let ls = strider(&mut f, &w, false, 20.0, MID_Z, WEST);
    let keep = keep_of(&f, ls);
    let ls_x = 8.0 + keep + 0.5;
    place(&mut f, ls, ls_x, MID_Z, WEST);
    let a = animal(&f, h);
    let site = Site { x: ((ls_x - 0.5 * keep) / VOXEL_M) as u32, y: a.site.y, z: (MID_Z / VOXEL_M) as u32 };
    let (cx, _) = centre(site, VOXEL_M);
    assert!(ls_x - cx < keep && ls_x - 8.0 > keep, "the carcass inside the kept distance, the hound outside it");
    // REMAINS: a dead frondgrazer the size of the hound lying on `site`.
    let kill = f.lay_remains(site, Founder::Browser, a.body, 0.0, VOXEL_M).expect("a body is laid");
    f.side_mut(|s| { s.hounds.entry(h).or_default().carcass = Some(kill); });
    let cap = crate::body::effective_config(&f.config, &a).reserve_of(a.body);
    animal_mut(&mut f, h).reserve = (1.0 - hunger) * cap;
    sees(&mut f, h, &[(ls, class::PREY)]);
    shows_guard(&mut f, h, ls);
    (w, flora, f, h, ls, site, cx)
}

fn tactics_mut(f: &mut Fauna) -> &mut Tactics {
    &mut f.config_mut().founders[CH.index()].pack.as_mut().expect("the pack table").tactics
}

fn held_of(f: &Fauna, h: u64) -> (&'static str, Subject) {
    f.side().hound_teach.get(&h).map(|t| (t.held, t.subject)).expect("a label")
}

/// **A fed hound gives up a carcass a kicker guards and holds off it as a hunt give-up shuns
/// its prey** (VH-FEED-KICK follow-up 2, [`weigh_carcass`]; follow-up 3, [`give_up_carcass`]):
/// the hound sated (hunger 0), each expected kick costing far more than the carcass is worth to
/// it, does not go to it or feed, is labelled a give-up on the kicker, keeps the carcass in mind
/// and shuns it, and starts its rest off (`rest_s`). The kicker then moves past its kept distance
/// of the carcass: within `shun_s` the hound still does not go to it; in an emergency it does;
/// past `shun_s` it walks to it. A carcass only sensed (the meal step's) is given up the same.
/// With `keep_clear` off it walks to it beside the kicker.
#[test]
fn a_fed_hound_gives_up_a_guarded_carcass_and_holds_off_it_for_the_shun() {
    let (w, flora, mut f, h, ls, site, cx) = guarded_carcass_scene(0.0);
    assert!(tac(&f).kick_chance > 0.0, "the case needs a kick expected");
    tactics_mut(&mut f).wound_cost = 1e9;
    let given_at = f.tick;
    let act = decide(&mut f, &w, &flora, h);
    assert_eq!(act.feed, 0.0, "not feeding: {act:?}");
    let (held, subject) = held_of(&f, h);
    assert_eq!(held, "give_up");
    assert!(matches!(subject, Subject::Body { id, .. } if id == ls), "on the kicker: {subject:?}");
    let m = f.side().hounds[&h];
    assert_eq!(m.carcass, Some(remains_on(&f, site)), "it keeps the carcass in mind");
    assert!(m.shuns(carcass_key(remains_on(&f, site)), f.tick) && m.gave_up_tick == given_at, "shunned, resting off: {m:?}");

    // The kicker leaves: past its kept distance of the carcass. Past the rest, within the shun:
    // it does not go to the carcass.
    let keep = keep_of(&f, ls);
    place(&mut f, ls, cx + keep + 0.5, MID_Z, WEST);
    let (rest, shun) = (tac(&f).rest_s, tac(&f).shun_s);
    assert!(rest < shun, "the case needs the shun to outlast the rest");
    f.tick = given_at + cubarium_voxel::ticks_at_least_one(rest) + 1;
    sees(&mut f, h, &[(ls, class::PREY)]);
    shows_guard(&mut f, h, ls);
    let _ = decide(&mut f, &w, &flora, h);
    assert_ne!(held_of(&f, h).0, "feed", "shunned: it does not go to the carcass");
    // In an emergency the shun does not hold: it goes.
    animal_mut(&mut f, h).emergency = true;
    let act = decide(&mut f, &w, &flora, h);
    assert!(act.forward > 0.0 && held_of(&f, h).0 == "feed", "an emergency: it goes: {act:?}");
    animal_mut(&mut f, h).emergency = false;
    // Past the shun it goes.
    f.tick = given_at + cubarium_voxel::ticks_at_least_one(shun) + 1;
    sees(&mut f, h, &[(ls, class::PREY)]);
    shows_guard(&mut f, h, ls);
    let act = decide(&mut f, &w, &flora, h);
    assert!(act.forward > 0.0, "past the shun, the kicker gone from the carcass: it goes: {act:?}");
    assert_eq!(held_of(&f, h).0, "feed");

    // The carcass only sensed, not known (the meal step's): given up the same.
    let (w, flora, mut f, h, ls, site, cx) = guarded_carcass_scene(0.0);
    tactics_mut(&mut f).wound_cost = 1e9;
    f.side_mut(|s| { s.hounds.entry(h).or_default().carcass = None; });
    assert!(cx - 8.0 < f.config.hunt.carcass_scan_m, "the case needs the carcass in the scan");
    let act = decide(&mut f, &w, &flora, h);
    assert_eq!(act.feed, 0.0, "sensed only: not feeding: {act:?}");
    assert_eq!(held_of(&f, h).0, "give_up");
    assert!(matches!(held_of(&f, h).1, Subject::Body { id, .. } if id == ls));
    assert!(f.side().hounds[&h].shuns(carcass_key(remains_on(&f, site)), f.tick), "sensed only: shunned");

    // The switch off: it walks to the guarded carcass.
    let (w, flora, mut f, h, _ls, _, _) = guarded_carcass_scene(0.0);
    tactics_mut(&mut f).wound_cost = 1e9;
    tactics_mut(&mut f).keep_clear = false;
    let act = decide(&mut f, &w, &flora, h);
    assert!(act.forward > 0.0, "off: it walks to the carcass: {act:?}");
    assert_eq!(held_of(&f, h).0, "feed");
}

/// **A starving hound risks a guarded carcass; wounded, it waits** (VH-FEED-KICK follow-up 2):
/// starving (hunger 1) with `hunger_relief` 1 the kicks cost it nothing, and the carcass is
/// worth at least `commit_value` (set to 0, the walk free): it walks to the carcass, labelled
/// feed; at the carcass, inside the kicker's kept distance, it is not walked clear of the
/// kicker it dared. Wounded to `give_up_wound` (the hunt would give up), it is: off the
/// carcass, labelled a give-up.
#[test]
fn a_starving_hound_risks_a_guarded_carcass_and_a_wounded_one_does_not() {
    let (w, flora, mut f, h, ls, _site, cx) = guarded_carcass_scene(1.0);
    {
        let t = tactics_mut(&mut f);
        t.hunger_relief = 1.0;
        t.commit_value = 0.0;
        t.give_up_value = 0.0;
        t.chase_cost_per_m = 0.0;
    }
    let act = decide(&mut f, &w, &flora, h);
    assert!(act.forward > 0.0 && act.feed == 0.0, "it walks to the carcass: {act:?}");
    assert_eq!(held_of(&f, h).0, "feed");

    // At the carcass, inside the kicker's kept distance: not kept clear of it.
    let keep = keep_of(&f, ls);
    let ls_x = animal(&f, ls).pose.x;
    place(&mut f, h, cx - 0.3, MID_Z, EAST);
    assert!(ls_x - (cx - 0.3) < keep, "the hound inside the kept distance");
    f.tick += 1;
    sees(&mut f, h, &[(ls, class::PREY)]);
    shows_guard(&mut f, h, ls);
    let _ = decide(&mut f, &w, &flora, h);
    assert_eq!(held_of(&f, h).0, "feed", "dared: it feeds on");

    // Wounded as far as the hunt gives up: walked clear of the kicker.
    let wound = tac(&f).give_up_wound;
    animal_mut(&mut f, h).wound = wound;
    f.tick += 1;
    sees(&mut f, h, &[(ls, class::PREY)]);
    shows_guard(&mut f, h, ls);
    let act = decide(&mut f, &w, &flora, h);
    assert_eq!(act.feed, 0.0, "wounded: off the carcass: {act:?}");
    let (held, subject) = held_of(&f, h);
    assert_eq!(held, "give_up");
    assert!(matches!(subject, Subject::Body { id, .. } if id == ls), "on the kicker: {subject:?}");
}

/// **A carcass is weighed as the hunt weighs a prey** ([`weigh_carcass`]): no kicker kept clear
/// of over it, nothing to weigh; over it, a hungrier hound values it more, a wounded one less,
/// and a carcass with less left on it less.
#[test]
fn a_guarded_carcass_is_weighed_by_hunger_and_wound() {
    let weigh = |f: &Fauna, h: u64, site: Site| {
        let i = index(f, h);
        weigh_carcass(f, i, &tac(f), site, animal(f, h).body, VOXEL_M, cubarium_voxel::WrapM::ring(RING, f64::INFINITY))
    };
    let (_w, _flora, f, h, ls, site, _) = guarded_carcass_scene(0.5);
    let base = weigh(&f, h, site).expect("guarded: weighed");
    assert_eq!(base.over, vec![ls]);
    assert_eq!(base.kicker.id, ls);
    let i = index(&f, h);
    let less = weigh_carcass(&f, i, &tac(&f), site, 0.01 * animal(&f, h).body, VOXEL_M, cubarium_voxel::WrapM::ring(RING, f64::INFINITY)).expect("weighed");
    assert!(less.value < base.value, "less left on it: worth less");

    let (_w, _flora, f, h, _, site, _) = guarded_carcass_scene(0.9);
    assert!(weigh(&f, h, site).expect("weighed").value > base.value, "hungrier: worth more");

    let (_w, _flora, mut f, h, _, site, _) = guarded_carcass_scene(0.5);
    animal_mut(&mut f, h).wound = 0.2;
    assert!(weigh(&f, h, site).expect("weighed").value < base.value, "wounded: worth less");

    // Not in guard stance and no kick: not kept clear of, nothing to weigh.
    let (_w, _flora, mut f, h, ls, site, _) = guarded_carcass_scene(0.5);
    sees(&mut f, h, &[(ls, class::PREY)]);
    assert_eq!(weigh(&f, h, site), None);
}


// ------------------------------------------------------------------ HOUND-WOUND: lying up

/// **A hound lying up with its wound starts no hunt** (HOUND-WOUND, [`lies_up`]): sensing a
/// lone calf worth committing to (unwounded it commits), with its wound at `lie_up_wound` it
/// takes no target: no test, no commitment, labelled rest; nor a family (no test). Healed to
/// just under `hunt_again_wound`, its next sample commits to the calf.
#[test]
fn a_hound_at_the_lie_up_wound_starts_no_hunt_and_hunts_again_healed_under_the_resume_wound() {
    // Unwounded, the calf is worth committing to.
    let (w, flora, mut f, [h, _], calf) = lone_calf_scene();
    sees(&mut f, h, &[(calf, class::PREY)]);
    decide(&mut f, &w, &flora, h);
    assert!(f.side().hounds[&h].committed && f.side().hounds[&h].target == Some(calf), "unwounded: it commits");

    let (w, flora, mut f, [h, _], calf) = lone_calf_scene();
    let t = tac(&f);
    assert!(t.hunt_again_wound < t.lie_up_wound, "the case needs a band between the thresholds");
    animal_mut(&mut f, h).wound = t.lie_up_wound;
    sees(&mut f, h, &[(calf, class::PREY)]);
    decide(&mut f, &w, &flora, h);
    let m = f.side().hounds.get(&h).copied().unwrap_or_default();
    assert_eq!(m.target, None, "lying up: no target: {m:?}");
    assert_eq!((f.ledger.hound_tests, f.ledger.pack_chases), (0, 0), "no test, no chase");
    assert_eq!(f.side().hound_teach[&h].held, "rest");

    let period = cubarium_voxel::ticks_at_least_one(f.config.manifest(CH).controller_period_s);
    animal_mut(&mut f, h).wound = t.hunt_again_wound - 1e-6;
    f.tick += period;
    sees(&mut f, h, &[(calf, class::PREY)]);
    decide(&mut f, &w, &flora, h);
    let m = f.side().hounds[&h];
    assert!(m.committed && m.target == Some(calf), "healed under the resume wound: it commits: {m:?}");

    // A family: not tested while lying up.
    let (w, flora, mut f, h, fam) = family_scene();
    if let Some(p) = f.config_mut().founders[CH.index()].pack.as_mut() {
        p.tactics.test_floor = f64::MIN;
    }
    let all: Vec<(u64, u8)> = fam.iter().map(|&id| (id, class::PREY)).collect();
    animal_mut(&mut f, h).wound = tac(&f).lie_up_wound;
    sees(&mut f, h, &all);
    decide(&mut f, &w, &flora, h);
    assert_eq!((f.side().hounds.get(&h).and_then(|m| m.target), f.ledger.hound_tests), (None, 0), "no test while lying up");
    animal_mut(&mut f, h).wound = 0.0;
    f.tick += 1;
    sees(&mut f, h, &all);
    decide(&mut f, &w, &flora, h);
    assert_eq!(f.ledger.hound_tests, 1, "healed: it tests the family");
}

/// **Lying up holds while it heals through the band** (HOUND-WOUND hysteresis): laid up at
/// `lie_up_wound`, then healing down through points between the two thresholds, it takes no
/// target at any; a hound never laid up with the same wounds in the band hunts the calf (the
/// band bars only a hound already lying up).
#[test]
fn a_hound_lying_up_stays_barred_while_it_heals_between_the_thresholds() {
    let (w, flora, mut f, [h, _], calf) = lone_calf_scene();
    let t = tac(&f);
    let period = cubarium_voxel::ticks_at_least_one(f.config.manifest(CH).controller_period_s);
    animal_mut(&mut f, h).wound = t.lie_up_wound;
    sees(&mut f, h, &[(calf, class::PREY)]);
    decide(&mut f, &w, &flora, h);
    let band: Vec<f64> = (1..=4).map(|k| t.lie_up_wound - (t.lie_up_wound - t.hunt_again_wound) * f64::from(k) / 5.0).collect();
    for &wound in &band {
        animal_mut(&mut f, h).wound = wound;
        f.tick += period;
        sees(&mut f, h, &[(calf, class::PREY)]);
        decide(&mut f, &w, &flora, h);
        assert_eq!(f.side().hounds.get(&h).and_then(|m| m.target), None, "wound {wound}: still lying up");
    }
    assert_eq!(f.ledger.hound_tests + f.ledger.pack_chases, 0);

    for &wound in &band {
        let (w, flora, mut f, [h, _], calf) = lone_calf_scene();
        animal_mut(&mut f, h).wound = wound;
        sees(&mut f, h, &[(calf, class::PREY)]);
        decide(&mut f, &w, &flora, h);
        assert_eq!(f.side().hounds[&h].target, Some(calf), "wound {wound}, never laid up: it hunts");
    }
}

/// **After a give-up beside a kicker it backs away from the kicker** (HOUND-WOUND): committed
/// to a lone calf, a grown loftstrider behind it, between it and its den, outside the distance
/// `keep_clear` keeps but inside `retreat_m`; kicked by it to `give_up_wound`, it gives up, and
/// over the next samples (the sim stepping, its senses live) its distance to the kicker grows,
/// though its den lies past the kicker.
#[test]
fn after_a_give_up_beside_a_kicker_the_hound_backs_away_from_it() {
    let w = arena(17);
    let mut flora = Flora::new(FloraConfig::default());
    let mut c = config();
    c.founders[CH.index()].senses = crate::SenseTable {
        live: true,
        sight_m: 12.0,
        sight_night_m: 12.0,
        sight_still_fraction: 1.0,
        sight_half_angle_deg: 180.0,
        hearing_m: 0.0,
        hearing_min: 1e-12,
        ..crate::SenseTable::default()
    };
    c.perception.remote_hz = f64::from(crate::TICK_HZ);
    let mut f = Fauna::new(c);
    let hs = pack(&mut f, &w, 2);
    let h = hs[0];
    let x0 = 14.0;
    place(&mut f, h, x0, MID_Z, EAST);
    place(&mut f, hs[1], 28.0, MID_Z, WEST);
    let calf = strider(&mut f, &w, true, 20.0, MID_Z, EAST);
    let probe = strider(&mut f, &w, false, 2.0, MID_Z + 6.0, EAST);
    let (keep, t) = (keep_of(&f, probe), tac(&f));
    let gap0 = keep + 1.0;
    assert!(gap0 < t.retreat_m, "the case needs the kicker inside retreat_m and outside the kept distance");
    assert!(x0 - gap0 > 1.0, "the kicker between the hound and its den");
    place(&mut f, probe, x0 - gap0, MID_Z, EAST);
    let ls = probe;
    sees(&mut f, h, &[(calf, class::PREY), (ls, class::PREY)]);
    decide(&mut f, &w, &flora, h);
    assert!(f.side().hounds[&h].committed && f.side().hounds[&h].target == Some(calf), "committed to the calf");
    f.lane(|cx| felt_kick(cx, h, ls));
    animal_mut(&mut f, h).wound = t.give_up_wound;
    f.tick += 1;
    sees(&mut f, h, &[(calf, class::PREY), (ls, class::PREY)]);
    decide(&mut f, &w, &flora, h);
    assert_eq!(f.side().hounds[&h].target, None, "given up");
    let d = |f: &Fauna| {
        let (a, k) = (animal(f, h), animal(f, ls));
        let (dx, dz) = crate::pose::wrapped_delta(a.pose.x, a.pose.z, k.pose.x, k.pose.z, cubarium_voxel::WrapM::ring(RING, f64::INFINITY));
        dx.hypot(dz)
    };
    let period = cubarium_voxel::ticks_at_least_one(f.config.manifest(CH).controller_period_s);
    let mut ds = vec![d(&f)];
    for _ in 0..8 {
        for _ in 0..period {
            f.step(&w, &mut flora);
        }
        ds.push(d(&f));
    }
    assert!(ds.windows(2).all(|p| p[1] >= p[0] - 1e-6), "its distance to the kicker never shrinks: {ds:?}");
    assert!(ds.last().unwrap() > &(ds[0] + 0.5), "it grows: {ds:?}");
}

// ------------------------------------------------------------------ SCENT-CARRION: the trail

/// Steps the scent field `updates` times (0.5 s each) over the bodies as they stand.
fn settle_scent(f: &mut Fauna, w: &World, flora: &Flora, updates: u32) {
    for _ in 0..updates {
        let mut field = std::mem::take(&mut f.scent);
        field.update_with(&w.view(), &flora.view(), &f.animals(), f.view().remains, &f.config);
        f.scent = field;
    }
}

/// Lays `organic` of carrion on the plain at `x_m` on the middle row: a dead body (`record`:
/// REMAINS, a remains record lying on that face alone) or a smear on the ground (no body,
/// which no mouth takes).
fn lay_carrion(flora: &mut Flora, f: &mut Fauna, x_m: f64, organic: f64, record: bool) -> Site {
    let site = Site { x: (x_m / VOXEL_M) as u32, y: SURFACE_Y, z: (MID_Z / VOXEL_M) as u32 };
    if record {
        f.lay_remains(site, Founder::Browser, organic, 0.0, VOXEL_M).expect("a body is laid");
    } else {
        assert!(flora.deposit(site, cubarium_voxel_flora::Deposit { kind: cubarium_voxel_flora::DepositKind::Carrion, organic, mineral: 0.05 * organic, energy: organic }));
    }
    site
}

/// REMAINS: the remains id of the dead body lying on `site`.
fn remains_on(f: &Fauna, site: Site) -> u64 {
    f.view().remains.iter().find(|r| r.site == site).expect("a body lies there").id
}

/// A pack of two on the arena: hound `h` at x 8 facing east, hungry, its packmate far west
/// (x 28 on the 32 m ring is 12 m behind it); a carcass of a hound's body `ahead_m` east of it,
/// beyond its carcass scan, and the scent field settled (`settle` updates). The hound senses
/// no body.
fn trail_scene(ahead_m: f64, record: bool, settle: u32, configure: impl FnOnce(&mut FaunaConfig)) -> (World, Flora, Fauna, u64, Site) {
    let w = arena(23);
    let mut flora = Flora::new(FloraConfig::default());
    let mut c = config();
    configure(&mut c);
    let mut f = Fauna::new(c);
    let hs = pack(&mut f, &w, 2);
    let h = hs[0];
    place(&mut f, h, 8.0, MID_Z, EAST);
    place(&mut f, hs[1], 28.0, MID_Z, WEST);
    let body = animal(&f, h).body;
    let site = lay_carrion(&mut flora, &mut f, 8.0 + ahead_m, body, record);
    settle_scent(&mut f, &w, &flora, settle);
    set_percept(&mut f, h, &[]);
    (w, flora, f, h, site)
}

/// How far east of the hound the carcass in [`trail_scene`] lies: its scan and 5 m more.
fn beyond_scan(c: &FaunaConfig) -> f64 {
    c.hunt.carcass_scan_m + 5.0
}

/// The Veilhound follows carrion (it is an active hunter, eats carrion and smells); with the
/// switch off no lineage does.
#[test]
fn the_veilhound_follows_carrion_and_the_switch_turns_every_lineage_off() {
    let mut c = FaunaConfig::default();
    assert!(crate::perception::follows_carrion(&c, CH));
    assert!(crate::perception::patch_channels(&c, CH)[crate::ScentChannel::Carrion.index()]);
    c.hunt.carrion_scent = false;
    assert!(Founder::ALL.iter().all(|&g| !crate::perception::follows_carrion(&c, g)));
}

/// **A hungry hound smells a carcass beyond its scan and walks up the scent** (SCENT-CARRION):
/// off a hunt, with nothing in its carcass scan, it reads the carrion gradient (east, toward
/// the carcass) at its smell floor or above and walks there, feed off, labelled feeding; one
/// trail sample is booked.
#[test]
fn a_hound_beyond_its_scan_walks_up_the_carrion_scent() {
    let (w, flora, mut f, h, _site) = trail_scene(beyond_scan(&FaunaConfig::default()), true, 600, |_| {});
    let act = decide(&mut f, &w, &flora, h);
    let r = f.percept(h).expect("a record").scent[crate::ScentChannel::Carrion.index()];
    assert!(r.level >= f.config.founder(CH).senses.smell_min && r.gx > 0.0, "fixture: it smells the carcass east of it: {r:?}");
    assert_eq!(f.ledger.carrion_trail_samples, 1, "{}", decision(&f, act, h));
    assert!(act.forward > 0.0 && act.feed == 0.0 && act.turn.abs() < 0.5, "it walks east, feed off: {act:?}");
    assert_eq!(held_of(&f, h).0, "feed");
}

/// **No scent, no detour**: the same scene with the carrion scent switch off, and with the
/// switch on but no carrion scent laid (`scent.carrion_per_s` 0), takes no trail: no trail
/// sample, and not labelled feeding.
#[test]
fn without_the_carrion_scent_the_hound_takes_no_trail() {
    let ahead = beyond_scan(&FaunaConfig::default());
    for (name, cfg) in [("switch off", (|c: &mut FaunaConfig| c.hunt.carrion_scent = false) as fn(&mut FaunaConfig)), ("nothing laid", |c: &mut FaunaConfig| c.scent.carrion_per_s = 0.0)] {
        let (w, flora, mut f, h, _site) = trail_scene(ahead, true, 600, cfg);
        let act = decide(&mut f, &w, &flora, h);
        assert_eq!(f.ledger.carrion_trail_samples, 0, "{name}: {}", decision(&f, act, h));
        assert_ne!(held_of(&f, h).0, "feed", "{name}");
    }
}

/// **The trail ends at the carcass and the hound eats there**: stepped as the world steps it,
/// the hound reaches the carcass it smelled beyond its scan and eats carrion; the trail is booked
/// as a find.
#[test]
fn a_hound_on_a_carrion_trail_reaches_the_carcass_and_eats() {
    let (w, mut flora, mut f, h, site) = trail_scene(beyond_scan(&FaunaConfig::default()), true, 600, |_| {});
    let before = f.ledger.eaten_carrion_by_founder[CH.index()];
    let max = (90.0 * f64::from(cubarium_voxel::TICK_HZ)) as u32;
    let ate = fixture::step_until(&mut f, &w, &mut flora, max, |fa| fa.ledger.eaten_carrion_by_founder[CH.index()] > before);
    let a = animal(&f, h);
    let (cx, cz) = centre(site, VOXEL_M);
    assert!(ate.is_some(), "it eats within 90 s: at ({:.2}, {:.2}), the carcass at ({cx:.2}, {cz:.2}); {}", a.pose.x, a.pose.z, decision(&f, Actions::REST, h));
    assert!(f.ledger.carrion_trail_samples > 0 && f.ledger.carrion_trail_finds > 0, "by the trail: {} samples, {} finds", f.ledger.carrion_trail_samples, f.ledger.carrion_trail_finds);
    assert!(dist((a.pose.x, a.pose.z), (cx, cz)) <= f.config.hunt.carcass_scan_m, "it ate at the carcass");
}

/// **A carcass it knows comes before one it smells** (the carcass rule's order): its kill a
/// metre ahead (a carcass it knows, in its scan) and a bigger carcass beyond its scan whose
/// scent it reads: it goes to its kill and takes no trail.
#[test]
fn a_hound_with_its_kill_in_reach_eats_there_not_up_a_farther_scent() {
    let (w, mut flora, mut f, h, _far) = trail_scene(beyond_scan(&FaunaConfig::default()), true, 600, |_| {});
    let body = 0.25 * animal(&f, h).body;
    let at = lay_carrion(&mut flora, &mut f, 9.0, body, true);
    let kill = remains_on(&f, at);
    f.side_mut(|s| { s.hounds.entry(h).or_default().carcass = Some(kill); });
    let act = decide(&mut f, &w, &flora, h);
    assert_eq!(f.ledger.carrion_trail_samples, 0, "{}", decision(&f, act, h));
    assert_eq!(held_of(&f, h).0, "feed");
    assert_eq!(f.side().hounds[&h].carcass, Some(kill), "its kill stays the carcass it knows");
}

/// **A trail that finds nothing is given up** (`carrion_trail_give_up_s`): carrion with no
/// carcass record (no mouth takes it) beyond its scan. Sample after sample it walks up the
/// scent until the trail has run the give-up; then the trail ends, booked once, the place is
/// remembered fruitless, and from there it takes the trail no more.
#[test]
fn a_carrion_trail_that_finds_no_carcass_is_given_up_and_not_taken_again() {
    let (w, flora, mut f, h, _smear) = trail_scene(beyond_scan(&FaunaConfig::default()), false, 600, |_| {});
    let period = f.config.manifest(CH).cadence_ticks();
    let give_up = f.config.hunt.carrion_trail_give_up_s;
    let bound = (give_up / (period as f64 * DT)).ceil() as usize + 3;
    let start = f.tick;
    let mut ended = None;
    for _ in 0..bound {
        f.tick += period;
        set_percept(&mut f, h, &[]);
        decide(&mut f, &w, &flora, h);
        if f.ledger.carrion_trail_give_ups > 0 {
            ended = Some(f.tick);
            break;
        }
    }
    let ended = ended.expect("given up within the bound");
    let ran = (ended - start - period) as f64 * DT;
    assert!(ran >= give_up && ran < give_up + 2.0 * period as f64 * DT, "it ran the give-up: {ran} s against {give_up} s");
    let samples = f.ledger.carrion_trail_samples;
    for _ in 0..3 {
        f.tick += period;
        set_percept(&mut f, h, &[]);
        decide(&mut f, &w, &flora, h);
    }
    assert_eq!((f.ledger.carrion_trail_samples, f.ledger.carrion_trail_give_ups), (samples, 1), "no trail from the given-up place");
}

// ------------------------------------------------------------------ SCENT-CARRION: independent tests
//
// Written from the package's requirements (SCENT-CARRION-TESTS brief), not from the
// implementation: whole-scene stepping where the claim is about where a hound goes and what it
// eats; single samples where it is about which rule wins. Every knob a case leans on is read
// from the config or set explicitly by the case.

/// Matter in the closed scene, per stock, with what has left it booked back in: the plants'
/// ground and the bodies, plus respiration (organic) and heat (energy), plus anything the
/// fauna layer removed. Eating, spillage and dung only move matter inside this sum.
fn closed_totals(f: &Fauna, flora: &Flora) -> [f64; 3] {
    let v = f.view();
    let l = v.ledger;
    let flora = flora.view();
    [
        // REMAINS: a dead body's rot leaves the system from this layer.
        flora.organic() + v.organic() + l.respired_out + l.decomposed_organic_out + l.removed_organic_out,
        // A face's first deposit provisions its ground's mineral (`seeded_mineral_in`): a dead
        // body's face gets its ground when it first sheds, not when it dies.
        flora.mineral() + v.mineral() + l.removed_mineral_out - flora.ledger.seeded_mineral_in,
        flora.energy() + v.energy() + l.heat_out + l.decomposed_energy_out + l.removed_energy_out,
    ]
}

/// The carrion on face `s`: its ground pool and the organic matter of the dead bodies lying
/// there (REMAINS).
fn carrion_at(f: &Fauna, flora: &Flora, s: Site) -> f64 {
    flora.view().ground_at(s).map_or(0.0, |g| g.carrion) + f.view().remains.iter().filter(|r| r.site == s).map(|r| r.held.organic).sum::<f64>()
}

fn ticks_s(s: f64) -> u32 {
    (s * f64::from(cubarium_voxel::TICK_HZ)).ceil() as u32
}

/// **A trail ends in a meal and the pack is called as at a kill, with every unit of matter
/// accounted for**: the hound starts beyond its scan, walks the scent, eats at that carcass (the
/// carrion the site lost is exactly what the Veilhounds' mouths took), howls the regroup howl
/// from the carcass, and the scene's organic, mineral and energy close to rounding. Rejects a
/// trail that stalls short of the scan, a feed that skips the carcass rule's howl, and a feed
/// path that creates or loses matter.
#[test]
fn scent_trail_meal_is_eaten_at_the_carcass_with_the_howl_and_matter_conserved() {
    let (w, mut flora, mut f, h, site) = trail_scene(beyond_scan(&FaunaConfig::default()), true, 600, |_| {});
    let (cx, cz) = centre(site, VOXEL_M);
    let a0 = animal(&f, h);
    assert!(dist((a0.pose.x, a0.pose.z), (cx, cz)) > f.config.hunt.carcass_scan_m, "fixture: beyond its scan");
    let t0 = closed_totals(&f, &flora);
    let c0 = carrion_at(&f, &flora, site);
    let mut howled_at_carcass = false;
    let scan = f.config.hunt.carcass_scan_m;
    let max = ticks_s(90.0);
    let ate = fixture::step_until(&mut f, &w, &mut flora, max, |fa| fa.ledger.eaten_carrion_by_founder[CH.index()] > 0.0);
    assert!(ate.is_some(), "it eats within 90 s: {}", decision(&f, Actions::REST, h));
    assert!(f.ledger.carrion_trail_samples > 0, "it got there by the trail");
    // The howl: the carcass it now knows calls the pack, as at a kill.
    fixture::step_until(&mut f, &w, &mut flora, ticks_s(10.0), |fa| {
        let a = animal(fa, h);
        howled_at_carcass |= dist((a.pose.x, a.pose.z), (cx, cz)) <= scan && fa.calls.iter().any(|c| c.caller == h && usize::from(c.kind) == REGROUP_HOWL);
        howled_at_carcass
    });
    assert!(howled_at_carcass, "it howls the regroup howl at the carcass: {}", decision(&f, Actions::REST, h));
    let taken = c0 - carrion_at(&f, &flora, site);
    let eaten = f.ledger.eaten_carrion_by_founder[CH.index()];
    // REMAINS: the body rots as it lies, so the site lost what the mouths took and its rot.
    let rotted = f.ledger.decomposed_organic_out;
    assert!(taken > 0.0 && (taken - eaten - rotted).abs() <= 1e-9 * c0, "the site lost what the mouths took and the rot: {taken} vs {eaten} + {rotted}");
    let t1 = closed_totals(&f, &flora);
    for (k, what) in ["organic", "mineral", "energy"].iter().enumerate() {
        assert!((t1[k] - t0[k]).abs() <= 1e-9 * t0[k].abs().max(1.0), "{what}: {} -> {}", t0[k], t1[k]);
    }
    fixture::assert_closes(&f, "after the trail and the meal");
}

/// **Round a wall the way the scent goes round**: a rock wall stands across the line between
/// the hound and a carcass beyond its scan, open only at the far end of the arena's depth. The
/// scent comes round through the gap, so the gradient the hound reads points toward the gap
/// side (+z), and it walks round and eats. Rejects a trail that heads straight at the carcass
/// (it would press into the wall until the give-up) and a gradient that leaks through rock.
#[test]
fn a_hound_walks_round_a_wall_the_way_the_carrion_scent_comes_round() {
    let mut w = arena(31);
    // Columns 48–49 (x 12–12.5 m), rows 0–47 (z 0–12 m): the gap is z 12–16 m.
    wall(&mut w, (48, 49), (0, 47), 8);
    let mut flora = Flora::new(FloraConfig::default());
    let mut f = Fauna::new(config());
    let hs = pack(&mut f, &w, 2);
    let h = hs[0];
    place(&mut f, h, 8.0, MID_Z, EAST);
    place(&mut f, hs[1], 28.0, MID_Z, WEST);
    let body = animal(&f, h).body;
    let site = lay_carrion(&mut flora, &mut f, 16.0, body, true);
    assert!(8.0 > f.config.hunt.carcass_scan_m, "fixture: the carcass is beyond the scan");
    settle_scent(&mut f, &w, &flora, 600);
    set_percept(&mut f, h, &[]);
    decide(&mut f, &w, &flora, h);
    let r = f.percept(h).expect("a record").scent[crate::ScentChannel::Carrion.index()];
    assert!(r.level >= f.config.founder(CH).senses.smell_min, "fixture: it smells the carcass round the wall: {r:?}");
    assert!(r.gz > 0.0, "the scent comes from the gap side: {r:?}");
    assert_eq!(f.ledger.carrion_trail_samples, 1);
    let mut max_z: f64 = 0.0;
    let ate = fixture::step_until(&mut f, &w, &mut flora, ticks_s(90.0), |fa| {
        max_z = max_z.max(animal(fa, h).pose.z);
        fa.ledger.eaten_carrion_by_founder[CH.index()] > 0.0
    });
    let a = animal(&f, h);
    let (cx, cz) = centre(site, VOXEL_M);
    assert!(ate.is_some(), "it eats within 90 s: at ({:.2}, {:.2}), max z {max_z:.2}, the carcass at ({cx:.2}, {cz:.2}); {}", a.pose.x, a.pose.z, decision(&f, Actions::REST, h));
    assert!(max_z > 12.0, "it went round by the gap: max z {max_z:.2}");
    assert_eq!(f.ledger.carrion_trail_give_ups, 0, "found, not given up");
}

/// **Two carcasses: the nearer scent wins**: equal carcasses beyond the scan, one east nearer,
/// one west farther (the ring's wrap included, the east one is nearer both ways round). The
/// hound eats at the nearer; the farther is untouched. Rejects a trail that reads the gradient's
/// sign wrong (it would walk west) or that settles between two sources.
#[test]
fn of_two_carcasses_smelled_the_hound_eats_at_the_nearer() {
    let w = arena(37);
    let mut flora = Flora::new(FloraConfig::default());
    let mut f = Fauna::new(config());
    let hs = pack(&mut f, &w, 2);
    let h = hs[0];
    let scan = f.config.hunt.carcass_scan_m;
    let (near_m, far_m) = (scan + 5.0, scan + 8.0);
    assert!(near_m + far_m < RING - far_m, "fixture: the near one is nearer round the ring too");
    place(&mut f, h, 8.0, MID_Z, 0.0);
    // The packmate beside the hound, a little behind it, so it is nearer the east carcass too.
    place(&mut f, hs[1], 9.0, MID_Z + 3.0, 0.0);
    let body = animal(&f, h).body;
    let near = lay_carrion(&mut flora, &mut f, 8.0 + near_m, body, true);
    let far = lay_carrion(&mut flora, &mut f, (8.0 - far_m).rem_euclid(RING), body, true);
    let far0 = carrion_at(&f, &flora, far);
    let near0 = carrion_at(&f, &flora, near);
    settle_scent(&mut f, &w, &flora, 600);
    set_percept(&mut f, h, &[]);
    let ate = fixture::step_until(&mut f, &w, &mut flora, ticks_s(90.0), |fa| fa.ledger.eaten_carrion_by_founder[CH.index()] > 0.0);
    assert!(ate.is_some(), "it eats within 90 s: {}", decision(&f, Actions::REST, h));
    assert!(carrion_at(&f, &flora, near) < near0, "the nearer carcass was eaten");
    // REMAINS: the body rots where it lies (`exp(-rot)` of it, to the discrete steps' 1e-4);
    // any bite would take far more.
    let r = f.view().remains.iter().find(|r| r.site == far).expect("the farther body");
    assert!((r.held.organic / (far0 * (-r.rot).exp()) - 1.0).abs() < 1e-4, "the farther carcass is untouched but for its rot: {} of {far0}", r.held.organic);
}

/// **A smelled carcass comes before a new hunt**: with a lone calf it could hunt in its senses
/// and a carcass smelled beyond its scan, a hungry hound with no hunt in hand takes the trail and
/// starts no hunt. The same scene with the switch off shows the calf is one it would hunt.
#[test]
fn a_smelled_carcass_comes_before_starting_a_hunt() {
    for scent_on in [true, false] {
        let (w, flora, mut f, h, _site) = trail_scene(beyond_scan(&FaunaConfig::default()), true, 600, |c| c.hunt.carrion_scent = scent_on);
        let calf = strider(&mut f, &w, true, 11.0, MID_Z - 3.0, EAST);
        sees(&mut f, h, &[(calf, class::PREY)]);
        let act = decide(&mut f, &w, &flora, h);
        let m = f.side().hounds.get(&h).copied().unwrap_or_default();
        if scent_on {
            assert_eq!(f.ledger.carrion_trail_samples, 1, "{}", decision(&f, act, h));
            assert_eq!(m.target, None, "no hunt started");
            assert_eq!((f.ledger.hound_tests, f.ledger.pack_chases), (0, 0));
            assert_eq!(held_of(&f, h).0, "feed");
        } else {
            assert_eq!(m.target, Some(calf), "control: the calf is a hunt it takes: {}", decision(&f, act, h));
        }
    }
}

/// **A hunt in hand is never dropped for a smell**: a hound committed to a lone calf, and one
/// testing a family (a hunt in hand not yet committed), each started before any carrion scent
/// reached it; the scent then settles round them. Next sample each keeps its quarry and takes no
/// trail.
#[test]
fn a_hunt_in_hand_is_kept_when_a_carrion_scent_arrives() {
    for committed in [true, false] {
        let (w, flora, mut f, h, _site) = trail_scene(beyond_scan(&FaunaConfig::default()), true, 0, |_| {});
        let quarry: Vec<u64> = if committed {
            vec![strider(&mut f, &w, true, 11.0, MID_Z - 3.0, EAST)]
        } else {
            tactics_mut(&mut f).test_floor = f64::MIN;
            vec![
                strider(&mut f, &w, false, 12.0, MID_Z - 4.5, EAST),
                strider(&mut f, &w, true, 12.5, MID_Z - 3.0, EAST),
                strider(&mut f, &w, false, 12.0, MID_Z - 1.5, EAST),
            ]
        };
        let all: Vec<(u64, u8)> = quarry.iter().map(|&id| (id, class::PREY)).collect();
        sees(&mut f, h, &all);
        decide(&mut f, &w, &flora, h);
        let m = f.side().hounds[&h];
        assert!(m.target.is_some_and(|t| quarry.contains(&t)) && m.committed == committed, "fixture ({committed}): a hunt in hand: {m:?}");
        assert_eq!(f.ledger.carrion_trail_samples, 0, "fixture: no scent yet");
        settle_scent(&mut f, &w, &flora, 600);
        f.tick += 1;
        sees(&mut f, h, &all);
        let act = decide(&mut f, &w, &flora, h);
        let r = f.percept(h).expect("a record").scent[crate::ScentChannel::Carrion.index()];
        assert!(r.level >= f.config.founder(CH).senses.smell_min, "fixture: now it smells the carcass: {r:?}");
        let m2 = f.side().hounds[&h];
        assert!(m2.target.is_some_and(|t| quarry.contains(&t)), "({committed}) the hunt is kept: {}", decision(&f, act, h));
        assert_eq!(f.ledger.carrion_trail_samples, 0, "({committed}) no trail: {}", decision(&f, act, h));
        assert_ne!(held_of(&f, h).0, "feed");
    }
}

/// **A sated hound takes no trail**: the same smelled carcass, the hound not hungry (not eating,
/// not in an emergency): it rests, it does not walk the scent.
#[test]
fn a_sated_hound_smelling_carrion_takes_no_trail() {
    let (w, flora, mut f, h, _site) = trail_scene(beyond_scan(&FaunaConfig::default()), true, 600, |_| {});
    animal_mut(&mut f, h).eating = false;
    assert!(!animal(&f, h).emergency, "fixture: no emergency");
    let act = decide(&mut f, &w, &flora, h);
    let r = f.percept(h).expect("a record").scent[crate::ScentChannel::Carrion.index()];
    assert!(r.level >= f.config.founder(CH).senses.smell_min, "fixture: it smells the carcass: {r:?}");
    assert_eq!(f.ledger.carrion_trail_samples, 0, "{}", decision(&f, act, h));
    assert_ne!(held_of(&f, h).0, "feed");
}

/// Steps `secs`, returning the tick of every controller sample on which the trail-sample count
/// grew, and the tick of each give-up.
fn trail_log(f: &mut Fauna, w: &World, flora: &mut Flora, secs: f64) -> (Vec<u64>, Vec<u64>) {
    let (mut samples, mut give_ups) = (Vec::new(), Vec::new());
    let (mut s0, mut g0) = (f.ledger.carrion_trail_samples, f.ledger.carrion_trail_give_ups);
    for _ in 0..ticks_s(secs) {
        f.step_with(w, flora, 1);
        if f.ledger.carrion_trail_samples > s0 {
            samples.push(f.tick);
        }
        if f.ledger.carrion_trail_give_ups > g0 {
            give_ups.push(f.tick);
        }
        (s0, g0) = (f.ledger.carrion_trail_samples, f.ledger.carrion_trail_give_ups);
    }
    (samples, give_ups)
}

/// The trail knobs for the give-up cases, set by the case: a 20 s give-up and a fruitless
/// memory far past the case's length.
fn give_up_knobs(c: &mut FaunaConfig) {
    c.hunt.carrion_trail_give_up_s = 20.0;
    c.hunt.fruitless_memory_s = 3600.0;
}

/// **A smear is never eaten, and the trail to it is given up without a loop**: carrion with no
/// carcass record (under the cut-off) laid beyond the scan, stepped as the world steps: the hound
/// walks up its scent, eats none of it, gives the trail up once after `carrion_trail_give_up_s`
/// of trail, and over the next stretch walks no trail again (the place is shunned, it does not
/// wander out and back up the same scent). Rejects a trail with no give-up (it circles the smear
/// for ever) and a shun so local that it walks straight back.
#[test]
fn a_trail_to_a_smear_is_given_up_once_and_not_walked_again() {
    let (w, mut flora, mut f, h, smear) = trail_scene(beyond_scan(&FaunaConfig::default()), false, 600, give_up_knobs);
    let mate = index_id(&f, h, 1);
    animal_mut(&mut f, mate).eating = false;
    let c0 = carrion_at(&f, &flora, smear);
    let give_up = f.config.hunt.carrion_trail_give_up_s;
    let (samples, give_ups) = trail_log(&mut f, &w, &mut flora, give_up + 45.0);
    let first = *samples.first().expect("it walks the smear's scent");
    let given = *give_ups.first().unwrap_or_else(|| panic!("given up: {} samples, last at {:?}; {}", samples.len(), samples.last(), decision(&f, Actions::REST, h)));
    let ran = (given - first) as f64 * DT;
    let period = f.config.manifest(CH).cadence_ticks() as f64 * DT;
    assert!(ran >= give_up - period && ran <= give_up + 3.0 * period, "given up after the give-up: {ran} s, knob {give_up} s");
    assert_eq!(give_ups.len(), 1, "given up once: {give_ups:?}");
    let after: Vec<u64> = samples.iter().copied().filter(|&t| t > given).collect();
    assert!(after.is_empty(), "no trail after the give-up (a loop): {} samples after tick {given}, first {:?}", after.len(), after.first());
    assert_eq!(carrion_at(&f, &flora, smear), c0, "the smear is never eaten");
    assert_eq!(f.ledger.eaten_carrion_by_founder[CH.index()], 0.0);
}

/// **A carcass eaten by another before the hound arrives**: the hound is on the trail when
/// most of the carcass is taken from under it (down past the record's cut-off, the record gone,
/// a remnant left). It does not eat the remnant, its trail ends (given up or the scent lost)
/// within the give-up, and it takes no trail again.
#[test]
fn a_carcass_eaten_before_arrival_ends_the_trail_without_a_loop() {
    let (w, mut flora, mut f, h, site) = trail_scene(beyond_scan(&FaunaConfig::default()), true, 600, give_up_knobs);
    let mate = index_id(&f, h, 1);
    animal_mut(&mut f, mate).eating = false;
    let (early, _) = trail_log(&mut f, &w, &mut flora, 3.0);
    assert!(!early.is_empty(), "fixture: on the trail");
    // REMAINS: another takes most of the body, past its spent threshold; its record ends and the
    // remnant lies on the ground.
    let kill = remains_on(&f, site);
    let organic = f.view().remains.iter().find(|r| r.id == kill).expect("the record").at_death.organic;
    let gone = f.config.remains.spent_fraction;
    let c = carrion_at(&f, &flora, site);
    let taken = f.lane(|cx| crate::remains::find_mut(&mut cx.remains, kill).map(|r| crate::remains::take(r, c - 0.5 * gone * organic)));
    assert!(taken.is_some_and(|t| t.organic > 0.0), "taken by another");
    crate::remains::end_all(&mut f, &mut flora);
    assert!(f.view().remains.is_empty() && flora.view().ground_at(site).is_some_and(|g| g.carrion > 0.0), "fixture: the record gone, a remnant left");
    let rem = carrion_at(&f, &flora, site);
    let give_up = f.config.hunt.carrion_trail_give_up_s;
    let (samples, give_ups) = trail_log(&mut f, &w, &mut flora, give_up + 40.0);
    let end = f.tick;
    let start = early[0];
    let limit = start + u64::from(ticks_s(give_up + 3.0 * f.config.manifest(CH).controller_period_s));
    assert!(samples.iter().all(|&t| t <= limit), "the trail ends within the give-up: last sample {:?}, limit {limit}, end {end}", samples.last());
    assert!(give_ups.len() <= 1, "at most one give-up: {give_ups:?}");
    assert_eq!(carrion_at(&f, &flora, site), rem, "the remnant is not eaten");
    assert_eq!(f.ledger.eaten_carrion_by_founder[CH.index()], 0.0);
}

/// The id of hound `h`'s packmate number `k` (in id order, `h` excluded).
fn index_id(f: &Fauna, h: u64, k: usize) -> u64 {
    let mut ids: Vec<u64> = f.animals().iter().filter(|a| a.founder == Some(CH) && a.id != h && crate::test_social::hound(a)).map(|a| a.id).collect();
    ids.sort_unstable();
    ids[k - 1]
}

/// **VH-STILL, the approach's dead band**: a test's open approach walks to `test_m` short of
/// the target and stops within `arrive_m` of that point, so it arrives standing up to
/// `arrive_m` beyond `test_m`. Arrived there, the test goes on to the watch (and on to its
/// rush and its end); it does not stand in the approach for good with every action off. A
/// starving juvenile Veilhound (s2a720 m871, body 438) stood 5.03 m off a resting bellwing
/// in a crown, its test in the approach for over 15 minutes, held still, while the pack's
/// patrol, which runs only with no hunt in hand, never ran. Farther out than its stop, it
/// still walks in.
#[test]
fn an_approach_that_has_arrived_short_of_test_m_goes_on_to_the_watch() {
    let (w, flora, mut f, h, fam) = family_scene();
    let t = tac(&f);
    assert!(t.arrive_m > 0.0 && t.test_m > t.arrive_m, "the approach stops within arrive_m of test_m short of it");
    let all: Vec<(u64, u8)> = fam.iter().map(|&id| (id, class::PREY)).collect();
    sees(&mut f, h, &all);
    decide(&mut f, &w, &flora, h);
    let m = f.side().hounds[&h];
    assert!(!m.committed && m.test == TestPhase::Approach, "a group is tested: {m:?}");
    let target = animal(&f, m.target.unwrap());
    let (tx, tz) = (target.pose.x, target.pose.z);
    // Farther out than its stop: it still walks in, the approach going on.
    place(&mut f, h, tx - (t.test_m + 4.0 * t.arrive_m), tz, EAST);
    f.tick += 1;
    sees(&mut f, h, &all);
    let act = decide(&mut f, &w, &flora, h);
    assert_eq!(f.side().hounds[&h].test, TestPhase::Approach, "short of its stop it approaches");
    assert!(act.forward > 0.0, "it walks in: {act:?}");
    // Where its approach stops (inside `arrive_m` of the point `test_m` short): the watch.
    place(&mut f, h, tx - (t.test_m + 0.5 * t.arrive_m), tz, EAST);
    f.tick += 1;
    sees(&mut f, h, &all);
    decide(&mut f, &w, &flora, h);
    assert_eq!(f.side().hounds[&h].test, TestPhase::Watch, "arrived, it watches: {:?}", f.side().hounds[&h]);
    // Standing there, the test runs to its end: a commitment or a break-off, not a hold.
    let step = cubarium_voxel::ticks_at_least_one(0.25);
    let end = cubarium_voxel::ticks_at_least_one(t.test_watch_s + t.test_rush_s + 1.0);
    let start = f.tick;
    while f.tick < start + end && f.side().hounds[&h].target.is_some() && !f.side().hounds[&h].committed {
        f.tick += step;
        sees(&mut f, h, &all);
        decide(&mut f, &w, &flora, h);
    }
    let m = f.side().hounds[&h];
    assert!(m.target.is_none() || m.committed, "the test ended: {m:?}");
}
