//! Independent requirements for walkable move-off headings and the pressed/still readout.
//! Small constructed terrain, explicit controls, real defence samples and real motors.

use super::*;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

fn knobs() -> FaunaConfig {
    let mut c = config();
    c.teachers.search_leg_bl = 0.0;
    c.teachers.motor_refused = 0.1;
    c.predation.still_speed_bl_per_s = 0.01;
    for founder in [LS, Founder::Browser] {
        let p = &mut c.founders[founder.index()];
        p.adult_length_m = 1.0;
        p.adult_width_m = 0.48;
        p.adult_height_m = 0.75;
        p.cruise_body_lengths_per_s = 0.5;
        p.yaw_cap_rad_per_s = PI;
        p.step_up_m = VOXEL_M;
        p.step_down_m = VOXEL_M;
        p.climbs_walls = false;
        p.defence.keep_m = 6.0;
        p.defence.guard_m = 1.0;
        p.defence.w_move_off = 20.0;
        p.defence.w_watch = 0.0;
        p.defence.w_calm = 0.0;
        p.defence.kick_any_intent = false;
    }
    c
}

fn case() -> (World, Fauna, u64, u64) {
    let w = arena(813);
    let mut f = Fauna::new(knobs());
    f.world_geometry = Some((RING, VOXEL_M));
    f.tick = 1000;
    let me = strider(&mut f, &w, false, 23.75, MID_Z, EAST);
    let vh = hound(&mut f, &w, 20.75, MID_Z, WEST);
    resting_seen(&mut f, me, vh);
    (w, f, me, vh)
}

fn resting_seen(f: &mut Fauna, me: u64, vh: u64) {
    sees(f, me, &[(vh, class::THREAT, false)]);
    f.side_mut(|s| {
        let p = s.percepts.get_mut(&me).unwrap();
        p.tracks
            .iter_mut()
            .find(|t| t.known && t.id == vh)
            .unwrap()
            .posture = posture::REST;
    });
}

fn position(f: &Fauna, id: u64) -> (f64, f64) {
    let a = animal(f, id);
    (a.pose.x, a.pose.z)
}

fn move_plan(f: &Fauna, w: &World, me: u64) -> Option<Plan> {
    let view = w.view();
    let s = scene(f, index(f, me), &view).unwrap();
    plans(f, &view, &d(f), &s, view.config.wrap_m())
        .into_iter()
        .find(|p| p.name == "move_off")
}

fn clear(f: &Fauna, w: &World, me: u64, heading: f64) -> bool {
    let a = animal(f, me);
    let r = radius(f, me);
    crate::vigil::walk_clear(f, &w.view(), &a, (r * heading.sin(), r * heading.cos()))
}

/// East wall, optionally closing either lateral exit; west stays open toward the hound.
fn walls(w: &mut World, north: bool, south: bool) {
    let x = (24.0 / VOXEL_M) as i64;
    let z = (MID_Z / VOXEL_M) as u32;
    wall(w, (x, x + 1), (0, D - 1), 8);
    if north {
        wall(w, (x - 12, x + 1), (z + 1, z + 2), 8);
    }
    if south {
        wall(w, (x - 12, x + 1), (z - 2, z - 2), 8);
    }
}

/// Apply a defence sample's held action for one real controller interval.
fn motor_interval(f: &mut Fauna, w: &World, me: u64, act: crate::Actions) {
    let a = animal(f, me);
    let phys = *f.config.founder(LS);
    let geometry = phys.body_at(a.body);
    let manifest = f.config.body_manifest(LS, a.body);
    let (mut pose, mut y) = (a.pose, a.site.y);
    let cadence = LS.manifest().cadence_ticks().max(1);
    for _ in 0..cadence {
        crate::body::resolve_motion(
            &w.view(),
            &mut pose,
            &mut y,
            &manifest,
            &geometry,
            phys.wade_depth_m(&geometry),
            phys.step_limits(VOXEL_M),
            f.config.life.wall_friction,
            act,
        );
    }
    {
        let mut a = animal_mut(f, me);
        a.pose = pose;
        a.site.x = (pose.x / VOXEL_M).floor() as u32;
        a.site.z = (pose.z / VOXEL_M).floor() as u32;
        a.site.y = y;
    }
    f.tick += cadence;
}

