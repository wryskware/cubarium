//! **STILL-REST, independent (the catch's wait)**: written from the package's requirements,
//! not from the implementer's tests.
//!
//! - A seedporter's catch waits only for a prey its lunge could reach **once it faces the
//!   prey**: a bellwing off its heading on flat ground still holds it in the wait (a turn in
//!   place brings the strike), and is struck; the same bellwing past a ledge's lip that the
//!   lunge cannot step off never does.
//! - A climbing seedporter never takes the catch's wait, wherever the prey is.
//!
//! The prey sits 60 degrees off the hunter's heading so only the faced lunge, not the lunge it
//! would deliver as it stands, can meet it. Fixtures reuse SP-OSC's plateau and helpers; every
//! bound comes from the config or is a test horizon.

use super::*;

/// The prey's bearing off the hunter's heading (east), toward `+z`: far enough that the strike
/// capsule as it stands does not meet the prey, so the wait must turn it.
const OFF_RAD: f64 = std::f64::consts::FRAC_PI_3;

/// A horizon of several pressed re-plans (the catch's turn and strike fit well inside it).
fn horizon() -> usize {
    cubarium_voxel::ticks_at_least_one(2.0 * fauna_replan_s()) as usize
}

/// A hungry seedporter facing east at the plateau's lip (`ledge`) or at the same spot on the
/// plain, a bellwing held perched at its wait distance `OFF_RAD` off its heading, in its strike
/// band over its own support. Stepped up to `ticks` (stopping at the strike): the ticks it was
/// in the catch's wait, and whether it struck (or the bellwing died).
fn off_heading_scene(ledge: bool, ticks: usize) -> (usize, bool) {
    let world = ledge_world(ledge);
    let mut flora = Flora::new(flora_config());
    let mut c = config();
    c.founders[SP.index()].glider.as_mut().expect("a glider").check_search_m = 0.0;
    let mut fauna = Fauna::new(c);
    fauna.set_births_enabled(false);
    let sp = seedporter(&mut fauna, &world, LIP_X, 8);
    animal_mut(&mut fauna, sp).pose.x = (LIP_X + 1) as f64 * V - 0.03;
    let top = crate::surface_m(animal(&fauna, sp).site.y, V);
    let lift = in_band_lift(&fauna, sp);
    let p = animal(&fauna, sp).pose;
    let bw = bellwing(&mut fauna, &world, p.x + 0.3, p.z, top + lift);
    let d = wait_distance(&fauna, sp, bw);
    // heading = atan2(dx, dz): east is +x; OFF_RAD toward +z.
    let at = Pose { x: p.x + d * OFF_RAD.cos(), z: p.z + d * OFF_RAD.sin(), y_m: top + lift, ..animal(&fauna, bw).pose };
    hold_at(&mut fauna, bw, at);
    {
        let a = animal(&fauna, sp);
        let b = animal(&fauna, bw);
        let g = crate::body_of(&fauna.config, &a).expect("a body");
        let pg = crate::body_of(&fauna.config, &b).expect("a body");
        let h = fauna.config.founder(SP).hunter.expect("the seedporter's catch");
        assert!(crate::is_prey_of(&fauna.config, &a, &b), "fixture: the bellwing is its prey");
        assert!(crate::step::in_strike_band(&world.view(), &a, &g, &h, &b, &pg), "fixture: in its strike band");
        assert!((a.pose.heading_rad - EAST).abs() < 1e-9, "fixture: it faces east, the prey off its heading");
        if ledge {
            assert!(fauna.config.founder(SP).step_down_m < f64::from(PLATEAU_H) * V, "fixture: the lip is deeper than it steps down");
            assert!(b.pose.x > (LIP_X + 1) as f64 * V + 0.05, "fixture: the bellwing hangs past the lip");
        }
    }
    let (mut waited, mut struck) = (0, false);
    for _ in 0..ticks {
        hold_at(&mut fauna, bw, at);
        fauna.step(&world, &mut flora);
        let Some(a) = fauna.view().animal(sp).copied() else { break };
        waited += usize::from(a.hunt.mode == HuntMode::Wait);
        struck |= a.strike.is_some() || fauna.view().animal(bw).is_none();
        if struck {
            break;
        }
    }
    (waited, struck)
}

