//! WATER-V2B independent tests (wv2b-tests): the weather-driven free-camera water, from
//! Wrysk's 10-25 spec ("the look depends on the weather. how much wind there is,
//! rain/storm"). Every input here is an explicit test setting; no tuned default is pinned.
use super::*;

/// Explicit test knobs: a nonzero calm breakpoint and uneven segment widths, so a mapping
/// that forgets to subtract `wind_calm`, or divides by the wrong width, misses an anchor.
fn inputs() -> WeatherInputs {
    WeatherInputs {
        wind_calm: 0.5,
        wind_lake: 2.0,
        wind_lively: 5.0,
        wind_gain: 1.5,
        wind_ease_s: 2.0,
        rain_ease_s: 3.0,
        rain_roughness: 0.5,
        ring_gain: 1.0,
    }
}

/// Synthetic anchors whose continuous knobs rise strictly calm < lake < lively, with the
/// lattice (wavelengths, speeds, headings) shared so only amplitudes and scalars differ.
fn ordered_presets() -> [ScreenWater; 3] {
    let p = |k: f32| ScreenWater {
        mirror: 0.2 + 0.3 * k,
        clarity: 1.0 + k,
        gust: 0.5 + 0.5 * k,
        refraction: 0.01 + 0.04 * k,
        sun_glint: 1.0 + 0.2 * k,
        rings: 0.8 + 0.1 * k,
        ripple_tilt: [0.02 + 0.04 * k, 0.01 + 0.03 * k, 0.005 + 0.02 * k],
        streak_tilt: 0.01 + 0.05 * k,
        ..ScreenWater::calm()
    };
    [p(0.0), p(1.0), p(2.0)]
}

fn weather(k: WeatherInputs) -> WeatherWater {
    WeatherWater { inputs: k, presets: ordered_presets() }
}

/// The continuous knobs the weather is meant to move (march counts stay fixed).
fn knobs(w: &ScreenWater) -> Vec<f32> {
    let mut v = vec![w.mirror, w.clarity, w.gust, w.refraction, w.sun_glint, w.rings, w.streak_tilt];
    v.extend(w.ripple_tilt);
    v
}

fn frame() -> ScreenFrame {
    ScreenFrame { seconds: 77.0, breeze: Breeze::default(), rain: [0.0; 3], world: [512, 512], wrap_z: true }
}

/// Drive `state` for `span` seconds from the clock `t` toward `(wind, rain)` with
/// alternating long and short frames (1/30 s, 1/144 s), returning each frame's `(dt, eased)`.
fn run(state: &mut WeatherState, k: WeatherInputs, t: &mut f64, span: f64, wind: f32, rain: f32) -> Vec<(f32, (f32, f32))> {
    let mut out = Vec::new();
    let (t1, mut i) = (*t + span, 0u32);
    while *t < t1 {
        let dt = if i % 2 == 0 { 1.0 / 30.0 } else { 1.0 / 144.0 };
        *t += dt;
        i += 1;
        out.push((dt as f32, state.advance(k, *t, wind, rain)));
    }
    out
}

/// A gust and a shower that begin (and end) between two frames move the eased inputs at
/// most at their response rate each frame (`step * dt / ease_s`, whatever the frame's
/// length), never past the target, and converge to it. Catches: snapping to the new target
/// on onset, easing in milliseconds, a fixed fraction per call regardless of `dt`, wind and
/// rain response times swapped, and the wind gain not reaching the eased wind.
#[test]
fn a_gust_or_shower_onset_eases_at_its_response_rate_and_converges() {
    let k = inputs();
    let mut s = WeatherState::default();
    s.advance(k, 0.0, 0.0, 0.0);
    let mut clock = 0.0;
    let settled = run(&mut s, k, &mut clock, 1.0, 0.0, 0.0);
    assert!(settled.iter().all(|(_, e)| *e == (0.0, 0.0)), "still air drifted: {settled:?}");

    let raw = 4.0; // dry packet peaks, before the gain
    let target = (raw * k.wind_gain, 1.0);
    for (from, to) in [((0.0, 0.0), target), (target, (0.0, 0.0))] {
        let steps = run(&mut s, k, &mut clock, 40.0, if to.0 > 0.0 { raw } else { 0.0 }, to.1);
        let mut prev: (f32, f32) = from;
        for (n, (dt, now)) in steps.iter().enumerate() {
            for (axis, (p, c, goal, start, tau)) in [
                ("wind", (prev.0, now.0, to.0, from.0, k.wind_ease_s)),
                ("rain", (prev.1, now.1, to.1, from.1, k.rain_ease_s)),
            ] {
                let bound = (goal - start).abs() * dt / tau * (1.0 + 1e-4) + 1e-6;
                assert!((c - p).abs() <= bound, "{axis} frame {n}: {p} -> {c} moved more than {bound} (dt {dt})");
                // Toward the goal, never beyond it.
                assert!((c - p) * (goal - start) >= 0.0, "{axis} frame {n} moved away: {p} -> {c}");
                assert!((c - goal) * (start - goal) >= -1e-6, "{axis} frame {n} overshot: {c} past {goal}");
            }
            if n == 0 {
                assert!(now.0 != from.0 && now.1 != from.1, "the first frame did not respond: {now:?}");
            }
            prev = *now;
        }
        // 40 s is over 13 response times for both: within 1e-3 of the step.
        assert!((prev.0 - to.0).abs() < 1e-3 * target.0 && (prev.1 - to.1).abs() < 1e-3, "did not converge: {prev:?} vs {to:?}");
    }
}

