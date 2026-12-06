//! NIGHT-LIGHT: the night's sky light as knobs (`NightLight`), today's night by default.
use super::*;

fn params(night: NightLight) -> VoxelParams {
    VoxelParams {
        lit: true,
        sun: [-1.0, 2.0, -1.0].map(|c| c / 6f32.sqrt()),
        sun_tint: 0.18,
        sky: [0.001, 0.0005, 0.005],
        sky_horizon: [0.009, 0.004, 0.026],
        haze_colour: [0.018, 0.008, 0.095],
        ambient_colour: unit([0.9, 0.95, 1.2]),
        light: [0.054, 0.56, 1.0],
        night,
        ..crate::voxel::tests::params()
    }
}

/// Deep night: the sun 50 degrees under the horizon, no daylight left, clear.
fn midnight() -> Eased {
    Eased {
        day_phase: 0.0,
        daylight: 0.0,
        sun_elevation: -50f32.to_radians(),
        ..Eased::DRY
    }
}

fn night(direct: f32, colour: Option<[f32; 3]>, ambient: f32) -> Look {
    look(&midnight(), &params(NightLight { direct, colour, ambient }))
}

#[test]
fn the_default_is_todays_moon_and_ambient() {
    let d = NightLight::default();
    assert_eq!((d.direct, d.colour, d.ambient), (MOON, None, NIGHT_AMBIENT));
    let l = look(&midnight(), &params(d));
    // Clear deep night: the moon whole, the ambient at its night share.
    assert!((l.sun_strength - MOON).abs() < 1e-6);
    assert!((l.ambient_level - NIGHT_AMBIENT).abs() < 1e-6);
}

#[test]
fn the_directional_light_and_the_ambient_follow_their_knobs() {
    let full = night(0.3, None, 0.34);
    let third = night(0.1, None, 0.34 / 3.0);
    assert!((third.sun_strength - full.sun_strength / 3.0).abs() < 1e-6);
    assert!((third.ambient_level - full.ambient_level / 3.0).abs() < 1e-6);
    // The moon's own lean scales with it: a third of the strength leans less.
    assert!(third.sun_tint < full.sun_tint);
}

#[test]
fn no_sky_light_leaves_no_moon_and_next_to_no_ambient() {
    let l = night(0.0, None, 0.0);
    assert_eq!((l.sun, l.sun_strength, l.sun_tint), ([0.0; 3], 0.0, 0.0));
    assert!(l.ambient_level > 0.0 && l.ambient_level <= AMBIENT_LEVEL_MIN);
}

#[test]
fn the_sky_and_the_stars_do_not_move_with_the_night_light() {
    let (today, dark) = (night(0.3, None, 0.34), night(0.0, None, 0.0));
    assert_eq!((dark.sky, dark.sky_horizon, dark.haze), (today.sky, today.sky_horizon, today.haze));
    assert_eq!((dark.stars, dark.star_bloom, dark.cloud_body), (today.stars, today.star_bloom, today.cloud_body));
}

#[test]
fn the_day_does_not_move_with_the_night_light() {
    let dark = NightLight { direct: 0.0, colour: Some([1.0, 0.0, 0.0]), ambient: 0.0 };
    assert_eq!(noon(&params(dark)), noon(&params(NightLight::default())));
}

#[test]
fn a_colour_tints_the_moon_at_todays_brightness() {
    let violet = crate::palette::srgb_linear(0x966EFF);
    let (today, tinted) = (night(0.3, None, 0.34), night(0.3, Some(violet), 0.34));
    assert_eq!(tinted.sun_strength, today.sun_strength);
    assert!((luma(tinted.sun_lean) - luma(today.sun_lean)).abs() < 1e-5);
    // Its hue is the colour's: the channels in the colour's own ratios.
    let k = tinted.sun_lean[2] / violet[2];
    for i in 0..3 {
        assert!((tinted.sun_lean[i] - violet[i] * k).abs() < 1e-5, "{:?} vs {violet:?}", tinted.sun_lean);
    }
}

#[test]
fn the_moon_still_reaches_the_shader_with_no_ambient() {
    // The walk's sun term is `ambient` times `day_k.y` (the colour already times the level,
    // the share over it): with no ambient it must still be the moon's own term,
    // SMOOTH_SUN times its strength in the ambient's hue.
    let p = params(NightLight { direct: MOON, colour: None, ambient: 0.0 });
    let l = look(&midnight(), &p);
    let u = p.uniforms(0, false, crate::voxel::FrameClock::default(), &l);
    assert!(l.sun_strength > 0.0);
    for i in 0..3 {
        let term = u.ambient[i] * u.day_k[1];
        let want = l.sun_strength * l.ambient[i] / 3.0; // SMOOTH_SUN
        assert!((term - want).abs() <= 1e-4 * want, "channel {i}: {term} vs {want}");
        // And the ambient itself is next to nothing.
        assert!(u.ambient[i] <= AMBIENT_LEVEL_MIN * l.ambient[i] * 1.001);
    }
}

#[test]
fn the_band_leans_to_the_suns_side_through_sunset_whatever_the_moon() {
    // Dusk: the sun just over and just under the horizon. The band's lean is the sun's side
    // either way (no flip to the moon's, which is across the sky), the same with no moon.
    let at = |el: f32, direct: f32| {
        let e = Eased { day_phase: 0.75, daylight: 0.5, sun_elevation: el, ..Eased::DRY };
        look(&e, &params(NightLight { direct, ..NightLight::default() })).sun_side
    };
    let over = at(1e-4, MOON);
    assert!(over.abs() > 0.1, "the sun is to one side at sunset: {over}");
    for direct in [MOON, 0.0] {
        let under = at(-1e-4, direct);
        assert!((under - over).abs() < 1e-3, "night_direct {direct}: {over} over the horizon, {under} under");
    }
}

#[test]
fn a_flash_is_not_in_the_ambient_the_directional_term_reads() {
    // The walk's directional term is `ambient * day_k`: a flash is its own uniform, so a
    // dim night ambient cannot magnify it there.
    let p = params(NightLight { ambient: 0.0, ..NightLight::default() });
    let e = Eased { flash: 1.0, ..midnight() };
    let l = look(&e, &p);
    let u = p.uniforms(0, false, crate::voxel::FrameClock::default(), &l);
    assert!(l.flash_colour[0] > 0.0);
    for i in 0..3 {
        assert_eq!(u.flash_c[i], l.flash_colour[i]);
        assert!(u.ambient[i] <= AMBIENT_LEVEL_MIN * l.ambient[i] * 1.001, "{:?}", u.ambient);
    }
}
