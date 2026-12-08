//! REAL-LIGHT: the mechanism with explicit inputs. Expectations come from the definitions
//! (air mass, Beer-Lambert extinction, the exposure's law, the tone curve's shape), never from
//! the code's output, and no tuned default is pinned.

use super::*;
use crate::voxel::VoxelParams;
use crate::weather::{look, Eased, Look};

fn knobs() -> RealLight {
    RealLight {
        model: LightModel::Real,
        sun_colour: [1.0, 0.6, 0.3],
        air: [0.1, 0.3, 0.6],
        // Round 2's knobs off here: the physics alone (round 1's tests), each tested below.
        balance: 0.0,
        sun: 1.0,
        sky: 0.5,
        sky_scatter: 0.0,
        winter: 0.0,
        winter_span_deg: 20.0,
        winter_sun: [1.0, 0.05, 0.02],
        winter_sky: [0.3, 0.15, 1.0],
        winter_sky_gain: 1.0,
        key: 1.0,
        adapt: 1.0,
        exposure_min: 1e-3,
        exposure_max: 1e3,
        adapt_s: 2.0,
        tone_start: 0.8,
        tone_desaturate: 0.2,
    }
}

fn params(real: RealLight) -> VoxelParams {
    let l = 6f32.sqrt();
    VoxelParams { lit: true, sun: [-1.0 / l, 2.0 / l, -1.0 / l], real, ..crate::voxel::tests::params() }
}

/// A clear sky with the sun `deg` up in the simulation, at the season's `brightness`.
fn sky_at(deg: f32, brightness: f32) -> Eased {
    Eased { day_phase: 0.3, daylight: 1.0, sun_elevation: deg.to_radians(), sun_brightness: brightness, ..Eased::DRY }
}

#[test]
fn one_air_mass_overhead_and_more_the_lower_the_body() {
    assert!((air_mass(1.0) - 1.0).abs() < 2e-3, "overhead: {}", air_mass(1.0));
    // At 30 degrees the path is about twice as long (1 / sin 30), a little less for the
    // curved air.
    let m30 = air_mass(30f32.to_radians().sin());
    assert!((1.9..2.0).contains(&m30), "30 degrees: {m30}");
    let mut last = 0.0;
    for deg in [90.0f32, 60.0, 40.0, 20.0, 10.0, 5.0, 2.0, 0.0] {
        let m = air_mass(deg.to_radians().sin());
        assert!(m > last, "{deg} degrees: {m} after {last}");
        last = m;
    }
    assert!(last < 40.0 && last > 30.0, "the horizon: {last}");
}

#[test]
fn through_no_air_the_colour_is_kept_and_through_air_a_lower_sun_is_redder_and_dimmer() {
    let c = [0.9, 0.7, 0.5];
    assert_eq!(through_air(c, [0.0; 3], 0.2), c);
    let air = [0.1, 0.3, 0.6];
    let mut last: Option<[f32; 3]> = None;
    for deg in [80.0f32, 50.0, 30.0, 15.0, 5.0, 1.0] {
        let t = through_air(c, air, deg.to_radians().sin());
        // Beer-Lambert: each channel keeps exp(-air * m).
        let m = air_mass(deg.to_radians().sin());
        for i in 0..3 {
            assert!((t[i] - c[i] * (-air[i] * m).exp()).abs() < 1e-6);
        }
        if let Some(l) = last {
            assert!(t.iter().zip(&l).all(|(a, b)| a < b), "{deg} degrees: {t:?} not dimmer than {l:?}");
            assert!(t[2] / t[0] < l[2] / l[0] && t[1] / t[0] < l[1] / l[0], "{deg} degrees: {t:?} not redder than {l:?}");
        }
        last = Some(t);
    }
}

