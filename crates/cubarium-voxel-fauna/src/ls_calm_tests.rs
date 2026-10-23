//! **LS-CALM test pass** (independent of the implementation; brief
//! `design/handoffs/ls-calm-2026-10-16.md`). Wrysk, 2026-10-16: loftstriders have no reason to
//! attack a Veilhound that isn't actively hunting; they read its body language from their own
//! percept track (posture, heading, moving, stance, distance) and keep their distance. A
//! hound that hunts them or a calf is still met.
//!
//! A child of `defend_tests`, on its hand-built fixtures: a loftstrider's senses are fixed by
//! the case and one sample of its vigilance, calls or defence layer is read. Every distance a
//! case relies on is read from the config or set in the case; no tuned default, ratio or
//! verdict is asserted.

use super::*;
use crate::perception::{HEARING, TREMOR};

/// The frondgrazer (its code identifier).
const FG: Founder = Founder::Browser;

/// Whether body `me` reads threat `id` in its record now as pressing.
fn pressing_of(f: &Fauna, me: u64, id: u64) -> bool {
    let a = animal(f, me);
    let p = f.side().percepts.get(&me).expect("a record");
    crate::vigil::threat_readout(&f.config, &a, p, f.tick, cubarium_voxel::WrapM::ring(RING, f64::INFINITY), VOXEL_M)
        .into_iter()
        .find(|t| t.0 == id)
        .expect("the threat is in its record")
        .2
}

/// Body `me`'s track of body `id`, edited by `edit` (ECS-S8b: a side write, in a lane).
fn with_track(f: &mut Fauna, me: u64, id: u64, edit: impl FnOnce(&mut Track)) {
    f.side_mut(|s| edit(s.percepts.get_mut(&me).expect("a record").tracks.iter_mut().find(|t| t.known && t.id == id).expect("a track of it")));
}

fn kicked(f: &Fauna, me: u64) -> bool {
    f.side().ls_teach.get(&me).is_some_and(|t| t.kick)
}

fn pos(f: &Fauna, id: u64) -> (f64, f64) {
    let a = animal(f, id);
    (a.pose.x, a.pose.z)
}

/// The signed angle from body `me`'s heading to the bearing of `(x, z)`, radians in (-π, π].
fn bearing_off(f: &Fauna, me: u64, (x, z): (f64, f64)) -> f64 {
    let a = animal(f, me);
    let (dx, dz) = crate::pose::wrapped_delta(a.pose.x, a.pose.z, x, z, cubarium_voxel::WrapM::ring(RING, f64::INFINITY));
    let d = (dx.atan2(dz) - a.pose.heading_rad).rem_euclid(std::f64::consts::TAU);
    if d > std::f64::consts::PI { d - std::f64::consts::TAU } else { d }
}

/// A body of lineage `founder` at `(x, z)` facing `heading`, held still.
fn body_of(f: &mut Fauna, w: &World, founder: Founder, x: f64, z: f64, heading: f64) -> u64 {
    let id = introduce(f, w, founder, StartingStores::FULL);
    place(f, id, x, z, heading);
    drive(f, id, 0.0, false);
    id
}

// ------------------------------------------------------------------ 1: a resting hound in reach

/// A grown loftstrider at x 20 facing east with hound `vh` in kick reach ahead, seen still in
/// posture `pose` and facing `heading`. `contact`: FEAR-2's contact distance
/// (`still_threat_near_m`) is set to take the hound in. `calf`: a calf it senses stands just
/// past the hound. Returns (the intent held, an aimed kick, the kick's phase, the actions,
/// whether they head at the hound).
fn resting_in_reach(seed: u64, pose: u8, heading: f64, contact: bool, calf: bool) -> (Option<&'static str>, bool, Phase, Option<crate::Actions>, bool) {
    let (w, mut f, adult, vh) = kick_scene(seed, 0.0);
    let ahead = in_reach(&f, adult, vh);
    let dd = d(&f);
    assert!(ahead <= dd.guard_m && ahead < dd.keep_m, "the premise: kick reach lies inside guard_m and keep_m");
    if contact {
        f.config_mut().predation.still_threat_near_m = ahead + 0.25;
    }
    place(&mut f, vh, 20.0 + ahead, MID_Z, heading);
    let mut bodies = vec![(vh, class::THREAT, false)];
    if calf {
        let c = strider(&mut f, &w, true, 20.0 + ahead + 1.0, MID_Z, EAST);
        bodies.push((c, class::KIN, false));
    }
    sees(&mut f, adult, &bodies);
    with_track(&mut f, adult, vh, |t| t.posture = pose);
    let act = decide(&mut f, &w, adult);
    let at = act.is_some_and(|act| heads_toward(&f, adult, act, pos(&f, vh)));
    (held(&f, adult), kicked(&f, adult), animal(&f, adult).kick.phase, act, at)
}

