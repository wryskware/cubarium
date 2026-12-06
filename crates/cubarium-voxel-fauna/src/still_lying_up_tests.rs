//! **STILL-REST-2: a Veilhound lying up wounded is still by choice** (HOUND-WOUND's lie-up,
//! VH-MEND's hunger clock). A starving hound wounded at `lie_up_wound` lies up by its pack
//! tactic: [`crate::still_reason`] excuses it ("lying up") while the rule keeps it lying up,
//! and stops the moment the rule lets it up, healed under `hunt_again_wound` or starved
//! `desperate_s`. A starving hound with no wound has no excuse. Every threshold is read from
//! the config; no tuned default is asserted.

#[path = "predation_fixture.rs"]
#[allow(dead_code)]
mod fixture;

use crate::{Activity, Fauna, FaunaConfig, Founder, Steer, Tactics};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Flora, FloraConfig, Site};
use fixture::{EAST, SURFACE_Y, VOXEL_M, animal, animal_mut, hunting_config, place};

const CH: Founder = Founder::Chorister;
const W: u32 = 128;
const D: u32 = 64;
const RING: f64 = W as f64 * VOXEL_M;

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

fn config() -> FaunaConfig {
    let mut c = hunting_config();
    for f in Founder::ALL {
        c.founders[f.index()].active = Activity::Always;
    }
    c
}

fn tac(f: &Fauna) -> Tactics {
    f.config.founder(CH).pack.expect("the Veilhound's pack table").tactics
}

/// One Veilhound founded alone at its den mid-arena, under its heuristic, starving (no
/// reserve, empty stomach, both latches on) with its own `wound`.
fn hound(w: &World, wound: f64) -> (Fauna, u64) {
    let mut f = Fauna::new(config());
    let den = Site { x: W / 2, y: SURFACE_Y, z: D / 2 };
    f.found_group(w, den, CH, fixture::HUNTING, 0.0, 1).first().copied().expect("a Veilhound pack");
    f.set_births_enabled(false);
    f.world_geometry = Some((RING, VOXEL_M));
    let teachers = f.config.teachers;
    let h = f.animals().iter().find(|a| a.founder == Some(CH) && crate::test_social::founded_hound(a)).expect("an adult").id;
    f.controllers.set(h, crate::controller::heuristic(CH, teachers));
    let (cx, cz) = crate::pack::centre(den, VOXEL_M);
    place(&mut f, h, cx, cz, EAST);
    {
        let mut a = animal_mut(&mut f, h);
        a.pose.y_m = crate::surface_m(SURFACE_Y, VOXEL_M);
        a.wound = wound;
        a.reserve = 0.0;
        a.stomach = crate::Stomach::default();
        a.eating = true;
        a.emergency = true;
    }
    (f, h)
}

/// Two seconds: several of its controller's samples.
fn run(f: &mut Fauna, w: &World, flora: &mut Flora) {
    for _ in 0..2 * u64::from(crate::TICK_HZ) {
        f.step(w, flora);
    }
}

fn reason(f: &Fauna, h: u64) -> Option<&'static str> {
    crate::still_reason(f, &animal(f, h))
}

/// Lying up, it is excused; healed under `hunt_again_wound` it is up, and the excuse is gone.
#[test]
fn a_hound_lying_up_wounded_is_excused_until_it_heals() {
    let w = arena(5);
    let mut flora = Flora::new(FloraConfig::default());
    let t = tac(&Fauna::new(config()));
    assert!(t.lie_up_wound < 1.0 && t.hunt_again_wound < t.lie_up_wound, "fixture: the lie-up rule is on");
    let (mut f, h) = hound(&w, 0.5 * (t.lie_up_wound + 1.0));
    run(&mut f, &w, &mut flora);
    assert!(animal(&f, h).emergency, "fixture: starving");
    assert_eq!(f.steer_of(h), Some(Steer::Pack), "fixture: its pack tactic steers it");
    assert!(f.side().lying_up.contains_key(&h), "fixture: lying up by the wound rule");
    assert_eq!(reason(&f, h), Some("lying up"), "a hound lying up wounded is still by choice");

    animal_mut(&mut f, h).wound = 0.5 * t.hunt_again_wound;
    run(&mut f, &w, &mut flora);
    assert!(!f.side().lying_up.contains_key(&h), "fixture: healed, the rule lets it up");
    assert!(animal(&f, h).emergency, "fixture: still starving");
    assert_eq!(reason(&f, h), None, "healed and starving: no excuse");
}

/// Starved `desperate_s` lying up, hunger gets it up: still lying up by the wound rule, but
/// the excuse is gone.
#[test]
fn a_hound_got_up_by_hunger_has_no_excuse() {
    let w = arena(6);
    let mut flora = Flora::new(FloraConfig::default());
    let t = tac(&Fauna::new(config()));
    assert!(t.desperate_s.is_finite() && t.desperate_s > 0.0, "the case needs a finite clock");
    let (mut f, h) = hound(&w, 0.5 * (t.lie_up_wound + 1.0));
    run(&mut f, &w, &mut flora);
    assert_eq!(reason(&f, h), Some("lying up"), "fixture: lying up, excused");
    let t0 = f.side().hounds[&h].starving_tick;
    assert!(t0 > 0, "fixture: the starving clock runs");
    f.tick = t0 + cubarium_voxel::ticks_at_least_one(t.desperate_s);
    run(&mut f, &w, &mut flora);
    assert!(f.side().hounds[&h].desperate, "fixture: hunger got it up");
    assert!(f.side().lying_up.contains_key(&h), "fixture: still lying up by the wound alone");
    assert_eq!(reason(&f, h), None, "got up by hunger: no excuse");
}

/// A starving hound with no wound is not lying up, and has no excuse.
#[test]
fn a_starving_hound_not_lying_up_has_no_excuse() {
    let w = arena(7);
    let mut flora = Flora::new(FloraConfig::default());
    let (mut f, h) = hound(&w, 0.0);
    run(&mut f, &w, &mut flora);
    assert!(animal(&f, h).emergency, "fixture: starving");
    assert!(!f.lying_up(h), "not lying up");
    assert_eq!(reason(&f, h), None, "a starving hound not lying up has no excuse");
}

#[path = "still_rest_lying_up_indep_tests.rs"]
mod still_rest_lying_up_indep;