fn sample_and_walk(f: &mut Fauna, w: &World, me: u64, vh: u64) {
    resting_seen(f, me, vh);
    let act = decide(f, w, me).unwrap_or(crate::Actions::REST);
    motor_interval(f, w, me, act);
}

#[test]
fn open_ground_keeps_straight_away() {
    let (w, mut f, me, vh) = case();
    let start = position(&f, me);
    let h = position(&f, vh);
    assert!(
        clear(&f, &w, me, EAST),
        "premise: straight away is walkable"
    );
    let p = move_plan(&f, &w, me).expect("open ground offers move_off");
    assert!(
        p.act.forward > 0.0 && p.act.turn.abs() < 1e-9,
        "open ground keeps the straight-away heading: {:?}",
        p.act
    );
    for _ in 0..8 {
        sample_and_walk(&mut f, &w, me, vh);
    }
    assert!(dist(start, position(&f, me)) >= radius(&f, me));
    assert!(
        dist(h, position(&f, me)) > dist(h, start),
        "walking off increases separation"
    );
}

#[test]
fn either_wall_exit_is_used_without_approaching_hound() {
    // Both cases keep the same id parity: a one-sided search must fail one of them.
    for blocked_north in [false, true] {
        let (mut w, mut f, me, vh) = case();
        walls(&mut w, blocked_north, !blocked_north);
        assert!(!clear(&f, &w, me, EAST), "premise: head-on wall");
        let exit = if blocked_north { PI } else { 0.0 };
        assert!(clear(&f, &w, me, exit), "premise: exactly one lateral exit");
        assert!(!clear(&f, &w, me, exit + PI));
        let a = animal(&f, me);
        let heading = open_heading(&f, &w.view(), &a, EAST).expect("find the open side");
        assert!(
            clear(&f, &w, me, heading),
            "chosen heading must pass the motor"
        );
        let start = position(&f, me);
        let h = position(&f, vh);
        for _ in 0..16 {
            sample_and_walk(&mut f, &w, me, vh);
            assert!(
                dist(h, position(&f, me)) >= dist(h, start) - 1e-6,
                "sample moved closer to the hound"
            );
        }
        assert!(
            dist(start, position(&f, me)) >= radius(&f, me),
            "must leave the wall spot, blocked_north={blocked_north}"
        );
    }
}

#[test]
fn cup_cancels_a_previous_move_off_hold() {
    let (mut w, mut f, me, vh) = case();
    decide(&mut f, &w, me).expect("initial move_off");
    assert_eq!(held(&f, me), Some("move_off"));
    walls(&mut w, true, true);
    for _ in 0..8 {
        resting_seen(&mut f, me, vh);
        assert!(
            move_plan(&f, &w, me).is_none(),
            "no move_off plan when every away heading is blocked"
        );
        let act = decide(&mut f, &w, me).unwrap_or(crate::Actions::REST);
        assert_ne!(
            held(&f, me),
            Some("move_off"),
            "invalid move_off must lose its old hold"
        );
        assert_eq!(
            act.forward, 0.0,
            "watch or the resting controller replaces the refused walk"
        );
        motor_interval(&mut f, &w, me, act);
    }
}

#[test]
fn fan_never_uses_the_open_way_toward_hound() {
    let (mut w, f, me, _) = case();
    walls(&mut w, true, true);
    assert!(
        clear(&f, &w, me, WEST),
        "premise: a walk toward the hound is possible"
    );
    let a = animal(&f, me);
    for want in [EAST, 0.0, PI, WEST] {
        if let Some(h) = open_heading(&f, &w.view(), &a, want) {
            let off = (h - want + PI).rem_euclid(TAU) - PI;
            assert!(
                off.abs() <= FRAC_PI_2 + 1e-9,
                "fan chose {off:.3} radians off away, beyond 90 degrees"
            );
        }
    }
    assert!(
        open_heading(&f, &w.view(), &a, EAST).is_none(),
        "an exit only toward the hound cannot be move_off"
    );
}