/// **Behaviour 1**: a hound resting, asleep or dozing within guard and kick reach, facing
/// either way, inside or outside FEAR-2's contact distance, with or without a calf beside it,
/// is never guarded, charged or kicked; inside `keep_m` the adult holds move off.
#[test]
fn ls_calm_a_resting_asleep_or_dozing_hound_in_kick_reach_is_moved_off_never_guarded_charged_or_kicked() {
    let mut seed = 200;
    for pose in [posture::REST, posture::ASLEEP, posture::DOZE] {
        for heading in [EAST, WEST] {
            for contact in [false, true] {
                for calf in [false, true] {
                    seed += 1;
                    let (intent, kick, phase, act, at) = resting_in_reach(seed, pose, heading, contact, calf);
                    let case = format!("posture {pose}, heading {heading:.2}, contact {contact}, calf {calf}");
                    assert_eq!(intent, Some("move_off"), "{case}: inside keep_m it moves off");
                    assert!(!kick, "{case}: no aimed kick");
                    assert_eq!(phase, Phase::Ready, "{case}: no kick under way");
                    assert!(act.is_some(), "{case}: move off replaces its actions");
                    // Not a charge: it does not walk at the hound.
                    assert!(!at, "{case}: it does not head at the hound: {act:?}");
                }
            }
        }
    }
    // The control: the same hound walking at it is guarded and kicked.
    let (w, mut f, adult, vh) = kick_scene(250, 0.0);
    let ahead = in_reach(&f, adult, vh);
    place(&mut f, vh, 20.0 + ahead, MID_Z, WEST);
    sees(&mut f, adult, &[(vh, class::THREAT, true)]);
    decide(&mut f, &w, adult);
    assert_eq!(held(&f, adult), Some("guard"), "walking at it: guarded");
    assert!(kicked(&f, adult), "walking at it in reach: kicked");
}

// ------------------------------------------------------------------ 2: FEAR-2 scoped

/// **Behaviour 2**: a still, awake hound in `REST` within `still_threat_near_m` does not press a
/// loftstrider, facing it or not, but still presses a frondgrazer (FEAR-2 kept for other
/// lineages).
#[test]
fn ls_calm_fear2_contact_no_longer_presses_a_loftstrider_but_still_presses_a_frondgrazer() {
    for heading in [EAST, WEST] {
        let (w, mut f) = world(260);
        f.config_mut().predation.still_threat_near_m = 2.0;
        let near = f.config.predation.still_threat_near_m;
        let ls = strider(&mut f, &w, false, 20.0, MID_Z, EAST);
        let fg = body_of(&mut f, &w, FG, 20.0, MID_Z + 10.0, EAST);
        let vh = hound(&mut f, &w, 20.0 + 0.5 * near, MID_Z, heading);
        sees(&mut f, ls, &[(vh, class::THREAT, false)]);
        with_track(&mut f, ls, vh, |t| t.posture = posture::REST);
        assert!(!pressing_of(&f, ls, vh), "heading {heading:.2}: a resting hound in contact does not press a loftstrider");
        // The frondgrazer with the same hound the same distance off.
        let vh2 = hound(&mut f, &w, 20.0 + 0.5 * near, MID_Z + 10.0, heading);
        sees(&mut f, fg, &[(vh2, class::THREAT, false)]);
        with_track(&mut f, fg, vh2, |t| t.posture = posture::REST);
        assert!(pressing_of(&f, fg, vh2), "heading {heading:.2}: FEAR-2 still makes it press a frondgrazer");
    }
}

// ------------------------------------------------------------------ 3: walking off, toward kin