#[test]
fn the_looks_sun_reddens_as_it_sinks_and_its_distance_changes_brightness_not_colour() {
    let p = params(knobs());
    let mut last: Option<[f32; 3]> = None;
    for deg in [60.0f32, 40.0, 20.0, 8.0] {
        let l = look(&sky_at(deg, 1.0), &p);
        assert_eq!(l.light_model, LightModel::Real);
        let s = l.real_sun;
        assert!(s[0] > 0.0, "{deg} degrees: no sun {s:?}");
        if let Some(prev) = last {
            assert!(s[2] / s[0] < prev[2] / prev[0] && s[1] / s[0] < prev[1] / prev[0],
                "{deg} degrees: {s:?} is not redder than {prev:?}");
        }
        last = Some(s);
    }
    // The distance season moves the light's brightness only: the same height at two
    // brightnesses gives proportional light, channel by channel.
    let (near, far) = (look(&sky_at(40.0, 1.47), &p).real_sun, look(&sky_at(40.0, 0.66), &p).real_sun);
    for i in 0..3 {
        assert!((near[i] / far[i] - 1.47 / 0.66).abs() < 1e-4, "channel {i}: {near:?} against {far:?}");
    }
}

#[test]
fn with_no_air_the_sun_is_its_own_colour_at_its_strength() {
    let p = params(RealLight { air: [0.0; 3], ..knobs() });
    let l = look(&sky_at(40.0, 1.0), &p);
    let unit = crate::weather::unit(p.real.sun_colour);
    for i in 0..3 {
        assert!((l.real_sun[i] - unit[i] * l.sun_strength).abs() < 1e-5, "{:?} against {unit:?}", l.real_sun);
    }
}

#[test]
fn a_full_adapting_exposure_draws_open_ground_at_the_key() {
    let r = knobs();
    for open in [0.05f32, 0.4, 1.0, 3.0] {
        let e = exposure_target(&RealLight { key: 0.9, ..r }, open);
        assert!((e * open - 0.9).abs() < 1e-5, "open {open}: exposure {e}");
    }
    // None of the way: exposure 1 whatever the light.
    for open in [0.05f32, 3.0] {
        assert_eq!(exposure_target(&RealLight { adapt: 0.0, ..r }, open), 1.0);
    }
    // The range holds it.
    let held = RealLight { exposure_min: 0.5, exposure_max: 2.0, ..r };
    assert_eq!(exposure_target(&held, 100.0), 0.5);
    assert_eq!(exposure_target(&held, 0.01), 2.0);
    assert_eq!(exposure_target(&held, 0.0), 2.0);
}

#[test]
fn the_look_exposes_open_flat_ground_at_the_key_at_any_hour() {
    let p = params(RealLight { key: 1.3, ..knobs() });
    for deg in [70.0f32, 30.0, 10.0] {
        let l = look(&sky_at(deg, 1.0), &p);
        let open: Vec<f32> = (0..3).map(|i| l.real_sky[i] + l.real_sun[i] * l.sun[1].max(0.0)).collect();
        let lum = 0.2126 * open[0] + 0.7152 * open[1] + 0.0722 * open[2];
        let drawn = p.ambient_gain * lum * l.exposure;
        assert!((drawn - 1.3).abs() < 1e-3, "{deg} degrees: open ground drawn at {drawn}");
    }
}

#[test]
fn the_uniform_carries_the_light_times_the_exposure_and_the_switch() {
    for model in [LightModel::Lean, LightModel::Real] {
        let p = params(RealLight { model, ..knobs() });
        let mut l = look(&sky_at(30.0, 1.0), &p);
        l.exposure = 2.5;
        let u = p.uniforms(0, false, Default::default(), &l);
        for i in 0..3 {
            assert!((u.real_sun[i] - 2.5 * l.real_sun[i]).abs() < 1e-6);
            assert!((u.real_sky[i] - 2.5 * l.real_sky[i]).abs() < 1e-6);
        }
        // `realOn()` in the shader: w above 0 only for the real light.
        assert_eq!(u.real_sun[3] > 0.0, model == LightModel::Real, "{model:?}");
    }
}

