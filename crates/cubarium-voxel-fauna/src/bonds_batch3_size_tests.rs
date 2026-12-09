//! **BONDS-BATCH3 A: size counts on both sides of a Veilhound meeting** (Wrysk 2026-12-06,
//! `design/veilhound.md`, "Meetings between packs and the chase": "1, count size on both sides.").
//! The implementer's focused case.
//!
//! The rule: a hound's resolve counts `resolve_ally` for itself (its own length over its own: 1)
//! and, per grown packmate it senses, `resolve_ally` × that packmate's sensed length over its
//! own length, exactly as each grown opponent counts on the other side. Den and young terms are
//! unchanged (worth nothing here).
//!
//! In a pack whose hounds are all one size the packmate factor is 1 for every member, so the
//! rule changes a meeting only where a pack's own hounds differ in size. The case is therefore
//! two packs of two, equal ages (all arrived now, none old), the opponents and the hound `H`
//! full grown, `H`'s packmate `P` 0.7 of `H`'s length. Knobs set here: `resolve_ally` 1,
//! `resolve_old` 0, `yield_ratio` 0.95, `young_length_fraction` 0.5 (so `P` reads grown).
//! - `H` reads 1 + 0.7 = 1.7 against 1 + 1 = 2: 1.7 < 0.95 × 2 = 1.9, it yields. Before the
//!   rule it read 1 + 1 = 2 against 2 and held.
//! - Each opponent reads 2 against 1 (`H`) + 0.7 (`P`) = 1.7: 2 ≥ 0.95 × 1.7, it holds.
//! - The control, `P` full grown: `H` reads 2 against 2 and holds (and this proves `H` senses
//!   `P`: alone it would read 1 against 2 and yield).
//!
//! A child of `step`, sharing its predation fixture (a flat plain 12 m round in x, 3 m deep).

use super::predation_fixture::{animal, animal_mut, clock_off, introduce, place, EAST, WEST};
use crate::bonds::BondKind;
use crate::pack::tactics::MeetPhase;
use crate::test_social::tie;
use crate::{Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::{World, DT};
use cubarium_voxel_flora::{Flora, FloraConfig};

const VH: Founder = Founder::Chorister;
const LANE_Z: f64 = 1.625;
/// The small packmate's length over the hound's.
const SMALL: f64 = 0.7;

fn config() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    c.founders[VH.index()].active = crate::Activity::Always;
    let pk = c.founders[VH.index()].pack.as_mut().expect("the Veilhound has a pack table");
    pk.independence_age_s = 1000.0;
    pk.founder_age_min = 1.0;
    pk.founder_age_max = 1.5;
    pk.den_radius_m = 1.0;
    pk.close_in_m = 2.5;
    let t = &mut pk.tactics;
    t.meet_m = 3.0;
    t.display_s = 2.0;
    t.chase_max_m = 3.0;
    t.yield_ratio = 0.95;
    t.resolve_den = 0.0;
    t.resolve_young = 0.0;
    t.resolve_ally = 1.0;
    t.resolve_old = 0.0;
    t.old_age = 3.0;
    t.resolve_wound_half = 0.5;
    t.rival_factor = 0.5;
    t.young_length_fraction = 0.5;
    c.founders[VH.index()].social.as_mut().expect("the Veilhound has a social table").mark_cell_m = 2.0;
    c
}

/// A grown arrival (lived 0 s: not old), no den, no bonds, its own heuristic, neutral.
fn hound(f: &mut Fauna, w: &World, x: f64, z: f64, heading: f64) -> u64 {
    let id = introduce(f, w, VH, StartingStores::FULL);
    let teachers = f.config.teachers;
    f.controllers.set(id, crate::heuristic(VH, teachers));
    place(f, id, x, z, heading);
    let arrival = arrival_ticks(&f.config);
    let mut a = animal_mut(f, id);
    a.temperament = crate::Temperament::NEUTRAL;
    a.lifespan_ticks = a.lifespan_ticks.max(1_000_000);
    a.age_ticks = 0;
    // VH-AGES: its age on arrival the young band's least, as these cases read it.
    a.arrival_age_ticks = arrival;
    id
}