/// **Behaviour 3**: a hound walking away from the loftstrider and every kin it senses does not
/// press at any distance (FEAR-2's contact, kick reach, the guard ring, the threat range); one
/// walking toward a kin it senses, though away from the loftstrider, does.
#[test]
fn ls_calm_a_hound_walking_off_presses_at_no_distance_and_one_walking_at_a_kin_presses() {
    let (w, mut f) = world(270);
    f.config_mut().predation.still_threat_near_m = 2.0;
    let near = f.config.predation.still_threat_near_m;
    let dd = d(&f);
    let ls = strider(&mut f, &w, false, 20.0, MID_Z, EAST);
    let behind = strider(&mut f, &w, false, 20.0 - 3.0, MID_Z, EAST);
    let vh = hound(&mut f, &w, 25.0, MID_Z, EAST);
    let reach = in_reach(&f, ls, vh);
    for dist in [0.5 * near, reach, 0.5 * (reach + dd.guard_m), 0.5 * (dd.guard_m + dd.threat_m), 0.95 * dd.threat_m] {
        place(&mut f, vh, 20.0 + dist, MID_Z, EAST);
        // Alone, and with a kin it senses behind it (the hound heads off both).
        sees(&mut f, ls, &[(vh, class::THREAT, true)]);
        assert!(!pressing_of(&f, ls, vh), "walking off at {dist:.2} m, no kin: not pressing");
        sees(&mut f, ls, &[(vh, class::THREAT, true), (behind, class::KIN, false)]);
        assert!(!pressing_of(&f, ls, vh), "walking off at {dist:.2} m and off its kin: not pressing");
        // The control: walking at it presses.
        place(&mut f, vh, 20.0 + dist, MID_Z, WEST);
        sees(&mut f, ls, &[(vh, class::THREAT, true)]);
        assert!(pressing_of(&f, ls, vh), "walking at it at {dist:.2} m: pressing");
    }
    // A kin ahead of the hound, in the way it walks: away from the loftstrider, at the kin.
    let ahead_kin = strider(&mut f, &w, true, 20.0 + 0.5 * dd.threat_m + 3.0, MID_Z, EAST);
    place(&mut f, vh, 20.0 + 0.5 * dd.threat_m, MID_Z, EAST);
    sees(&mut f, ls, &[(vh, class::THREAT, true)]);
    assert!(!pressing_of(&f, ls, vh), "the premise: walking off it, with no kin sensed, does not press");
    sees(&mut f, ls, &[(vh, class::THREAT, true), (ahead_kin, class::KIN, false)]);
    assert!(pressing_of(&f, ls, vh), "walking toward a kin it senses: pressing");
}

// ------------------------------------------------------------------ 4: keep distance

/// What one keep-distance sample shows.
struct Keep {
    held: Option<&'static str>,
    act: Option<crate::Actions>,
    /// Its actions walk it away from the hound: forward, with the hound behind its heading.
    away: bool,
    /// Its actions head at the kin (`None`: no kin).
    at_kin: Option<bool>,
    /// The subject of its intent is the hound.
    on_hound: bool,
}

/// A grown loftstrider at x 20 facing east, a hound west of it at `dist` facing west (away),
/// resting (`walking` false) or walking off, and a grown kin `kin_dz` metres north (`None`: no
/// kin); `keep` sets `keep_m`.
fn keep_case(seed: u64, keep: Option<f64>, dist: f64, walking: bool, kin_dz: Option<f64>) -> Keep {
    let (w, mut f) = world(seed);
    if let Some(k) = keep {
        f.config_mut().founders[LS.index()].defence.keep_m = k;
    }
    let adult = strider(&mut f, &w, false, 20.0, MID_Z, EAST);
    let vh = hound(&mut f, &w, 20.0 - dist, MID_Z, WEST);
    let mut bodies = vec![(vh, class::THREAT, walking)];
    let kin = kin_dz.map(|dz| {
        let k = strider(&mut f, &w, false, 20.0, MID_Z + dz, EAST);
        bodies.push((k, class::KIN, false));
        k
    });
    sees(&mut f, adult, &bodies);
    if !walking {
        with_track(&mut f, adult, vh, |t| t.posture = posture::REST);
    }
    assert!(!pressing_of(&f, adult, vh), "the premise: the hound is not hunting (walking {walking})");
    let act = decide(&mut f, &w, adult);
    Keep {
        held: held(&f, adult),
        act,
        away: act.is_some_and(|a| a.forward > 0.0 && bearing_off(&f, adult, pos(&f, vh)).abs() > std::f64::consts::FRAC_PI_2),
        at_kin: kin.map(|k| act.is_some_and(|a| heads_toward(&f, adult, a, pos(&f, k)))),
        on_hound: f.side().ls_teach.get(&adult).and_then(|t| t.subject.body()) == Some(vh),
    }
}