#[test]
fn the_exposure_eases_by_e_each_time_constant() {
    let e = adapt(4.0, 1.0, 2.0, 2.0);
    assert!((e - (1.0 + 3.0 / std::f32::consts::E)).abs() < 1e-5, "{e}");
    assert_eq!(adapt(4.0, 1.0, 2.0, 0.0), 1.0);
    assert_eq!(adapt(4.0, 1.0, 0.0, 2.0), 4.0);
}

#[test]
fn the_tone_curve_keeps_colours_under_its_start_and_bends_brighter_ones_under_white() {
    let (start, desat) = (0.8, 0.2);
    for c in [[0.0, 0.0, 0.0], [0.1, 0.5, 0.79], [0.8, 0.2, 0.0]] {
        assert_eq!(tone(c, start, desat), c);
    }
    // Continuous at the start, monotonic, below 1 however bright.
    let mut last = 0.0;
    for k in 0..200 {
        let x = 0.8 + k as f32 * 0.05;
        let y = tone([x, 0.5 * x, 0.1 * x], start, desat)[0];
        assert!(y >= last && y < 1.0, "{x} -> {y} after {last}");
        if k == 0 {
            assert!((y - 0.8).abs() < 1e-6);
        }
        last = y;
    }
    // A bright colour keeps its hue order and leans toward white by the desaturation.
    let c = tone([4.0, 2.0, 0.5], start, desat);
    assert!(c[0] > c[1] && c[1] > c[2], "{c:?}");
    let plain = tone([4.0, 2.0, 0.5], start, 0.0);
    assert!((plain[1] / plain[0] - 0.5).abs() < 1e-6, "no desaturation keeps the ratios: {plain:?}");
    assert!(c[2] / c[0] > plain[2] / plain[0], "desaturation leans toward white: {c:?} against {plain:?}");
}

// --- Round 2: the white balance, the sky's scattered light, the winter lever ---

/// The sky at `deg` (the simulation's sun height) on a day whose noon stands `noon_deg` up.
fn season_at(deg: f32, noon_deg: f32) -> Eased {
    Eased { noon_elevation: noon_deg.to_radians(), ..sky_at(deg, 1.0) }
}