fn length(f: &Fauna, id: u64) -> f64 {
    crate::body_of(&f.config, &animal(f, id)).expect("a body").length_m
}

/// Steps 1.5 s (inside the 2 s display); whether each of `ids` ever yielded.
fn run(f: &mut Fauna, w: &World, ids: &[u64]) -> Vec<bool> {
    let mut flora = Flora::new(FloraConfig::default());
    let mut yielded = vec![false; ids.len()];
    for _ in 0..(1.5 / DT).round() as usize {
        f.step_with(w, &mut flora, 1);
        for (j, &id) in ids.iter().enumerate() {
            let m = f.side().hounds.get(&id).map(|h| h.meet).unwrap_or_default();
            yielded[j] |= m.phase == MeetPhase::Yield;
        }
    }
    yielded
}

/// **A smaller packmate counts less: the hound beside it yields where equal sizes hold**
/// (module note for the arithmetic). Pair `H` (5.125 m, facing east) + `P` (0.25 m behind,
/// 0.5 m aside) against pair `O1` (2 m east, facing west) + `O2` beside it, `H`–`P` and
/// `O1`–`O2` tied as companions. With `P` at 0.7 of `H`'s length `H` yields and neither
/// opponent does; with `P` full grown (the control) nobody of `H`, `O1`, `O2` yields.
#[test]
fn bonds_batch3_a_smaller_packmate_weighs_less_and_its_packmate_yields_where_equal_sizes_hold() {
    for (seed, small) in [(531, true), (532, false)] {
        let w = clock_off(seed);
        let mut f = Fauna::new(config());
        f.set_births_enabled(false);
        let h = hound(&mut f, &w, 5.125, LANE_Z, EAST);
        let p = hound(&mut f, &w, 4.875, 1.125, EAST);
        let o1 = hound(&mut f, &w, 7.125, LANE_Z, WEST);
        let o2 = hound(&mut f, &w, 7.375, 1.125, WEST);
        tie(&mut f, h, p, BondKind::Companion);
        tie(&mut f, o1, o2, BondKind::Companion);
        if small {
            // Length goes as the cube root of the body.
            let body = animal(&f, p).body * SMALL.powi(3);
            let mut a = animal_mut(&mut f, p);
            a.body = body;
        }
        let full = length(&f, h);
        assert!((length(&f, o1) - full).abs() < 1e-9 && (length(&f, o2) - full).abs() < 1e-9, "fixture: the opponents are H's size");
        let want = if small { SMALL } else { 1.0 };
        assert!((length(&f, p) / full - want).abs() < 1e-6, "fixture: P is {want} of H's length ({:.4})", length(&f, p) / full);
        let adult = f.config.founder(VH).adult_length_m;
        assert!(length(&f, p) >= 0.5 * adult, "fixture: P reads grown ({:.3} m of an adult {adult:.3} m)", length(&f, p));
        let y = run(&mut f, &w, &[h, o1, o2]);
        if small {
            assert!(y[0], "H weighs its small packmate at 0.7: 1.7 < 0.95 × 2, it yields ({y:?})");
        } else {
            assert!(!y[0], "control: H with a full-grown packmate reads 2 against 2 and holds ({y:?})");
        }
        assert!(!y[1] && !y[2], "small {small}: neither opponent yields ({y:?})");
    }
}

/// VH-AGES: the young founder band's least age, ticks (`founder_age_min` × `independence_age_s`).
fn arrival_ticks(c: &crate::FaunaConfig) -> u64 {
    let pk = c.founder(crate::Founder::Chorister).pack.expect("the Veilhound has a pack table");
    (pk.founder_age_min * pk.independence_age_s / crate::DT).round() as u64
}