/// **Behaviour 4, adults**: a hound within `keep_m` that is not hunting (resting, or walking
/// off) makes a grown loftstrider move off: walk away from it, leaning toward its kin.
#[test]
fn ls_calm_an_adult_moves_off_a_non_hunting_hound_within_keep_m_walking_away_and_toward_its_kin() {
    let (_, f) = world(280);
    let dd = d(&f);
    assert!(dd.keep_m > 0.0, "the premise: keep distance is on");
    let dist = 0.5 * dd.keep_m;
    let side = dd.bunch_m + 2.0;
    for walking in [false, true] {
        // No kin: straight away from the hound (it already faces away).
        let k = keep_case(281, None, dist, walking, None);
        assert_eq!(k.held, Some("move_off"), "walking {walking}: moved off");
        let act = k.act.expect("move off replaces its actions");
        assert!(act.forward > 0.0, "walking {walking}: it walks: {act:?}");
        assert!(k.away, "walking {walking}: away from the hound: {act:?}");
        assert!(k.on_hound, "walking {walking}: the hound is its subject");
        // A kin north, then south: it leans toward each.
        let n = keep_case(282, None, dist, walking, Some(side));
        let s = keep_case(283, None, dist, walking, Some(-side));
        for (k, at) in [(&n, "north"), (&s, "south")] {
            assert_eq!(k.held, Some("move_off"), "walking {walking}, kin {at}");
            let act = k.act.expect("actions");
            assert!(act.forward > 0.0 && k.at_kin == Some(true), "walking {walking}: leaning toward the kin {at}: {act:?}");
        }
        let (nt, st) = (n.act.unwrap().turn, s.act.unwrap().turn);
        assert!(nt * st < 0.0, "walking {walking}: the lean follows the kin: {nt} vs {st}");
    }
}

/// **Behaviour 4, calves**: a young loftstrider with an adult it senses goes to its adults
/// from a hound within `keep_m` that is resting or walking off.
#[test]
fn ls_calm_a_calf_goes_to_its_adults_from_a_non_hunting_hound_within_keep_m() {
    for walking in [false, true] {
        let (w, mut f) = world(290);
        let keep = d(&f).keep_m;
        let calf = strider(&mut f, &w, true, 20.0, MID_Z, EAST);
        let adult = strider(&mut f, &w, false, 22.0, MID_Z + 1.0, WEST);
        let vh = hound(&mut f, &w, 20.0 - 0.5 * keep, MID_Z, WEST);
        sees(&mut f, calf, &[(vh, class::THREAT, walking), (adult, class::KIN, false)]);
        if !walking {
            with_track(&mut f, calf, vh, |t| t.posture = posture::REST);
        }
        assert!(!pressing_of(&f, calf, vh), "the premise: the hound is not hunting (walking {walking})");
        decide(&mut f, &w, calf);
        assert_eq!(held(&f, calf), Some("go_to_adults"), "walking {walking}: the calf goes to its adults");
    }
}

