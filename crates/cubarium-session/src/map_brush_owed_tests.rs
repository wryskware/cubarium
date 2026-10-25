//! BRUSH-OWED-INDEP: independent tests that a held brush's total change follows strength ×
//! held time whatever the step rate. Written from the Map Editor checkpoint 3 contract
//! (`design/handoffs/map-editor-3-contract-2026-10-24.md` §1.2 step 3, §1.3, §1.4), not from
//! the code: each column in the footprint is owed `w × strength × min(dt_s, max_dt_s)` cells
//! plus its stroke residual; a step spends the whole part and keeps the fraction for the same
//! stroke's next step. One stroke is one undo transaction.
//!
//! The defect these guard against: every step of a fast stroke owes under one cell, and the
//! fraction was dropped between steps, so the stroke changed nothing and left no undo entry.
//!
//! **Explicit inputs only.** Each step passes its own `strength` and `dt_s`. Owed amounts are
//! exact in binary (`4 cells/s × 1/32 s = 0.125` cells), so sums carry no rounding. The test
//! sets two session settings itself rather than relying on their defaults: `max_dt_s` well
//! above every `dt_s` sent (so the cap never bites) and `stroke_idle_ms` far above any test's
//! length (so machine speed never closes a stroke mid-test).
//!
//! **Tolerance.** Under the rule, after `n` steps the column has changed by
//! `floor(Σ owed)` (the residual is always in `[0, 1)`), so the change is within one cell
//! below `strength × T` and never above it. The tests accept `strength × T − 1 <` change
//! `≤ strength × T`: wide enough for an implementation that rounds the residual in `f32`, and
//! far narrower than the defect (a change of 0 against an owed 4–6 cells).

use std::time::{Duration, Instant};

use super::*;
use crate::Reply;
use cubarium_voxel::{Config, Material, map};

/// Columns and height of the fixture: a 9 × 32 × 9 ring at 0.2 m, flat ground 3 m deep
/// (15 rows: bedrock y 0, rock y 1–13, soil top y 14), so a raise of 6 cells or a lower of
/// 6 cells stays far from the ceiling and from bedrock.
const W: u32 = 9;
const H: u32 = 32;
const D: u32 = 9;
const TOP: u32 = 14;
/// The sample column (the footprint's centre, `w = 1` under either falloff).
const CX: u32 = 4;
const CZ: u32 = 4;
const STRENGTH: f64 = 4.0;

fn session() -> Session {
    Session::new(SessionOptions { feed: false, exec: SimParams { threads: 1, ..Default::default() }, ..Default::default() })
}

/// A ticket's reply, waited for at most 60 s.
fn wait(s: &Session, ticket: u64) -> Result<Value, String> {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        match s.take_reply(ticket) {
            Reply::Ready(r) => return r,
            Reply::Pending => {
                assert!(Instant::now() < deadline, "ticket {ticket}: no reply in 60 s");
                std::thread::sleep(Duration::from_millis(1));
            }
            other => panic!("ticket {ticket}: {other:?}"),
        }
    }
}

fn edit(s: &Session, cmd: Value) -> Result<Value, String> {
    wait(s, s.map_edit(&cmd))
}

fn world(s: &Session) -> World {
    take_snapshot(&s.to_sim).expect("an editor snapshot").world
}

fn materials(s: &Session) -> Vec<Material> {
    world(s).view().material.to_vec()
}

fn centre_top(s: &Session) -> i64 {
    i64::from(world(s).view().surface_y(i64::from(CX), CZ).expect("the centre column has ground"))
}

/// A session with the flat fixture installed and the two explicit settings above.
fn installed() -> Session {
    let s = session();
    let config = Config { width: W, height: H, depth: D, voxel_m: 0.2, ..Default::default() };
    let world = map::flat_blank(config, Some(3.0)).unwrap();
    assert_eq!(world.view().surface_y(i64::from(CX), CZ), Some(TOP), "fixture: flat ground's top row");
    let prepared = Prepared {
        world,
        flora: Flora::new(Default::default()),
        fauna: Fauna::new(cubarium_voxel_fauna::FaunaConfig::placeholder()),
        label: "brush-owed".into(),
        exec: SimParams { threads: 1, ..Default::default() },
    };
    wait(&s, s.install_editor(prepared)).expect("fixture installed");
    {
        let mut ed = lock(&s.editor);
        ed.sculpt.config.max_dt_s = 1.0;
        ed.sculpt.config.stroke_idle_ms = 600_000;
    }
    s
}

/// One step of a held stroke on the centre column, radius 2 with smooth falloff.
fn step(kind: &str, stroke: i64, dt_s: f64) -> Value {
    json!({"op": "sculpt", "kind": kind, "stroke": stroke, "samples": [[CX, TOP, CZ]], "radius": 2,
           "strength": STRENGTH, "falloff": "smooth", "dt_s": dt_s})
}

/// Holds a stroke for `steps` steps of `dt_s` each, then ends it with `stroke_end`.
fn hold(s: &Session, kind: &str, stroke: i64, steps: u32, dt_s: f64) {
    for i in 0..steps {
        edit(s, step(kind, stroke, dt_s)).unwrap_or_else(|e| panic!("{kind} step {i} of stroke {stroke}: {e}"));
    }
    edit(s, json!({"op": "stroke_end", "stroke": stroke})).expect("stroke_end");
}

