//! FRAME-TAILS-TESTS: the plant revision's step budget a GPU world frame gives
//! (`plant_budget`: the frame's milliseconds less what the last frame spent outside the
//! steps, kept between the least and the most a frame's steps may take).
#![forbid(unsafe_code)]

use super::super::{PLANT_STEPS_MAX_MS, PLANT_STEPS_MIN_MS, plant_budget};

/// **Whatever the last frame spent outside the steps (nothing, a little, the whole frame, far
/// more, the largest float), the steps get a finite budget within the clamp, never more for a
/// busier frame, and a frame spent wholly elsewhere still gets the least.** Guards a budget
/// that goes negative or unbounded with the measured time (a frame with no room planning
/// nothing, or one with room planning a whole revision).
#[test]
fn the_plant_step_budget_stays_in_its_clamp_for_any_measured_frame() {
    assert!(PLANT_STEPS_MIN_MS > 0.0 && PLANT_STEPS_MIN_MS <= PLANT_STEPS_MAX_MS, "fixture: a clamp with room");
    let spent = [0.0, 1e-9, 0.5, 2.0, 3.0, 6.5, 9.99, 10.0, 11.0, 13.999, 14.0, 14.001, 20.0, 1e3, 1e12, f64::MAX, f64::INFINITY];
    let mut last = f64::INFINITY;
    for &other in &spent {
        let b = plant_budget(other);
        assert!(b.is_finite() && (PLANT_STEPS_MIN_MS..=PLANT_STEPS_MAX_MS).contains(&b), "{other} ms elsewhere gave the steps {b} ms");
        assert!(b <= last, "{other} ms elsewhere gave the steps {b} ms, more than a less busy frame ({last} ms)");
        last = b;
    }
    assert_eq!(plant_budget(f64::MAX), PLANT_STEPS_MIN_MS, "a frame spent wholly elsewhere still gets the least");
    assert_eq!(plant_budget(1e12), PLANT_STEPS_MIN_MS);
}