/// The interpolated look (every continuous knob) never steps when a strong gust and heavy
/// rain begin between two frames: at 60 fps each frame moves each knob by a small share of
/// the whole calm-to-storm change. Catches a look fed the raw instead of the eased weather,
/// and a mapping that jumps between anchors.
#[test]
fn the_look_never_steps_on_a_storm_onset_or_end() {
    let k = inputs();
    let w = weather(k);
    let mut s = WeatherState::default();
    s.advance(k, 0.0, 0.0, 0.0);
    // Past lively once the gain applies (6 * 1.5 = 9 > 5).
    for (wind, rain, t0) in [(6.0, 1.0, 0.0), (0.0, 0.0, 30.0)] {
        let before = s.advance(k, t0, if t0 == 0.0 { 0.0 } else { 6.0 }, if t0 == 0.0 { 0.0 } else { 1.0 });
        let start = knobs(&w.mapped(before.0, before.1));
        let mut looks = vec![start.clone()];
        for i in 1..=(30 * 60) {
            let (ew, er) = s.advance(k, t0 + f64::from(i) / 60.0, wind, rain);
            looks.push(knobs(&w.mapped(ew, er)));
        }
        let end = looks.last().unwrap().clone();
        for j in 0..start.len() {
            let total = (end[j] - start[j]).abs();
            assert!(total > 0.0, "knob {j} did not follow the weather at all");
            let worst = looks.windows(2).map(|p| (p[1][j] - p[0][j]).abs()).fold(0.0f32, f32::max);
            assert!(worst <= 0.1 * total, "knob {j} stepped {worst} of {total} in one frame");
        }
    }
}

/// Over many breakpoint sets (ordered, nonzero calm, uneven widths) the weather scale is
/// 0 at and below calm, 1 at lake, 2 at and above lively, never decreasing in wind, and
/// each knob of ordered anchors never decreases with wind. Catches a non-monotone or
/// mis-anchored wind mapping that the fixed 0/2/5 breakpoints would hide.
#[test]
fn more_wind_never_reads_calmer_for_any_ordered_breakpoints() {
    let mut seed = 0x2545_f491_u64;
    let mut unit = || {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (seed >> 40) as f32 / (1u64 << 24) as f32
    };
    for case in 0..60 {
        let calm = 0.1 + unit();
        let lake = calm + 0.05 + 2.0 * unit();
        let lively = lake + 0.05 + 3.0 * unit();
        let w = weather(WeatherInputs { wind_calm: calm, wind_lake: lake, wind_lively: lively, ..inputs() });
        let ctx = format!("case {case}: {calm} {lake} {lively}");
        assert_eq!(w.position(calm), 0.0, "{ctx}");
        assert_eq!(w.position(calm - 0.5), 0.0, "{ctx}");
        assert!((w.position(lake) - 1.0).abs() < 1e-6, "{ctx}");
        assert_eq!(w.position(lively), 2.0, "{ctx}");
        assert_eq!(w.position(lively + 10.0), 2.0, "{ctx}");
        assert_eq!(w.mapped(lake, 0.0), w.presets[1], "{ctx}");
        let (lo, hi) = (calm - 1.0, lively + 1.0);
        let mut prev = (w.position(lo), knobs(&w.mapped(lo, 0.3)));
        for i in 1..=400 {
            let wind = lo + (hi - lo) * i as f32 / 400.0;
            let now = (w.position(wind), knobs(&w.mapped(wind, 0.3)));
            assert!((0.0..=2.0).contains(&now.0), "{ctx}: position {} at {wind}", now.0);
            assert!(now.0 >= prev.0, "{ctx}: scale fell at {wind}");
            for (j, (a, b)) in prev.1.iter().zip(&now.1).enumerate() {
                assert!(b >= a, "{ctx}: knob {j} fell at {wind}: {a} -> {b}");
            }
            prev = now;
        }
    }
}

