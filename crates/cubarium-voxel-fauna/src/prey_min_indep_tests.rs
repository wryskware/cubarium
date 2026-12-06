//! **ARRIVAL-TESTS-2 (independent pass): prey worth a hunter's while**
//! (`Hunter::prey_min_body_ratio`). What the implementer's `prey_size_tests` leaves open on
//! this side of the rule:
//!
//! - the Veilhound's **target choice** (`tactics::choose`, through `takes`) flips at the same
//!   minimum as the **strike's prey test** (`is_prey_of`), both just below and just above the
//!   prey's size ratio, with the minimum read against the hound's **adult** size (the hound
//!   stands at half its adult body), and with the minimum at 0 both take it;
//! - **carrion is not affected**: a hungry hound eats the carcass of a lineage below its
//!   minimum.
//!
//! Expectations come from the rule's definition: size is structure, `body / mass_scale`; a
//! prey is worth it when its size is at least `minimum × the hunter's adult size`. Every
//! minimum is set from that ratio by the case, never a shipped value. The arrival side
//! (`arrival::prey_of` at the same minimums) is `cubarium-voxel-sim`'s
//! `tests/it/arrival_prey_indep.rs`.

#[allow(dead_code)]
#[path = "predation_fixture.rs"]
mod fixture;

use crate::perception::{Percept, SIGHT, Track, class, posture};
use crate::{Activity, Command, Fauna, FaunaConfig, Founder, HuntConfig, StartingStores};
use cubarium_voxel_flora::{Flora, FloraConfig, Site};
use fixture::{EAST, HUNTING, SURFACE_Y, VOXEL_M, animal, animal_mut, clock_off, hunting_config, introduce, place, step_until};

const VH: Founder = Founder::Chorister;
const PREY: Founder = Founder::Seedporter;
/// The relative step either side of the exact ratio: far above floating-point noise in a
/// ratio of two products, far below any real difference in size.
const EPS: f64 = 1e-6;

/// Structure by definition: an organic body over its lineage's mass scale.
fn size_of(cfg: &FaunaConfig, f: Founder, body: f64) -> f64 {
    body / cfg.founder(f).mass_scale
}

fn adult_size(cfg: &FaunaConfig, f: Founder) -> f64 {
    size_of(cfg, f, cfg.founder(f).core.body_max)
}

/// The hound's table opened to the prey alone, with a window too wide to matter
/// (`prey_max_ratio` 100) and every other gate on the prey off; every lineage awake; the
/// minimum `min`.
fn config(min: f64) -> FaunaConfig {
    let mut c = hunting_config();
    for f in Founder::ALL {
        c.founders[f.index()].active = Activity::Always;
    }
    c.founders[PREY.index()].agility = 0.0;
    c.founders[PREY.index()].hunker.enabled = false;
    c.founders[VH.index()].senses.sight_half_angle_deg = 180.0;
    let h = c.founders[VH.index()].hunter.as_mut().expect("the Veilhound hunts");
    h.prey = [false; Founder::COUNT];
    h.prey[PREY.index()] = true;
    h.prey_juveniles_only = [false; Founder::COUNT];
    h.prey_ashore_only = [false; Founder::COUNT];
    h.prey_max_ratio = 100.0;
    h.prey_min_body_ratio = min;
    c
}

/// A one-hound pack at half its adult body and a grown prey (its body at its lineage's
/// `body_max`) 2 m east of it, the hound's record holding exactly the prey's sight track as
/// the senses would write it. The fauna, the hound's index and both ids.
fn scene(min: f64) -> (Fauna, usize, u64, u64) {
    let world = clock_off(23);
    let mut fauna = Fauna::new(config(min));
    fauna.set_births_enabled(false);
    let den = Site { x: 8, y: SURFACE_Y, z: 6 };
    fauna.found_group(&world, den, VH, HUNTING, 0.0, 1).first().copied().expect("a one-hound pack");
    let hound = fauna.animals().iter().find(|a| a.founder == Some(VH)).expect("a hound").id;
    let prey = introduce(&mut fauna, &world, PREY, StartingStores::FULL);
    let (vh_max, prey_max) = (fauna.config.founder(VH).core.body_max, fauna.config.founder(PREY).core.body_max);
    place(&mut fauna, hound, 2.0, 1.5, EAST);
    place(&mut fauna, prey, 4.0, 1.5, EAST);
    animal_mut(&mut fauna, hound).body = 0.5 * vh_max;
    animal_mut(&mut fauna, hound).eating = true;
    animal_mut(&mut fauna, prey).body = prey_max;
    let (h, p) = (animal(&fauna, hound), animal(&fauna, prey));
    let track = Track {
        known: true,
        id: prey,
        lineage: PREY.index() as u8,
        class: class::PREY,
        modes: SIGHT,
        x: p.pose.x,
        z: p.pose.z,
        y_m: p.pose.y_m,
        site: (p.site.x, p.site.y, p.site.z),
        grounded: true,
        d_m: (p.pose.x - h.pose.x).abs(),
        size_m: crate::body_of(&fauna.config, &p).expect("a body").length_m,
        tick: fauna.tick,
        heading: p.pose.heading_rad,
        posture: posture::ACTIVE,
        ..Track::default()
    };
    let mut percept = Percept::default();
    percept.tracks[0] = track;
    percept.n = 1;
    percept.tick = fauna.tick;
    fauna.side_mut(|s| {
        s.percepts.insert(hound, percept);
    });
    let i = fauna.animals().iter().position(|a| a.id == hound).expect("the hound");
    (fauna, i, hound, prey)
}