/// `strength × T − 1 < change ≤ strength × T` (see the module's tolerance note).
fn assert_owed(change: i64, owed: f64, what: &str) {
    assert!(
        (change as f64) > owed - 1.0 && (change as f64) <= owed,
        "{what}: the centre column changed by {change} cells; strength × held time owes {owed} \
         (expected within one cell below it)"
    );
}

fn undo_depth(s: &Session) -> u64 {
    let st = s.map_state();
    st["undo"]["depth"].as_u64().unwrap_or_else(|| panic!("map_state().undo.depth: {}", st["undo"]))
}

/// The columns farther than the radius from the centre (ring: no wrap reaches them on a 9-wide
/// map with centre 4 and radius 2) are untouched.
fn assert_outside_unchanged(s: &Session, before: &[Material], what: &str) {
    let cfg = world(s).config().clone();
    let now = materials(s);
    for z in 0..D {
        for x in 0..W {
            let (dx, dz) = (i64::from(x) - i64::from(CX), i64::from(z) - i64::from(CZ));
            if dx * dx + dz * dz <= 4 {
                continue;
            }
            for y in 0..H {
                let i = cfg.index(i64::from(x), y, z);
                assert_eq!(now[i], before[i], "{what}: column ({x},{z}) outside the radius changed at y {y}");
            }
        }
    }
}

/// Contract §1.2 step 3 and §1.4: a raise held for 1 s in 32 steps of 1/32 s, each owing
/// 0.125 cells at the centre column, raises it by about 4 cells (strength × held time), leaves
/// columns outside the brush alone, is exactly one undo entry, and that undo restores every
/// cell.
#[test]
fn a_raise_of_many_sub_cell_steps_still_raises_by_strength_times_time_as_one_undo() {
    let s = installed();
    let before = materials(&s);
    hold(&s, "raise", 1, 32, 1.0 / 32.0);
    assert_owed(centre_top(&s) - i64::from(TOP), STRENGTH * 1.0, "raise, 32 steps of 1/32 s");
    assert_outside_unchanged(&s, &before, "raise");
    assert_eq!(undo_depth(&s), 1, "the whole stroke is one undo entry");
    edit(&s, json!({"op": "undo"})).expect("undo the stroke");
    assert!(materials(&s) == before, "one undo restores the ground exactly");
    assert_eq!(centre_top(&s), i64::from(TOP));
    let again = edit(&s, json!({"op": "undo"}));
    assert!(again.is_err(), "nothing else was recorded for the stroke: {again:?}");
}

/// Contract §1.2 step 3 ("a slow loop makes bigger steps at the same rate"): the same 1.5 s
/// held in 4 steps of 0.375 s (1.5 cells owed each) and in 48 steps of 1/32 s (0.125 each)
/// changes the centre column by about the same 6 cells. Dropping the fraction would give
/// 4 and 0.
#[test]
fn the_same_held_time_in_few_large_or_many_small_steps_changes_the_ground_alike() {
    let few = installed();
    hold(&few, "raise", 1, 4, 0.375);
    let few_change = centre_top(&few) - i64::from(TOP);

    let many = installed();
    hold(&many, "raise", 1, 48, 1.0 / 32.0);
    let many_change = centre_top(&many) - i64::from(TOP);

    let owed = STRENGTH * 1.5;
    assert_owed(few_change, owed, "4 steps of 0.375 s");
    assert_owed(many_change, owed, "48 steps of 1/32 s");
    assert!(
        (few_change - many_change).abs() <= 1,
        "the step rate changed the result: {few_change} cells from few steps, {many_change} from many"
    );
}

/// The same rule downwards: a lower held for 1 s in 32 sub-cell steps lowers the centre
/// column by about 4 cells (all Soil/Rock above bedrock here), as one undo entry that
/// restores the ground.
#[test]
fn a_lower_of_many_sub_cell_steps_still_lowers_by_strength_times_time_as_one_undo() {
    let s = installed();
    let before = materials(&s);
    hold(&s, "lower", 1, 32, 1.0 / 32.0);
    assert_owed(i64::from(TOP) - centre_top(&s), STRENGTH * 1.0, "lower, 32 steps of 1/32 s");
    assert_outside_unchanged(&s, &before, "lower");
    assert_eq!(undo_depth(&s), 1, "the whole stroke is one undo entry");
    edit(&s, json!({"op": "undo"})).expect("undo the stroke");
    assert!(materials(&s) == before, "one undo restores the ground exactly");
}

/// Contract §1.2 step 3: the fraction is kept for the *same* stroke's next step. Stroke 1
/// owes 7 × 0.125 = 0.875 cells and changes nothing; stroke 2's single 0.125-cell step would
/// cross one whole cell only with stroke 1's fraction, so it changes nothing either, and no
/// transaction is kept (§1.4: one that nets to no change is dropped).
#[test]
fn a_new_stroke_starts_owing_nothing() {
    let s = installed();
    let before = materials(&s);
    hold(&s, "raise", 1, 7, 1.0 / 32.0);
    assert!(materials(&s) == before, "0.875 cells owed is no whole cell");
    hold(&s, "raise", 2, 1, 1.0 / 32.0);
    assert!(materials(&s) == before, "stroke 2 must not inherit stroke 1's 0.875 cells (top now {})", centre_top(&s));
    assert_eq!(undo_depth(&s), 0, "neither stroke changed anything, so neither is kept");
}