/// **Behaviour 4, the reach**: beyond `keep_m` a non-hunting hound is not moved off, and with
/// `keep_m` 0 neither an adult moves off nor a calf goes to its adults from one inside the
/// old distance.
#[test]
fn ls_calm_no_move_off_from_a_non_hunting_hound_beyond_keep_m_or_with_keep_m_zero() {
    let (_, f) = world(300);
    let dd = d(&f);
    let beyond = if dd.keep_m < dd.threat_m { 0.5 * (dd.keep_m + dd.threat_m) } else { dd.keep_m + 1.0 };
    for walking in [false, true] {
        let intent = keep_case(301, None, beyond, walking, None).held;
        assert_ne!(intent, Some("move_off"), "walking {walking}: beyond keep_m, no move off");
        assert_ne!(intent, Some("guard"), "walking {walking}: beyond keep_m, no guard");
        let intent = keep_case(302, Some(0.0), 0.5 * dd.keep_m, walking, None).held;
        assert_ne!(intent, Some("move_off"), "walking {walking}: keep_m 0: no move off");
        assert_ne!(intent, Some("guard"), "walking {walking}: keep_m 0: no guard");
        // A calf, keep_m 0.
        let (w, mut f) = world(303);
        f.config_mut().founders[LS.index()].defence.keep_m = 0.0;
        let calf = strider(&mut f, &w, true, 20.0, MID_Z, EAST);
        let adult = strider(&mut f, &w, false, 22.0, MID_Z + 1.0, WEST);
        let vh = hound(&mut f, &w, 20.0 - 0.5 * dd.keep_m, MID_Z, WEST);
        sees(&mut f, calf, &[(vh, class::THREAT, walking), (adult, class::KIN, false)]);
        if !walking {
            with_track(&mut f, calf, vh, |t| t.posture = posture::REST);
        }
        decide(&mut f, &w, calf);
        assert_ne!(held(&f, calf), Some("go_to_adults"), "walking {walking}: keep_m 0: the calf stays");
    }
}

// ------------------------------------------------------------------ 5: a hound on a calf

/// **Behaviour 5**: a hound closing on a calf (headed at it, away from the adult) is met: an
/// adult beyond the guard ring goes to the calf; one with the hound in kick reach guards and
/// kicks it.
#[test]
fn ls_calm_a_hound_closing_on_a_calf_is_met_with_go_to_calf_guard_and_kick() {
    let (w, mut f) = world(310);
    let dd = d(&f);
    let g = dd.guard_m;
    let adult = strider(&mut f, &w, false, 20.0, MID_Z, EAST);
    let calf = strider(&mut f, &w, true, 20.0 - 1.2 * g, MID_Z + 0.6 * g, EAST);
    // The hound south of the calf walking north at it: the adult lies more than a right angle
    // off its heading.
    let vh = hound(&mut f, &w, 20.0 - 1.2 * g, MID_Z + 0.1 * g, 0.0);
    let (a, c, h) = (pos(&f, adult), pos(&f, calf), pos(&f, vh));
    assert!(dist(a, h) > g && dist(a, c) > g && dist(c, h) < dist(a, h) && dist(c, h) <= dd.threat_m, "the premise: the geometry");
    sees(&mut f, adult, &[(vh, class::THREAT, true), (calf, class::KIN, false)]);
    assert!(pressing_of(&f, adult, vh), "a hound walking at a calf it senses presses");
    decide(&mut f, &w, adult);
    assert_eq!(held(&f, adult), Some("go_to_calf"), "it goes to the calf");
    // In kick reach, walking past the adult at a calf beyond it: guard and kick.
    let (w, mut f, adult, vh) = kick_scene(311, 0.0);
    let ahead = in_reach(&f, adult, vh);
    assert!(ahead <= d(&f).guard_m, "the premise: kick reach inside the guard ring");
    place(&mut f, vh, 20.0 + ahead, MID_Z, EAST);
    let calf = strider(&mut f, &w, true, 20.0 + ahead + 1.5, MID_Z, EAST);
    sees(&mut f, adult, &[(vh, class::THREAT, true), (calf, class::KIN, false)]);
    decide(&mut f, &w, adult);
    assert_eq!(held(&f, adult), Some("guard"), "it guards");
    let k = animal(&f, adult).kick;
    assert!(kicked(&f, adult) && k.phase == Phase::Windup && k.target == vh, "the hound on the calf is kicked: {k:?}");
}

// ------------------------------------------------------------------ 6: the switch off