/// What the two uses decide for the scene at minimum `min`: the strike's prey test, and
/// whether the hound's choice of a target is the prey.
fn decisions(min: f64) -> (bool, bool) {
    let (fauna, i, hound, prey) = scene(min);
    let strike = crate::is_prey_of(&fauna.config, &animal(&fauna, hound), &animal(&fauna, prey));
    let chosen = crate::pack::tactics::choose(&fauna, i, &[]).map(|p| p.track.id);
    assert!(chosen.is_none() || chosen == Some(prey), "the only body it senses is the prey: {chosen:?}");
    (strike, chosen == Some(prey))
}

/// **The strike and the hound's choice of a target flip together at the prey's size ratio,
/// read against the hound's adult size.** `r` = the grown prey's size over the hound's adult
/// size. At minimum 0 and at `r (1 − ε)` the strike may land and the hound chooses it; at
/// `r (1 + ε)` neither. The hound stands at half its adult body, so a rule measured against
/// its current size would put the flip at `2r` and both sides of `r` would keep it.
#[test]
fn the_strike_and_the_hounds_target_choice_flip_together_at_the_prey_size_ratio() {
    let c = config(0.0);
    let r = adult_size(&c, PREY) / adult_size(&c, VH);
    assert!(r > 0.0 && r.is_finite(), "fixture: a ratio {r}");
    assert_eq!(decisions(0.0), (true, true), "with no minimum the grown prey is struck and chosen (fixture)");
    assert_eq!(decisions(r * (1.0 - EPS)), (true, true), "a minimum just under its size ratio {r} keeps it prey");
    assert_eq!(decisions(r * (1.0 + EPS)), (false, false), "a minimum just over its size ratio {r} takes it off both");
}

// ------------------------------------------------------------------ carrion

fn eaten(fauna: &Fauna, f: Founder) -> f64 {
    fauna.ledger.eaten_carrion_by_founder[f.index()]
}

/// **Carrion is not affected**: a hungry Veilhound pack between hunts, the old pack tactic
/// with the meal rule on, and a carcass of a bellwing lying within its carcass scan. The
/// hound's minimum is set to twice the bellwing's size ratio, so a grown bellwing is below it
/// by the rule's own arithmetic; a member still walks to the carcass and eats from it. The
/// carcass's mass is the meal fixture's 0.5 kg so that its size is no question: only its
/// lineage is below the minimum. The walk is bounded at twice the cruise time to the
/// carcass plus 100 ticks.
#[test]
fn a_carcass_of_a_lineage_below_the_minimum_is_still_eaten() {
    let world = clock_off(16);
    let mut flora = Flora::new(FloraConfig::default());
    let mut c = hunting_config();
    for f in Founder::ALL {
        c.founders[f.index()].active = Activity::Always;
    }
    c.hunt = HuntConfig { patrol: true, patrol_explore: 0.0, meal_first: true, ..HuntConfig::default() };
    // (BONDS stage 1: the old comparison tactic is gone; the default tactic runs.)
    // A full stomach is a handful of bites, from the config's own gut (as the meal fixture).
    let p = c.founders[VH.index()];
    let body = p.core.body_max;
    let period = c.manifest(VH).controller_period_s;
    let per = p.gut.throughput_factor(body, body) * body * period;
    c.founders[VH.index()].gut.bite_per_body_s = 0.25 * p.gut.capacity(body) / per;
    let r_bw = adult_size(&c, Founder::Bellwing) / adult_size(&c, VH);
    let min = 2.0 * r_bw;
    c.founders[VH.index()].hunter.as_mut().expect("the Veilhound hunts").prey_min_body_ratio = min;
    assert!(adult_size(&c, Founder::Bellwing) < min * adult_size(&c, VH), "fixture: a grown bellwing is under the minimum");
    let mut fauna = Fauna::new(c);
    let den = Site { x: 16, y: SURFACE_Y, z: 6 };
    assert!(fauna.apply(&world, Command::FoundPack { den, founder: VH, stores: HUNTING, heading_rad: EAST }));
    let teachers = fauna.config.teachers;
    let members: Vec<u64> = fauna.animals().iter().filter(|a| a.founder == Some(VH)).map(|a| a.id).collect();
    for (k, &id) in members.iter().enumerate() {
        place(&mut fauna, id, 4.0 + 0.5 * k as f64, 0.75 + 1.5 * (k % 2) as f64, EAST);
        fauna.controllers.set(id, crate::controller::heuristic(VH, teachers));
    }
    let d = 0.5 * fauna.config.hunt.carcass_scan_m;
    let a = animal(&fauna, members[0]).pose;
    let site = Site { x: ((a.x - d) / VOXEL_M).floor() as u32, y: SURFACE_Y, z: (a.z / VOXEL_M).floor() as u32 };
    fauna.lay_remains(site, Founder::Bellwing, 0.5, 0.0, VOXEL_M).expect("a bellwing's body is laid");
    let cruise = fauna.config.manifest(VH).cruise_m_per_s;
    let ticks = (2.0 * d / cruise * f64::from(crate::TICK_HZ)).ceil() as u32 + 100;
    let at = step_until(&mut fauna, &world, &mut flora, ticks, |f| eaten(f, VH) > 0.0);
    assert!(at.is_some(), "no hound ate the bellwing's carcass in {ticks} ticks: carrion must not follow the prey minimum");
}
