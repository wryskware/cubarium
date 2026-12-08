//! REAL-LIGHT-TESTS: the independent test pass on the real light's pure functions and on the
//! light `look` hands the renderer. Expectations come from the owner's requirements
//! (`design/weather-and-year.md`, "How the season shows by day": "Sunlight becomes real light",
//! "The noon sun is near-white",
//! "Real light is the default, night uncompensated") and from hand-worked cases, never from
//! the code's output:
//! - a lower sun crosses more air: its light is dimmer and redder; distance never changes
//!   its colour;
//! - a sun overhead, white-balanced at one air mass, shows the configured colour itself;
//! - the winter lever is nothing at the mean noon (70 deg) and all summer, full at
//!   `winter_span_deg` under it, and 0 leaves the physics alone;
//! - the exposure stays in its range, adapts by its share, eases a factor e per `adapt_s`;
//! - the tone curve keeps colours under its start and bends brighter ones toward white,
//!   monotone and never above 1.
//!
//! Every knob is set here explicitly ([`knobs`]); no tuned default is assumed.

use super::{
    adapt, air_mass, exposure_target, seen_through_air, sky_light, sun_hue, through_air,
    tone, winter_amount, LightModel, RealLight,
};
use crate::voxel::VoxelParams;
use crate::weather::{look, Eased, Look};