/// **Behaviour 6**: with `read_hunt` off the loftstrider's threats follow the old rule: a seen
/// moving hound presses whichever way it heads, FEAR-2 makes a still resting one in contact
/// press, and a still one beyond contact does not; the defence guards a walking-off hound in
/// reach.
#[test]
fn ls_calm_read_hunt_off_restores_the_old_threat_rule() {
    let (w, mut f) = world(320);
    f.config_mut().founders[LS.index()].vigilance.read_hunt = false;
    f.config_mut().predation.still_threat_near_m = 2.0;
    let near = f.config.predation.still_threat_near_m;
    let dd = d(&f);
    let ls = strider(&mut f, &w, false, 20.0, MID_Z, EAST);
    let vh = hound(&mut f, &w, 25.0, MID_Z, EAST);
    for dist in [0.5 * near, 0.5 * (dd.guard_m + dd.threat_m)] {
        for heading in [EAST, WEST] {
            place(&mut f, vh, 20.0 + dist, MID_Z, heading);
            sees(&mut f, ls, &[(vh, class::THREAT, true)]);
            assert!(pressing_of(&f, ls, vh), "seen moving at {dist:.2} m heading {heading:.2}: pressing");
        }
    }
    for heading in [EAST, WEST] {
        place(&mut f, vh, 20.0 + 0.5 * near, MID_Z, heading);
        sees(&mut f, ls, &[(vh, class::THREAT, false)]);
        with_track(&mut f, ls, vh, |t| t.posture = posture::REST);
        assert!(pressing_of(&f, ls, vh), "FEAR-2: still and resting in contact, heading {heading:.2}: pressing");
        place(&mut f, vh, 20.0 + near + 1.0, MID_Z, heading);
        sees(&mut f, ls, &[(vh, class::THREAT, false)]);
        with_track(&mut f, ls, vh, |t| t.posture = posture::REST);
        assert!(!pressing_of(&f, ls, vh), "still beyond contact, heading {heading:.2}: not pressing");
    }
    // The defence on the old rule: a hound walking off in reach is guarded.
    let (w, mut f, adult, vh) = kick_scene(321, 0.0);
    f.config_mut().founders[LS.index()].vigilance.read_hunt = false;
    let ahead = in_reach(&f, adult, vh);
    place(&mut f, vh, 20.0 + ahead, MID_Z, EAST);
    sees(&mut f, adult, &[(vh, class::THREAT, true)]);
    decide(&mut f, &w, adult);
    assert_eq!(held(&f, adult), Some("guard"), "read_hunt off: the walking-off hound in reach is guarded");
}

// ------------------------------------------------------------------ 7: heard and felt

/// **Behaviour 7**: a hound only heard or only felt still presses (an ear or the ground reads
/// no posture or heading), still or moving, headed away and resting in its record.
#[test]
fn ls_calm_a_heard_only_or_felt_only_hound_still_presses() {
    let (w, mut f) = world(330);
    let dd = d(&f);
    let ls = strider(&mut f, &w, false, 20.0, MID_Z, EAST);
    let vh = hound(&mut f, &w, 20.0 + 0.5 * (dd.guard_m + dd.threat_m), MID_Z, EAST);
    for mode in [HEARING, TREMOR] {
        for moving in [false, true] {
            sees(&mut f, ls, &[(vh, class::THREAT, moving)]);
            with_track(&mut f, ls, vh, |t| {
                t.modes = mode;
                t.posture = posture::REST;
            });
            assert!(pressing_of(&f, ls, vh), "mode {mode}, moving {moving}: pressing");
        }
    }
}

// ------------------------------------------------------------------ 8: the calls

/// What body `id` called this tick.
fn called(f: &Fauna, id: u64) -> Vec<u8> {
    f.calls.iter().filter(|e| e.caller == id).map(|e| e.kind).collect()
}

/// A loftstrider (grown, or a calf at its lineage's smallest body) at x 20 with a hound seen
/// moving `0.5 ×` the call kind's trigger east of it, heading `heading`: the kinds it called
/// in one ground-response sample.
fn call_case(seed: u64, young: bool, heading: f64) -> Vec<u8> {
    let (w, mut f) = world(seed);
    let fv = cubarium_voxel_flora::Flora::new(cubarium_voxel_flora::FloraConfig::default());
    let t = f.config.founder(LS).calls;
    let kind = usize::from(young);
    assert!(t.range_m > 0.0 && t.trigger_m[kind] > 0.0, "the premise: the call is on");
    let me = strider(&mut f, &w, false, 20.0, MID_Z, EAST);
    if young {
        let min = f.config.founder(LS).core.body_min;
        animal_mut(&mut f, me).body = min;
        assert!(crate::calls::is_calf(&f.config, LS, &animal(&f, me)), "the premise: a calf for the calls");
    }
    let vh = hound(&mut f, &w, 20.0 + 0.5 * t.trigger_m[kind], MID_Z, heading);
    sees(&mut f, me, &[(vh, class::THREAT, true)]);
    let i = index(&f, me);
    crate::vigil::respond(&mut f, i, &w.view(), &fv.view(), crate::Actions::REST);
    called(&f, me)
}

