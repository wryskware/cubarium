//! FRAME-CAP (independent pass): the presenter's pace under a cap set while it runs
//! (`Hosted::set_fps_cap` stores the cap and rings the bell; `presenter_main` hands it to
//! [`Pace::set_fps`] at its next pass). Time is explicit instants: a presenter that always
//! has a picture ready begins one whenever its pass is due, and sleeps until the deadline
//! [`Pace::wait`] gives, or is woken early (a bell: another frame finishing, a slot coming
//! free, or the cap itself changing). Expectations come from the cap's meaning: with a cap
//! of N, consecutive picture starts are at least 1/N s apart (so a 1 s window holds at most
//! N + 1), and a presenter with nothing in its way reaches N.
use super::*;

const MS: Duration = Duration::from_millis(1);

/// One nanosecond: `Duration::from_secs_f64(1/N)` truncates the period to whole
/// nanoseconds, so a spacing may fall short of the exact 1/N by under 1 ns.
const ROUNDING: Duration = Duration::from_nanos(1);

/// A presenter whose every due pass begins a picture, run from `from` to `to` (offsets from
/// `base`). It sleeps to each wait's deadline unless a wake in `wakes` comes first (a bell);
/// at each wake whose entry carries a cap, that cap is set before the pass, as
/// `presenter_main` does with `Shared.fps_cap`. Returns the picture starts.
fn present(pace: &mut Pace, base: Instant, from: Duration, to: Duration, wakes: &[(Duration, Option<f64>)]) -> Vec<Duration> {
    let mut starts = Vec::new();
    let mut t = from;
    let mut next_wake = 0;
    while t < to {
        while next_wake < wakes.len() && wakes[next_wake].0 <= t {
            if let Some(cap) = wakes[next_wake].1 {
                pace.set_fps(cap);
            }
            next_wake += 1;
        }
        let due = pace.due(base + t);
        let tried = due.then_some(Try::Began);
        if due {
            starts.push(t);
            pace.tried(base + t, Try::Began);
        }
        let until = pace.wait(base + t, tried, None).until() - base;
        assert!(until >= t, "a wait ends before it starts: {until:?} < {t:?}");
        // Woken by the bell, or at the deadline.
        t = match wakes.get(next_wake) {
            Some(&(w, _)) if w < until => w,
            _ => until,
        };
        // A deadline equal to now would spin: the pace must never hand that back twice.
        assert!(starts.len() < 100_000, "the presenter spins");
    }
    starts
}

fn min_gap(starts: &[Duration]) -> Duration {
    starts.windows(2).map(|w| w[1] - w[0]).min().unwrap_or(Duration::MAX)
}

/// **With a cap of N, pictures begin at most N times a second, and an unhindered presenter
/// reaches N.** For caps from 1 to 1000 a second over 2 s: every spacing is at least 1/N
/// (less the period's nanosecond rounding) and the count is 2N, give or take the one start a
/// window's edge can hold. Rejects a cap read as a period in the wrong unit, a pace that
/// lets a picture begin early, and one that draws far less than its cap.
#[test]
fn frame_cap_indep_a_cap_of_n_spaces_picture_starts_by_one_nth_of_a_second() {
    let base = Instant::now();
    for cap in [1.0, 10.0, 30.0, 60.0, 144.0, 1000.0] {
        let mut pace = Pace::of_fps(cap);
        let starts = present(&mut pace, base, Duration::ZERO, Duration::from_secs(2), &[]);
        let period = Duration::from_secs_f64(1.0 / cap);
        assert!(min_gap(&starts) + ROUNDING >= period, "cap {cap}: two starts {:?} apart", min_gap(&starts));
        let n = starts.len() as f64;
        assert!((n - 2.0 * cap).abs() <= 1.0, "cap {cap}: {n} starts in 2 s");
    }
}