fn lum(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

#[test]
fn balanced_to_one_air_mass_an_overhead_sun_keeps_its_colour_and_a_lower_one_reddens() {
    let (c, air) = ([0.9, 0.8, 0.7], [0.1, 0.3, 0.6]);
    let top = seen_through_air(c, air, 1.0, 1.0);
    for i in 0..3 {
        assert!((top[i] - c[i]).abs() < 2e-3 * c[i], "overhead {top:?} against {c:?}");
    }
    // No balance is the air alone.
    assert_eq!(seen_through_air(c, air, 0.3, 0.0), through_air(c, air, 0.3));
    // Balanced or not, the extra air of a lower sun reddens and dims it: at 30 degrees
    // (about 2 air masses) a balance of 1 leaves one air mass's worth.
    let low = seen_through_air(c, air, 0.5, 1.0);
    let m = air_mass(0.5) - 1.0;
    for i in 0..3 {
        assert!((low[i] - c[i] * (-air[i] * m).exp()).abs() < 1e-6, "{low:?}");
    }
    assert!(low[2] / low[0] < c[2] / c[0] && low[1] / low[0] < c[1] / c[0], "{low:?} not redder");
}

#[test]
fn the_winter_amount_follows_the_noon_height_from_the_equinox_to_midwinter() {
    let r = RealLight { winter: 0.8, winter_span_deg: 20.0, ..knobs() };
    let at = |noon: f32| winter_amount(&r, noon.to_radians());
    // The mean noon (the equinox) and every higher noon (summer): nothing.
    for noon in [NOON_ELEVATION_DEG, 80.0, 90.0] {
        assert!(at(noon).abs() < 1e-5, "noon {noon}: {}", at(noon));
    }
    // Halfway down the span: half the lever; the span's foot and lower: the lever.
    assert!((at(NOON_ELEVATION_DEG - 10.0) - 0.4).abs() < 1e-5, "{}", at(NOON_ELEVATION_DEG - 10.0));
    assert!((at(NOON_ELEVATION_DEG - 20.0) - 0.8).abs() < 1e-5);
    assert!((at(NOON_ELEVATION_DEG - 35.0) - 0.8).abs() < 1e-5);
    // Lever 0: nothing at midwinter.
    assert_eq!(winter_amount(&RealLight { winter: 0.0, ..r }, 50f32.to_radians()), 0.0);
}

#[test]
fn at_lever_zero_the_midwinter_sun_and_sky_are_the_physics_alone() {
    // No air: the sun's light is its own colour at its strength, whatever the season.
    let p = params(RealLight { air: [0.0; 3], winter: 0.0, ..knobs() });
    let winter = look(&season_at(40.0, NOON_ELEVATION_DEG - 20.0), &p);
    let unit = crate::weather::unit(p.real.sun_colour);
    for i in 0..3 {
        assert!((winter.real_sun[i] - unit[i] * winter.sun_strength).abs() < 1e-5, "{:?}", winter.real_sun);
    }
    // With air: the same sun height under a midwinter noon and a midsummer one gives the
    // same light and the same sky.
    let p = params(RealLight { winter: 0.0, ..knobs() });
    let (w, s) = (look(&season_at(40.0, NOON_ELEVATION_DEG - 20.0), &p), look(&season_at(40.0, 90.0), &p));
    for i in 0..3 {
        assert!((w.real_sun[i] - s.real_sun[i]).abs() < 1e-6, "{:?} {:?}", w.real_sun, s.real_sun);
        assert!((w.real_sky[i] - s.real_sky[i]).abs() < 1e-6, "{:?} {:?}", w.real_sky, s.real_sky);
    }
}

#[test]
fn at_lever_one_midwinter_light_is_redder_and_the_sky_takes_a_larger_share_than_midsummer() {
    let p = params(RealLight { winter: 1.0, ..knobs() });
    // The same sun height in the simulation, so the same air: only the season differs.
    let winter = look(&season_at(40.0, NOON_ELEVATION_DEG - 20.0), &p);
    let summer = look(&season_at(40.0, 90.0), &p);
    let (w, s) = (winter.real_sun, summer.real_sun);
    assert!(w[1] / w[0] < s[1] / s[0] && w[2] / w[0] < s[2] / s[0], "winter {w:?} not redder than summer {s:?}");
    let share = |l: &Look| lum(l.real_sky) / (lum(l.real_sky) + lum(l.real_sun) * l.sun[1].max(0.0));
    assert!(share(&winter) > share(&summer), "sky share winter {} summer {}", share(&winter), share(&summer));
    // And the sky's light leans to the winter sky's violet: more blue for its red.
    let (ws, ss) = (winter.real_sky, summer.real_sky);
    assert!(ws[2] / ws[0] > ss[2] / ss[0], "winter sky {ws:?} not more violet than {ss:?}");
}

#[test]
fn the_sky_gains_scatter_of_the_light_the_air_takes_from_the_sun() {
    // Hand-worked: the drawn sky times `sky`, plus scatter times what was lost in the drawn
    // sky's hue.
    let r = RealLight { sky: 0.5, sky_scatter: 0.1, ..knobs() };
    let drawn = [0.2, 0.1, 0.4];
    let got = sky_light(&r, drawn, 2.0, 0.0);
    let l = lum(drawn);
    for i in 0..3 {
        let want = drawn[i] * 0.5 + 0.1 * 2.0 * drawn[i] / l;
        assert!((got[i] - want).abs() < 1e-5, "{got:?}");
    }
    // In the look: the lower the sun, the more the scatter adds to the sky's light.
    let with = params(RealLight { sky_scatter: 0.1, ..knobs() });
    let without = params(knobs());
    let gain = |deg: f32| lum(look(&sky_at(deg, 1.0), &with).real_sky) - lum(look(&sky_at(deg, 1.0), &without).real_sky);
    assert!(gain(60.0) > 0.0);
    assert!(gain(5.0) > gain(30.0) && gain(30.0) > gain(60.0), "{} {} {}", gain(5.0), gain(30.0), gain(60.0));
}