/// **On flat ground a prey off its heading, in reach once faced, holds it in the wait and is
/// struck.** Rejects a lunge test made from the heading it has now (or one that refuses every
/// prey): that leaves the wait unused and no turn toward the bellwing.
#[test]
fn on_flat_ground_a_seedporter_waits_for_and_strikes_a_bellwing_off_its_heading() {
    let (waited, struck) = off_heading_scene(false, horizon());
    assert!(waited > 0, "it never took the catch's wait for a bellwing it could strike once faced");
    assert!(struck, "and it never struck it ({waited} ticks in the wait)");
}

/// **At a ledge's lip a bellwing past the lip, off its heading, holds it in no wait.** Rejects
/// a wait made by distance, band and bearing alone: no turn ever brings a lunge that cannot
/// step off the lip to it.
#[test]
fn at_a_ledge_lip_a_seedporter_does_not_wait_for_a_bellwing_off_its_heading_past_the_lip() {
    let horizon = horizon();
    let (waited, _) = off_heading_scene(true, horizon);
    assert_eq!(waited, 0, "it waited {waited} of {horizon} ticks for a bellwing its lunge cannot reach");
}

/// **A climbing seedporter never takes the catch's wait**, for a bellwing on the ground beside
/// the stem off its climbing heading (to the north-west), in its band and wait window, that a
/// faced lunge from there would reach. It climbs on instead.
#[test]
fn a_climbing_seedporter_never_waits_for_a_bellwing_beside_its_stem() {
    let world = world();
    let mut flora = Flora::new(flora_config());
    let wood = flora.config().species(Plant::Vaulttree).wood_max;
    assert!(flora.apply(&world, FloraCommand::Seed { x: 20, z: 8, species: Plant::Vaulttree, wood }), "fixture: the vaulttree");
    let mut c = config();
    c.founders[SP.index()].glider.as_mut().expect("a glider").check_search_m = 0.0;
    let mut fauna = Fauna::new(c);
    fauna.set_births_enabled(false);
    let sp = seedporter(&mut fauna, &world, 19, 8);
    let horizon = horizon();
    let climbing = (0..horizon).any(|_| {
        fauna.step(&world, &mut flora);
        animal(&fauna, sp).mobility.mode == MobilityMode::Climb
    });
    assert!(climbing, "fixture: walking east into the stem it climbs it");
    let lift = in_band_lift(&fauna, sp);
    let p0 = animal(&fauna, sp).pose;
    let bw = bellwing(&mut fauna, &world, p0.x - 0.3, p0.z, SURFACE_M + lift);
    let d = wait_distance(&fauna, sp, bw);
    let bearing = 0.75 * std::f64::consts::PI; // north-west of east, behind and to the side
    let place = |fauna: &mut Fauna| {
        let p = animal(fauna, sp).pose;
        let mut b = animal_mut(fauna, bw);
        b.pose.x = p.x + d * bearing.cos();
        b.pose.z = p.z - d * bearing.sin();
        b.pose.y_m = SURFACE_M + lift;
        b.mobility.mode = MobilityMode::Perched;
        b.mobility.falling = false;
    };
    place(&mut fauna);
    {
        let a = animal(&fauna, sp);
        let b = animal(&fauna, bw);
        let g = crate::body_of(&fauna.config, &a).expect("a body");
        let pg = crate::body_of(&fauna.config, &b).expect("a body");
        let h = fauna.config.founder(SP).hunter.expect("the seedporter's catch");
        let view = world.view();
        assert!(crate::is_prey_of(&fauna.config, &a, &b), "fixture: the bellwing is its prey");
        assert!(crate::step::in_strike_band(&view, &a, &g, &h, &b, &pg), "fixture: in its strike band");
        assert!(crate::step::faced_lunge_meets(&fauna.config, &view, &a, &g, &h, &b), "fixture: a faced lunge from there reaches it");
    }
    let y0 = animal(&fauna, sp).pose.y_m;
    let mut waited = 0;
    let mut climbed = 0;
    for _ in 0..horizon {
        if animal(&fauna, sp).mobility.mode != MobilityMode::Climb {
            break;
        }
        place(&mut fauna);
        fauna.step(&world, &mut flora);
        climbed += 1;
        waited += usize::from(animal(&fauna, sp).hunt.mode == HuntMode::Wait);
    }
    let a = animal(&fauna, sp);
    assert_eq!(waited, 0, "it waited {waited} of {climbed} ticks on the stem");
    assert!(a.pose.y_m > y0 || a.mobility.mode != MobilityMode::Climb, "it climbed on ({y0:.3} m to {:.3} m, {:?})", a.pose.y_m, a.mobility.mode);
}