#[test]
fn readout_requires_both_clocks_and_the_actual_lineage() {
    let (w, mut f, me, vh) = case();
    let resting = strider(&mut f, &w, false, 10.0, MID_Z, EAST);
    let min_s = 2.0;
    let min = cubarium_voxel::ticks_at_least_one(min_s);
    for (still, pressed, count) in [(min - 1, min, 0), (min, min - 1, 0), (min, min, 1)] {
        animal_mut(&mut f, me).still_ticks = still;
        animal_mut(&mut f, vh).still_ticks = min;
        animal_mut(&mut f, resting).still_ticks = min * 2;
        f.side_mut(|s| {
            s.pressed.insert(me, pressed);
            s.pressed.insert(vh, min);
        });
        let mut expected = [0; Founder::COUNT];
        expected[LS.index()] = count;
        expected[CH.index()] = 1;
        assert_eq!(
            f.stuck_by_founder(min_s),
            expected,
            "requires still >= min and pressed >= min, with each body's own lineage (still={still}, pressed={pressed})"
        );
    }
    animal_mut(&mut f, me).still_ticks = 0;
    assert_eq!(
        f.stuck_by_founder(min_s)[LS.index()],
        0,
        "moving clears the readout even before the next controller sample clears pressed"
    );
}

#[test]
fn readout_follows_real_refusal_rest_free_walk_and_recovery() {
    let mut w = arena(814);
    let mut f = Fauna::new(knobs());
    f.world_geometry = Some((RING, VOXEL_M));
    let stuck = strider(&mut f, &w, false, 23.75, MID_Z, EAST);
    walls(&mut w, false, false);
    let rest = strider(&mut f, &w, false, 10.0, MID_Z - 4.0, EAST);
    let walker = introduce(&mut f, &w, Founder::Browser, StartingStores::FULL);
    place(&mut f, walker, 10.0, MID_Z + 4.0, EAST);
    drive(&mut f, stuck, 1.0, false);
    drive(&mut f, rest, 0.0, false);
    drive(&mut f, walker, 1.0, false);
    for id in [stuck, rest, walker] {
        let mut a = animal_mut(&mut f, id);
        a.age_ticks = 0;
        a.still_ticks = 0;
    }
    let cadence = LS.manifest().cadence_ticks().max(1);
    let min_s = 2.0 * cadence as f64 * crate::DT;
    let start = position(&f, stuck);
    let walking_start = position(&f, walker);
    let mut flora = cubarium_voxel_flora::Flora::new(Default::default());
    for _ in 0..cadence {
        f.step(&w, &mut flora);
    }
    assert_eq!(
        f.stuck_by_founder(min_s),
        [0; Founder::COUNT],
        "refused less than min_s is not counted"
    );
    for _ in 0..2 * cadence + 1 {
        f.step(&w, &mut flora);
    }
    let fb = animal(&f, stuck).founder_state.feedback;
    assert!(animal(&f, stuck).founder_state.held.forward > 0.0 && fb.attempted_equivalent > 0.0);
    assert!(
        fb.delivered_equivalent / fb.attempted_equivalent < f.config.teachers.motor_refused,
        "premise: real motor refused forward"
    );
    assert!(
        dist(start, position(&f, stuck)) < radius(&f, stuck),
        "blocked body stays at the wall"
    );
    assert!(
        dist(walking_start, position(&f, walker)) > 0.01,
        "free walker actually moves"
    );
    assert!(animal(&f, rest).still_ticks >= cubarium_voxel::ticks_at_least_one(min_s));
    assert_eq!(animal(&f, rest).founder_state.held.forward, 0.0);
    let mut expected = [0; Founder::COUNT];
    expected[LS.index()] = 1;
    assert_eq!(
        f.stuck_by_founder(min_s),
        expected,
        "only the refused forward counts; chosen rest and free walking do not"
    );
    place(&mut f, stuck, start.0 - 1.0, start.1, WEST);
    let clear_start = position(&f, stuck);
    for _ in 0..cadence + 1 {
        f.step(&w, &mut flora);
    }
    assert!(
        dist(clear_start, position(&f, stuck)) > 0.01,
        "formerly stuck body now walks"
    );
    assert_eq!(
        f.stuck_by_founder(min_s),
        [0; Founder::COUNT],
        "recovered body is no longer counted"
    );
    assert!(
        !f.side().pressed.contains_key(&stuck),
        "recovery clears the pressed clock too"
    );
}