/// Rain roughens and never calms: at every wind, more falling rain strictly raises every
/// nonzero ripple and streak tilt and leaves the other knobs alone; a storm (wind past
/// lively, full rain) is rougher than lively itself; rain never lowers the rings, which
/// `ring_gain` scales. Catches rain having no effect (the implementer's checks use >=),
/// rain lowering roughness or rings, and rain moving the scale's other knobs.
#[test]
fn rain_strictly_roughens_and_a_storm_goes_past_lively() {
    let k = inputs();
    let w = weather(k);
    for wind in [0.0, 1.0, 2.0, 3.5, 5.0, 9.0] {
        let mut prev = w.mapped(wind, 0.0);
        for rain in [0.25, 0.5, 1.0] {
            let wet = w.mapped(wind, rain);
            for l in 0..3 {
                assert!(wet.ripple_tilt[l] > prev.ripple_tilt[l], "wind {wind} rain {rain}: ripple {l} not rougher");
            }
            assert!(wet.streak_tilt > prev.streak_tilt, "wind {wind} rain {rain}: streaks not rougher");
            assert!(wet.rings >= prev.rings, "wind {wind} rain {rain}: rain lowered the rings");
            let calm_knobs = |x: &ScreenWater| (x.mirror, x.clarity, x.gust, x.refraction, x.sun_glint);
            assert_eq!(calm_knobs(&wet), calm_knobs(&prev), "wind {wind}: rain moved a non-roughness knob");
            prev = wet;
        }
    }
    let lively = w.presets[2];
    let storm = w.mapped(k.wind_lively * 2.0, 1.0);
    assert!(storm.ripple_tilt.iter().zip(lively.ripple_tilt).all(|(s, l)| *s > l), "storm not past lively");
    assert!(storm.streak_tilt > lively.streak_tilt);
    assert_eq!((storm.mirror, storm.clarity), (lively.mirror, lively.clarity), "storm's wind should sit at lively");
    let doubled = weather(WeatherInputs { ring_gain: 2.0, ..k });
    for (wind, rain) in [(0.0, 0.0), (3.0, 0.5), (9.0, 1.0)] {
        let (a, b) = (w.mapped(wind, rain).rings, doubled.mapped(wind, rain).rings);
        assert!((b - 2.0 * a).abs() < 1e-6, "ring_gain does not scale the rings: {a} {b}");
    }
}

/// What the GPU gets: the two crossfaded lattice banks together carry exactly the
/// interpolated (and rain-roughened) tilt of each layer, at every wind and rain. Catches a
/// crossfade whose weights do not sum to one or are swapped, and rain roughness that
/// reaches the CPU look but not the banks the shader sums.
#[test]
fn the_crossfaded_banks_carry_the_mapped_tilt_including_rain() {
    let w = weather(inputs());
    let f = frame();
    for wind in [0.0, 0.5, 1.0, 1.7, 2.0, 2.6, 4.0, 5.0, 7.0] {
        for rain in [0.0, 0.4, 1.0] {
            let rows = w.block(&f, wind, rain);
            let want = w.mapped(wind, rain);
            for l in 0..LAYERS {
                let sum: f32 = (0..2).map(|bank| rows[8 + 2 * (bank * LAYERS + l)][2]).sum();
                let expect = if l < 3 { want.ripple_tilt[l] } else { want.streak_tilt };
                assert!((sum - expect).abs() <= 1e-6 + 1e-5 * expect.abs(), "wind {wind} rain {rain} layer {l}: banks {sum}, look {expect}");
            }
        }
    }
}