/// Linear-light luminance (Rec. 709 primaries, as sRGB).
fn lum(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// `c` scaled to unit luminance: its hue alone.
fn hue(c: [f32; 3]) -> [f32; 3] {
    let l = lum(c);
    assert!(l > 0.0, "no light to take a hue of: {c:?}");
    c.map(|k| k / l)
}

fn close(a: [f32; 3], b: [f32; 3], rel: f32) -> bool {
    (0..3).all(|i| (a[i] - b[i]).abs() <= rel * a[i].abs().max(b[i].abs()).max(1e-6))
}

/// Explicit knobs: a warm sun, more blue taken out than red, the lever off, the exposure
/// fully adapting in 0.25..4 to a key of 1. Each test changes what it studies.
fn knobs() -> RealLight {
    RealLight {
        model: LightModel::Real,
        sun_colour: [1.0, 0.9, 0.8],
        air: [0.1, 0.3, 0.6],
        balance: 1.0,
        sun: 2.0,
        sky: 0.5,
        sky_scatter: 0.0,
        winter: 0.0,
        winter_span_deg: 20.0,
        winter_sun: [1.0, 0.2, 0.1],
        winter_sky: [0.4, 0.3, 1.0],
        winter_sky_gain: 1.0,
        key: 1.0,
        adapt: 1.0,
        exposure_min: 0.25,
        exposure_max: 4.0,
        adapt_s: 2.0,
        tone_start: 0.75,
        tone_desaturate: 0.2,
    }
}

fn sin_deg(d: f32) -> f32 {
    d.to_radians().sin()
}

#[test]
fn air_mass_is_one_overhead_about_two_at_30_degrees_and_grows_as_the_body_sinks() {
    // Plane-parallel air: 1/sin(el) high up (1 overhead, 2 at 30 deg); the curved air
    // keeps it finite at the horizon, a few tens.
    let overhead = air_mass(1.0);
    assert!((overhead - 1.0).abs() < 0.01, "overhead: {overhead}");
    let thirty = air_mass(0.5);
    assert!((thirty - 2.0).abs() < 0.05, "30 deg: {thirty}");
    let five = air_mass(sin_deg(5.0));
    assert!((9.0..12.0).contains(&five), "5 deg: {five}");
    let horizon = air_mass(0.0);
    assert!(horizon.is_finite() && (25.0..50.0).contains(&horizon), "horizon: {horizon}");
    // More air every degree lower.
    let mut last = air_mass(1.0);
    for d in (0..90).rev() {
        let m = air_mass(sin_deg(d as f32));
        assert!(m > last, "air mass {m} at {d} deg is not more than {last} one degree higher");
        last = m;
    }
    // Under the horizon: taken at the horizon, still finite.
    assert_eq!(air_mass(-0.3), horizon);
}

#[test]
fn the_suns_light_dims_and_reddens_every_degree_it_sinks() {
    let r = knobs();
    for balance in [0.0, 1.0] {
        let at = |d: f32| seen_through_air(r.sun_colour, r.air, sin_deg(d), balance);
        let mut last = at(90.0);
        for d in (1..90).rev() {
            let c = at(d as f32);
            for i in 0..3 {
                assert!(c[i] <= last[i], "balance {balance}: channel {i} brighter at {d} deg: {c:?} vs {last:?}");
            }
            assert!(c[0] / c[2] >= last[0] / last[2], "balance {balance}: bluer at {d} deg");
            // Within a degree or two of overhead a balanced sun crosses no more than the
            // balance's one air mass: unchanged there, strictly dimmer and redder below.
            if d <= 85 {
                assert!(lum(c) < lum(last), "balance {balance}: no dimmer at {d} deg");
                assert!(
                    c[0] / c[2] > last[0] / last[2] && c[0] / c[1] > last[0] / last[1],
                    "balance {balance}: no redder at {d} deg: {c:?} vs {last:?}"
                );
            }
            last = c;
        }
    }
    // Hand-worked: overhead the raw light keeps exp(-air) of each channel (one air mass).
    let t = through_air([1.0; 3], r.air, 1.0);
    assert!(close(t, r.air.map(|a| (-a).exp()), 1e-3), "{t:?}");
}

#[test]
fn an_overhead_sun_balanced_at_one_air_mass_keeps_its_colour_and_only_extra_air_reddens() {
    let r = knobs();
    let c = [0.9, 0.8, 0.6];
    // Overhead: exactly what was configured.
    assert!(close(seen_through_air(c, r.air, 1.0, 1.0), c, 1e-3));
    // No balance: the overhead air's own tint shows (blue lost most).
    let raw = seen_through_air(c, r.air, 1.0, 0.0);
    assert!(raw[2] / raw[0] < 0.7 * c[2] / c[0], "{raw:?}");
    // Lower: the balanced colour is the raw one with one air mass's loss divided back out.
    for d in [60.0, 30.0, 10.0, 2.0] {
        let s = sin_deg(d);
        let raw = through_air(c, r.air, s);
        let want = [0, 1, 2].map(|i| raw[i] / (-r.air[i]).exp());
        let got = seen_through_air(c, r.air, s, 1.0);
        assert!(close(got, want, 2e-3), "{d} deg: {got:?} vs {want:?}");
    }
}

#[test]
fn the_winter_lever_is_nothing_at_the_mean_noon_and_in_summer_and_full_at_midwinter() {
    let mut r = knobs();
    r.winter = 0.6;
    r.winter_span_deg = 20.0;
    let w = |noon_deg: f32| winter_amount(&r, noon_deg.to_radians());
    assert!(w(70.0).abs() < 1e-5, "{}", w(70.0));
    assert_eq!(w(80.0), 0.0);
    assert_eq!(w(90.0), 0.0);
    assert!((w(60.0) - 0.3).abs() < 1e-5, "half way: {}", w(60.0));
    assert!((w(50.0) - 0.6).abs() < 1e-5, "midwinter: {}", w(50.0));
    assert!((w(30.0) - 0.6).abs() < 1e-5, "past midwinter: {}", w(30.0));
    // Lower noons never less winter.
    let mut last = 0.0;
    for d in (10..=90).rev() {
        let now = w(d as f32);
        assert!(now >= last - 1e-6, "{d} deg: {now} < {last}");
        last = now;
    }
    // Lever at 0: nothing at any season.
    r.winter = 0.0;
    for d in [90.0, 70.0, 55.0, 50.0, 20.0] {
        assert_eq!(winter_amount(&r, f32::to_radians(d)), 0.0, "{d} deg");
    }
}

#[test]
fn the_levers_sun_hue_runs_from_the_sun_colour_to_the_winter_colour_at_unit_brightness() {
    let r = knobs();
    assert!(close(sun_hue(&r, 0.0), hue(r.sun_colour), 1e-5));
    assert!(close(sun_hue(&r, 1.0), hue(r.winter_sun), 1e-5));
    let half = sun_hue(&r, 0.5);
    let want = [0, 1, 2].map(|i| 0.5 * (hue(r.sun_colour)[i] + hue(r.winter_sun)[i]));
    assert!(close(half, want, 1e-5), "{half:?}");
    // The lever moves the colour, not the brightness.
    for w in [0.0, 0.25, 0.5, 0.75, 1.0] {
        assert!((lum(sun_hue(&r, w)) - 1.0).abs() < 1e-4, "w {w}");
    }
}

#[test]
fn the_sky_light_is_the_drawn_sky_times_its_strength_and_the_lever_moves_it_to_the_winter_sky() {
    let r = knobs(); // sky 0.5, scatter 0, gain 1
    let drawn = [0.02, 0.05, 0.2];
    let plain = sky_light(&r, drawn, 0.0, 0.0);
    assert!(close(plain, drawn.map(|c| c * 0.5), 1e-5), "{plain:?}");
    // Full lever at midwinter: the winter sky's hue, twice as bright (gain 1).
    let winter = sky_light(&r, drawn, 0.0, 1.0);
    assert!(close(hue(winter), hue(r.winter_sky), 1e-4), "{winter:?}");
    assert!((lum(winter) - 2.0 * lum(plain)).abs() < 1e-5 * lum(plain).max(1.0), "{winter:?}");
    // Scattered sunlight adds to the shade's light.
    let mut s = r;
    s.sky_scatter = 0.1;
    let scattered = sky_light(&s, drawn, 2.0, 0.0);
    assert!((lum(scattered) - (lum(plain) + 0.2)).abs() < 1e-4, "{scattered:?}");
}

#[test]
fn the_exposure_stays_in_its_range_for_any_light() {
    for adapt in [0.0, 0.5, 0.75, 1.0] {
        let r = RealLight { adapt, exposure_min: 0.5, exposure_max: 3.0, key: 1.2, ..knobs() };
        for open in [0.0, -1.0, f32::NAN, 1e-9, 1e-3, 0.1, 1.0, 10.0, 1e6, f32::INFINITY] {
            let e = exposure_target(&r, open);
            assert!(e.is_finite() && (0.5..=3.0).contains(&e), "adapt {adapt} open {open}: {e}");
        }
    }
}

#[test]
fn a_full_adapting_exposure_draws_open_ground_at_the_key_and_none_holds_it_fixed() {
    let r = RealLight { adapt: 1.0, key: 1.0, exposure_min: 0.25, exposure_max: 4.0, ..knobs() };
    for open in [0.3, 0.5, 1.0, 2.0, 3.5] {
        let e = exposure_target(&r, open);
        assert!((e * open - 1.0).abs() < 1e-4, "open {open}: drawn at {}", e * open);
    }
    let fixed = RealLight { adapt: 0.0, ..r };
    let e0 = exposure_target(&fixed, 1.0);
    for open in [1e-3, 0.1, 0.5, 2.0, 50.0] {
        assert_eq!(exposure_target(&fixed, open), e0, "open {open}");
    }
}

#[test]
fn under_a_part_adapting_exposure_darker_light_is_always_drawn_darker() {
    // Night is not compensated: whatever the knobs, less light on open ground never shows
    // brighter once exposed (strictly darker, clamped or not).
    let r = RealLight { adapt: 0.75, key: 1.6, exposure_min: 0.25, exposure_max: 4.0, ..knobs() };
    let mut last = 0.0;
    for k in 0..=70 {
        let open = 1e-4 * 10f32.powf(k as f32 / 10.0); // 1e-4 .. 1e3
        let shown = open * exposure_target(&r, open);
        assert!(shown > last, "open {open}: shown {shown} not above {last}");
        last = shown;
    }
}

#[test]
fn the_exposure_eases_a_factor_e_per_time_constant_and_never_overshoots() {
    let tau = 2.0;
    let (from, to) = (3.0, 1.0);
    let one = adapt(from, to, tau, tau);
    assert!(((one - to) / (from - to) - (-1f32).exp()).abs() < 1e-5, "{one}");
    assert_eq!(adapt(from, to, 0.0, tau), from);
    assert!((adapt(from, to, 100.0 * tau, tau) - to).abs() < 1e-6);
    assert_eq!(adapt(from, to, 0.5, 0.0), to, "no time constant: at once");
    for k in 0..50 {
        let v = adapt(from, to, k as f32 * 0.1, tau);
        assert!((to..=from).contains(&v), "{v} at {} s", k as f32 * 0.1);
        let up = adapt(to, from, k as f32 * 0.1, tau);
        assert!((to..=from).contains(&up), "{up} at {} s rising", k as f32 * 0.1);
    }
    // The frame rate does not matter: 60 frames of 1/60 s land where one 1 s step does.
    let mut e = from;
    for _ in 0..60 {
        e = adapt(e, to, 1.0 / 60.0, tau);
    }
    let once = adapt(from, to, 1.0, tau);
    assert!((e - once).abs() < 1e-4, "{e} vs {once}");
}

#[test]
fn the_tone_curve_keeps_colours_under_its_start() {
    for c in [[0.0; 3], [0.1, 0.5, 0.75], [0.74, 0.2, 0.3], [0.75, 0.75, 0.75]] {
        assert_eq!(tone(c, 0.75, 0.2), c);
    }
    // Continuous at the start: a hair over it is still about itself.
    let c = [0.7501, 0.4, 0.2];
    let t = tone(c, 0.75, 0.2);
    assert!(close(t, c, 1e-3), "{t:?}");
}

#[test]
fn the_tone_curve_is_monotone_below_one_and_never_clips_distinct_brights_together() {
    for desat in [0.0, 0.2, 1.0] {
        for base in [[1.0, 1.0, 1.0], [1.0, 0.4, 0.1], [0.2, 0.3, 1.0]] {
            let mut last = [0.0f32; 3];
            for k in 1..=400 {
                let s = 0.05 * k as f32 * (1.0 + k as f32 / 20.0); // to ~420
                let c = base.map(|b| b * s);
                let t = tone(c, 0.75, desat);
                for i in 0..3 {
                    assert!(t[i].is_finite() && t[i] < 1.0, "desat {desat} {c:?} -> {t:?}");
                    assert!(t[i] >= last[i] - 1e-6, "desat {desat}: channel {i} fell at {c:?}: {t:?} < {last:?}");
                }
                let (pt, pl) = (t[0].max(t[1]).max(t[2]), last[0].max(last[1]).max(last[2]));
                if c[0].max(c[1]).max(c[2]) < 50.0 {
                    assert!(pt > pl, "desat {desat}: {c:?} not brighter than the step before: {t:?}");
                }
                last = t;
            }
        }
        // Far beyond white: still under 1.
        let t = tone([1e6, 2e5, 1e4], 0.75, desat);
        assert!(t.iter().all(|v| v.is_finite() && *v <= 1.0), "{t:?}");
    }
}

#[test]
fn the_tone_curve_bends_a_bright_colour_toward_white_by_its_desaturation_only() {
    let c = [4.0, 1.0, 0.5];
    let sat = |c: [f32; 3]| c[0].min(c[1]).min(c[2]) / c[0].max(c[1]).max(c[2]);
    let plain = tone(c, 0.75, 0.0);
    assert!((sat(plain) - sat(c)).abs() < 1e-5, "no desaturation keeps the hue: {plain:?}");
    let bent = tone(c, 0.75, 0.5);
    assert!(sat(bent) > sat(c) + 0.01, "toward white: {bent:?}");
    assert!(bent[0] > bent[1] && bent[1] > bent[2], "channel order kept: {bent:?}");
}

#[test]
fn real_is_the_default_light_model() {
    assert_eq!(LightModel::default(), LightModel::Real);
    assert_eq!(RealLight::default().model, LightModel::Real);
}

// --- through `look`: what the renderer is handed ----------------------------------------

/// The configured sun straight overhead, so the drawn noon sun stands at 90 degrees.
fn params(real: RealLight) -> VoxelParams {
    VoxelParams { lit: true, sun: [0.0, 1.0, 0.0], real, ..crate::voxel::tests::params() }
}

/// A clear morning with the sun `el_deg` up (sim elevation) in a season of noon `noon_deg`.
fn morning(el_deg: f32, noon_deg: f32) -> Eased {
    Eased {
        day_phase: 0.3,
        daylight: 1.0,
        sun_elevation: el_deg.to_radians(),
        noon_elevation: noon_deg.to_radians(),
        ..Eased::DRY
    }
}

fn seen(e: &Eased, real: RealLight) -> Look {
    look(e, &params(real))
}

#[test]
fn an_overhead_noon_sun_is_handed_to_the_renderer_in_the_configured_colour() {
    // At the year's mean noon, a sun overhead: the configured colour at `sun` brightness,
    // whatever the lever (no winter at the mean noon).
    for winter in [0.0, 1.0] {
        let r = RealLight { winter, ..knobs() };
        let l = seen(&Eased::DRY, r);
        let want = hue(r.sun_colour).map(|c| c * r.sun);
        assert!(close(l.real_sun, want, 2e-3), "lever {winter}: {:?} vs {want:?}", l.real_sun);
    }
}

#[test]
fn a_lower_sun_in_the_look_is_redder_and_dimmer() {
    let r = knobs();
    let mut last: Option<[f32; 3]> = None;
    for d in [65.0, 45.0, 25.0, 12.0, 6.0, 3.0] {
        let s = seen(&morning(d, 70.0), r).real_sun;
        assert!(lum(s) > 0.0, "{d} deg: no sun {s:?}");
        if let Some(p) = last {
            assert!(lum(s) < lum(p), "{d} deg: not dimmer {s:?} vs {p:?}");
            assert!(s[0] / s[2] > p[0] / p[2], "{d} deg: not redder {s:?} vs {p:?}");
        }
        last = Some(s);
    }
}

#[test]
fn the_suns_distance_changes_its_brightness_never_its_colour() {
    let r = knobs();
    let near = seen(&Eased { sun_size: 1.1, sun_brightness: 1.21, ..morning(20.0, 70.0) }, r).real_sun;
    let far = seen(&Eased { sun_size: 0.9, sun_brightness: 0.81, ..morning(20.0, 70.0) }, r).real_sun;
    assert!(lum(far) < lum(near), "{far:?} vs {near:?}");
    assert!(close(hue(far), hue(near), 1e-4), "{far:?} vs {near:?}");
}

#[test]
fn at_midwinter_the_lever_moves_the_suns_colour_toward_the_winter_sun_and_at_zero_does_nothing() {
    // The same morning sun (20 deg) on a mean-noon day and a midwinter day (noon 20 deg
    // under the mean): the same air, so only the colour before the air may differ.
    let mean = morning(20.0, 70.0);
    let mid = morning(20.0, 50.0);
    let off = RealLight { winter: 0.0, ..knobs() };
    let (a, b) = (seen(&mean, off).real_sun, seen(&mid, off).real_sun);
    assert!(close(a, b, 1e-5), "lever 0: the season changed the sun: {a:?} vs {b:?}");
    for lever in [0.5, 1.0] {
        let on = RealLight { winter: lever, ..knobs() };
        let (a, b) = (seen(&mean, on).real_sun, seen(&mid, on).real_sun);
        assert!(close(a, seen(&mean, off).real_sun, 1e-5), "lever {lever}: tint at the mean noon");
        // Channel by channel the air's loss is shared, so the ratio is the hues' ratio.
        let (s, w) = (hue(on.sun_colour), hue(on.winter_sun));
        for i in 0..3 {
            let want = ((1.0 - lever) * s[i] + lever * w[i]) / s[i];
            assert!((b[i] / a[i] - want).abs() < 2e-3 * want, "lever {lever} ch {i}: {} vs {want}", b[i] / a[i]);
        }
    }
}

#[test]
fn the_look_carries_the_light_model_it_was_given() {
    for m in [LightModel::Lean, LightModel::Real] {
        assert_eq!(seen(&Eased::DRY, RealLight { model: m, ..knobs() }).light_model, m);
    }
}