/// **Behaviour 8**: an adult snorts at a hound walking at it within the alarm trigger and not
/// at one walking off; a calf bleats at one walking at it within the distress trigger (or
/// while alone) and not at one walking off.
#[test]
fn ls_calm_alarm_and_bleat_ignore_a_hound_walking_off() {
    assert_eq!(call_case(340, false, WEST), vec![0], "the control: a hound walking at it is snorted at");
    assert!(call_case(341, false, EAST).is_empty(), "a hound walking off: no alarm");
    assert_eq!(call_case(342, true, WEST), vec![1], "the control: a calf bleats at a hound walking at it");
    assert!(call_case(343, true, EAST).is_empty(), "a hound walking off: no bleat");
}

// ------------------------------------------------------------------ 9: the readout

/// One aimed kick landed on a grown hound in reach, its tactical memory and strike as `memory`
/// says: (kicks landed by loftstriders, of them on hunters).
fn kick_booked(seed: u64, memory: &str) -> (u64, u64) {
    let (w, mut f, adult, vh) = kick_scene(seed, 0.0);
    let ahead = in_reach(&f, adult, vh);
    place(&mut f, vh, 20.0 + ahead, MID_Z, WEST);
    let k = kick_of(&f);
    let mut flora = cubarium_voxel_flora::Flora::new(cubarium_voxel_flora::FloraConfig::default());
    let set = |f: &mut Fauna| match memory {
        "target" => {
            f.side_mut(|s| { s.hounds.insert(vh, crate::Hound { target: Some(adult), ..Default::default() }); });
        }
        "gave_up" => {
            let now = f.tick;
            f.side_mut(|s| { s.hounds.insert(vh, crate::Hound { target: None, gave_up_tick: now, ..Default::default() }); });
        }
        "none" => {
            f.side_mut(|s| { s.hounds.remove(&vh); });
        }
        "strike" => {
            f.side_mut(|s| { s.hounds.remove(&vh); });
            animal_mut(f, vh).strike = Some(crate::Strike { phase: crate::StrikePhase::Windup, ticks_left: u32::MAX / 2, prey: adult, from_x: 20.0 + ahead, from_z: MID_Z, lure: false });
        }
        _ => unreachable!(),
    };
    let i = index(&f, adult);
    f.lane(|cx| crate::kick::request(cx, i, vh, Source::Aimed)).expect("ready");
    let windup = (k.windup_s / crate::DT).round() as usize;
    for _ in 0..windup {
        set(&mut f);
        f.step(&w, &mut flora);
    }
    let hunting_after = f.side().hounds.get(&vh).is_some_and(|h| h.target.is_some()) || f.animals().iter().find(|a| a.id == vh).is_some_and(|a| a.strike.is_some());
    assert_eq!(hunting_after, matches!(memory, "target" | "strike"), "the premise ({memory}): the hound's hunt state held through the landing");
    (f.ledger.kicks_landed_by_founder[LS.index()], f.ledger.kicks_at_hunters_by_founder[LS.index()])
}

/// **Behaviour 9**: `kicks_at_hunters` books a landed kick only when the kicked hound holds a
/// hunt target or a strike; not one with no tactical memory, nor one that gave its hunt up.
#[test]
fn ls_calm_kicks_at_hunters_books_only_a_hound_holding_a_target_or_a_strike() {
    for (seed, memory, hunting) in [(350, "target", true), (351, "strike", true), (352, "none", false), (353, "gave_up", false)] {
        let (landed, at_hunters) = kick_booked(seed, memory);
        assert_eq!(landed, 1, "{memory}: the premise: one kick landed");
        assert_eq!(at_hunters, u64::from(hunting), "{memory}: booked at hunters {hunting}");
    }
}
