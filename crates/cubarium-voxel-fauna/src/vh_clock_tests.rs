//! **VH-CLOCK** (Wrysk 2026-10-29, "you can do A i guess"): before desperation only a meal
//! that builds reserve resets a lying-up hound's starving clock. `desperate_s` and
//! `clock_reset_reserve` are set in each fixture.
use super::*;

const DESPERATE_S: f64 = 2.0;
const RESET: f64 = 0.01;

/// A lone hound lying up, starving at zero reserve, a calf in sight; its clock started.
fn scene() -> (World, Flora, Fauna, u64, u64) {
    let w = arena(21);
    let flora = Flora::new(FloraConfig::default());
    let mut f = Fauna::new(config());
    let h = pack_of(&mut f, &w, 1)[0];
    let (cx, _) = crate::pack::centre(den(), VOXEL_M);
    place(&mut f, h, cx, MID_Z, EAST);
    let c = calf(&mut f, &w, cx + 6.0, MID_Z);
    edit_tac(&mut f, |t| {
        t.desperate_s = DESPERATE_S;
        t.clock_reset_reserve = RESET;
    });
    animal_mut(&mut f, h).wound = tac(&f).lie_up_wound;
    starve(&mut f, h);
    f.tick = 100; // Off tick 0: the clock starts at `now.max(1)`.
    sees(&mut f, h, &[c]);
    decide(&mut f, &w, &flora, h);
    assert!(f.side().hounds[&h].starving_tick > 0, "fixture: the clock runs");
    (w, flora, f, h, c)
}

/// Sample the hound each tick for `ticks`, `feed(f, k)` before the k-th sample.
fn ticks(w: &World, flora: &Flora, f: &mut Fauna, h: u64, c: u64, n: u64, mut feed: impl FnMut(&mut Fauna, u64)) {
    for k in 0..n {
        feed(f, k);
        f.tick += 1;
        sees(f, h, &[c]);
        decide(f, w, flora, h);
    }
}

fn clock() -> u64 {
    cubarium_voxel::ticks_at_least_one(DESPERATE_S)
}

/// Scraps every tick (its stomach rising) that never reach the reserve: desperate at
/// `desperate_s`, and it commits despite its wound.
#[test]
fn scraps_that_never_build_reserve_leave_it_desperate_at_desperate_s() {
    let (w, flora, mut f, h, c) = scene();
    let t0 = f.side().hounds[&h].starving_tick;
    ticks(&w, &flora, &mut f, h, c, clock() - 1, |f, k| meal_in(f, h, 0.001 * (k + 1) as f64));
    assert!(!f.side().hounds[&h].desperate, "not before desperate_s");
    assert_eq!(f.side().hounds[&h].starving_tick, t0, "scraps do not reset the clock");
    ticks(&w, &flora, &mut f, h, c, 1, |f, k| meal_in(f, h, 0.001 * (clock() + k) as f64));
    assert_eq!(animal(&f, h).reserve, 0.0, "fixture: the reserve never built");
    let m = f.side().hounds[&h];
    assert!(m.desperate, "desperate at desperate_s: {m:?}");
    assert!(m.committed && m.target == Some(c), "hunger got it up: {m:?}");
}

/// Meals that build reserve by more than `clock_reset_reserve` of its full reserve reset the
/// clock and it never gets desperate; a rise just under that leaves the clock running.
#[test]
fn meals_that_build_reserve_reset_the_clock_and_a_rise_under_the_knob_does_not() {
    let (w, flora, mut f, h, c) = scene();
    let full = cap(&f, h);
    // Every half clock, a meal building 1.5 × the knob's share (upkeep may eat between).
    let half = clock() / 2;
    ticks(&w, &flora, &mut f, h, c, 4 * clock(), |f, k| {
        if k % half == half - 1 {
            animal_mut(f, h).reserve += 1.5 * RESET * full;
        }
    });
    let m = f.side().hounds[&h];
    assert!(!m.desperate && m.target.is_none(), "fed meals that build reserve: still lying up: {m:?}");

    // Just under the knob, all at once: the clock runs on.
    let (w, flora, mut f, h, c) = scene();
    let t0 = f.side().hounds[&h].starving_tick;
    ticks(&w, &flora, &mut f, h, c, 1, |f, _| animal_mut(f, h).reserve += 0.9 * RESET * full);
    assert_eq!(f.side().hounds[&h].starving_tick, t0, "a rise under clock_reset_reserve is no meal");
    ticks(&w, &flora, &mut f, h, c, clock(), |_, _| {});
    assert!(f.side().hounds[&h].desperate, "the clock ran on to desperate_s");
}

/// A reserve jittering at zero (up a hair, back to zero) never resets the clock.
#[test]
fn a_reserve_jittering_at_zero_does_not_reset_the_clock() {
    let (w, flora, mut f, h, c) = scene();
    let full = cap(&f, h);
    let t0 = f.side().hounds[&h].starving_tick;
    ticks(&w, &flora, &mut f, h, c, clock(), |f, k| {
        animal_mut(f, h).reserve = if k % 2 == 0 { 0.5 * RESET * full } else { 0.0 };
    });
    let m = f.side().hounds[&h];
    assert_eq!(m.starving_tick, t0, "jitter does not reset the clock");
    assert!(m.desperate, "desperate at desperate_s despite the jitter: {m:?}");
}