/// **Waking the presenter often does not beat the cap.** Bells every millisecond (frames
/// finishing, slots freed: each a pass) with a cap of 30: still at most 30 starts in any
/// second, spaced 1/30 s. Rejects a pace that begins a picture at every pass it is woken for.
#[test]
fn frame_cap_indep_frequent_wakes_do_not_beat_the_cap() {
    let base = Instant::now();
    let mut pace = Pace::of_fps(30.0);
    let wakes: Vec<_> = (1..2000).map(|i| (i * MS, None)).collect();
    let starts = present(&mut pace, base, Duration::ZERO, Duration::from_secs(2), &wakes);
    assert!(min_gap(&starts) + ROUNDING >= Duration::from_secs_f64(1.0 / 30.0), "starts {:?} apart", min_gap(&starts));
    assert!(starts.len() <= 61, "{} starts in 2 s at 30 a second", starts.len());
}

/// **A cap changed while the presenter runs takes effect at once, without a restart.**
/// At 10 a second, the cap is raised to 100 at 1.005 s (the bell `set_fps_cap` rings wakes
/// the presenter mid-wait, 5 ms after a start): the next picture begins then, not at the
/// old period's 1.1 s, and the next second holds 100 starts 10 ms apart. Lowered to 4 a
/// second at 2.5 s: no start sooner than 250 ms after the last, and 4 in the following
/// second. Rejects a cap read only when the presenter starts, and a new cap that waits out
/// the old period first.
#[test]
fn frame_cap_indep_a_cap_changed_while_running_takes_effect_at_the_next_pass() {
    let base = Instant::now();
    let mut pace = Pace::of_fps(10.0);
    let raise = Duration::from_millis(1005);
    let lower = Duration::from_millis(2500);
    let end = Duration::from_millis(3600);
    let starts = present(&mut pace, base, Duration::ZERO, end, &[(raise, Some(100.0)), (lower, Some(4.0))]);

    let before: Vec<_> = starts.iter().copied().filter(|&s| s < raise).collect();
    assert_eq!(before.len(), 11, "10 a second over [0, 1.005 s): {before:?}");
    let after_raise: Vec<_> = starts.iter().copied().filter(|&s| s >= raise && s < lower).collect();
    // The last start was at 1.0 s; at the wake (1.005 s) only 5 ms have passed, so the first
    // start under the new cap is 10 ms after the last: 1.010 s, never the old period's 1.1 s.
    assert_eq!(after_raise.first().copied(), Some(Duration::from_millis(1010)), "first start after the raise: {:?}", after_raise.first());
    let in_second = after_raise.iter().filter(|&&s| s < raise + Duration::from_secs(1)).count();
    assert!((99..=101).contains(&in_second), "{in_second} starts in the second after raising the cap to 100");
    assert!(min_gap(&after_raise) + ROUNDING >= 10 * MS);

    let last_fast = *after_raise.last().unwrap();
    let after_lower: Vec<_> = starts.iter().copied().filter(|&s| s >= lower).collect();
    let first_slow = *after_lower.first().expect("a picture after lowering the cap");
    assert!(first_slow - last_fast + ROUNDING >= 250 * MS, "lowered to 4 a second, yet a start {:?} after the last", first_slow - last_fast);
    assert!(min_gap(&after_lower) + ROUNDING >= 250 * MS);
    let in_second = after_lower.iter().filter(|&&s| s < first_slow + Duration::from_secs(1)).count();
    assert_eq!(in_second, 4, "starts in the second after lowering the cap: {after_lower:?}");
}

/// **"No cap" is the top of the range, 1000 a second; a cap is never above it nor below one
/// a second.** `set_fps` with a huge rate spaces starts 1 ms apart; with a rate under one,
/// 1 s. (The dev panel's "No cap" row sets 1000.)
#[test]
fn frame_cap_indep_no_cap_is_a_thousand_a_second_and_the_floor_is_one() {
    let base = Instant::now();
    let mut pace = Pace::of_fps(60.0);
    pace.set_fps(1e9);
    let starts = present(&mut pace, base, Duration::ZERO, Duration::from_millis(100), &[]);
    assert!(min_gap(&starts) + ROUNDING >= MS, "a start {:?} after the last", min_gap(&starts));
    assert!((99..=101).contains(&starts.len()), "{} starts in 100 ms with no cap", starts.len());
    pace.set_fps(0.25);
    let t = *starts.last().unwrap();
    let slow = present(&mut pace, base, t + MS, t + Duration::from_millis(3500), &[]);
    assert!(min_gap(&slow) + ROUNDING >= Duration::from_secs(1));
    assert_eq!(slow.len(), 3, "one a second at the floor: {slow:?}");
}
