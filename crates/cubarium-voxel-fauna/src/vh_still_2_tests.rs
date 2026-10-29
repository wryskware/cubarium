//! **VH-STILL-2**: a test's approach that makes no progress (closing by `progress_m`) in
//! `give_up_stall_s` is broken off as a test is (the group shunned, the give-up stamped and
//! counted, rest, then the search); one closing in slowly, faster than that, goes on. The
//! hound is placed each tick (its walk not stepped), so its distance is the case's; the
//! stall and progress knobs are set here, never read as defaults.

use super::*;

const STALL_S: f64 = 3.0;
const PROGRESS_M: f64 = 0.5;

fn stall_family() -> (World, Flora, Fauna, u64, [u64; 3]) {
    // As `family`, its knobs set before the fauna is made.
    let w = arena(9);
    let flora = Flora::new(FloraConfig::default());
    let mut c = config(f64::MAX);
    let t = &mut c.founders[CH.index()].pack.as_mut().expect("the Veilhound's pack table").tactics;
    t.give_up_stall_s = STALL_S;
    t.progress_m = PROGRESS_M;
    let mut f = Fauna::new(c);
    let h = hound(&mut f, &w, 8.0);
    let a1 = strider(&mut f, &w, false, 16.0, MID_Z - 1.5);
    let calf = strider(&mut f, &w, true, 16.5, MID_Z);
    let a2 = strider(&mut f, &w, false, 16.0, MID_Z + 1.5);
    (w, flora, f, h, [a1, calf, a2])
}

/// Held 8.5 m west of the calf (where it took the test, beyond the stop band), seeing the
/// family every tick: the approach is broken off at `give_up_stall_s`, not before.
#[test]
fn an_approach_held_without_progress_breaks_off_at_the_stall() {
    let (w, flora, mut f, h, fam) = stall_family();
    let (tid, tx, tz) = start_test(&mut f, &w, &flora, h, &fam);
    let start = f.tick;
    let stall = cubarium_voxel::ticks_at_least_one(STALL_S);
    let mut ended = None;
    for k in 1..=stall + 3 {
        f.tick = start + k;
        stand(&mut f, h, (tx, tz), 8.5, -std::f64::consts::FRAC_PI_2, 0.0);
        sees(&mut f, h, &fam, None);
        decide(&mut f, &w, &flora, h);
        let m = mem(&f, h);
        if m.target != Some(tid) || m.test != TestPhase::Approach {
            ended = Some(k);
            break;
        }
    }
    let m = mem(&f, h);
    let k = ended.unwrap_or_else(|| panic!("the stalled approach never ended in {} ticks: {m:?}", stall + 3));
    assert!(k + 1 >= stall && k <= stall + 1, "it ends at the stall ({stall} ticks), not at tick {k}");
    assert!(m.target.is_none() && !m.committed && m.test == TestPhase::None, "broken off: no test in hand: {m:?}");
    assert!(fam.iter().all(|&id| m.shuns(id, f.tick)), "the family shunned: {m:?}");
    assert_eq!((m.gave_up_tick, f.ledger.hound_give_ups), (f.tick, 1), "the give-up stamped and counted");
    f.tick += cubarium_voxel::ticks_at_least_one(REST_S) + 1;
    sees(&mut f, h, &fam, None);
    decide(&mut f, &w, &flora, h);
    assert!(mem(&f, h).target.is_none(), "no test taken up again");
    assert_eq!(f.ledger.hound_tests, 1, "one test only");
    assert_eq!(f.side().hound_teach[&h].held, "search", "after the rest, the search runs");
}

/// Closing in by `progress_m` every two thirds of `give_up_stall_s` (slowly, but faster than
/// the stall), still beyond the stop band after four stalls' time: the approach goes on.
#[test]
fn an_approach_closing_in_slowly_does_not_trip_the_stall() {
    let (w, flora, mut f, h, fam) = stall_family();
    let (tid, tx, tz) = start_test(&mut f, &w, &flora, h, &fam);
    let start = f.tick;
    let stall = cubarium_voxel::ticks_at_least_one(STALL_S);
    // 1.1 × progress_m per (2/3) stall: each step counts as progress.
    let rate = 1.1 * PROGRESS_M / (2.0 / 3.0 * STALL_S);
    for k in 1..=4 * stall {
        f.tick = start + k;
        let r = 8.5 - rate * k as f64 * DT;
        assert!(r > TEST_M + ARRIVE_M, "fixture: still beyond the stop band at {r:.2} m");
        stand(&mut f, h, (tx, tz), r, -std::f64::consts::FRAC_PI_2, 0.0);
        sees(&mut f, h, &fam, None);
        decide(&mut f, &w, &flora, h);
        let m = mem(&f, h);
        assert!(m.target == Some(tid) && m.test == TestPhase::Approach && m.gave_up_tick == 0, "tick {k} ({r:.2} m): the approach goes on: {m:?}");
    }
    assert_eq!(f.ledger.hound_give_ups, 0);
}
