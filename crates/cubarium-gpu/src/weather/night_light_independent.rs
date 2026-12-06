//! NIGHT-LIGHT-TESTS: independent checks of `[light] night_direct`, `night_direct_colour` and
//! `night_ambient` (`NightLight`) on the look and on the uniforms the walk reads.
//!
//! Oracles, never the new code's output:
//! - the day: with full daylight the night knobs have nothing to say, so the whole uniform
//!   block (the picture's every input from the look) must be byte for byte the same;
//! - continuity: the light a texel takes is a continuous function of the sun's height, so the
//!   values either side of the horizon (a ten-thousandth of a radian apart) may differ only by
//!   that step times a bounded slope, far under what a missing fade or a branch that sets the
//!   night's level outright would jump by;
//! - a night with no sky light: every light term finite and non-negative, and the ambient
//!   product and the directional term (the walk's `ambientC` and `ambientC * dayK`) at most a
//!   few millionths, so unlit ground with no emitter near it is black;
//! - the knobs are independent: one at zero leaves the other's light as it was.
//!
//! The settings are explicit test inputs or simple relations to `NightLight::default()`;
//! no tuned number is pinned.
use super::*;
use crate::voxel::FrameClock;

fn params(night: NightLight) -> VoxelParams {
    let l = 6f32.sqrt();
    VoxelParams {
        lit: true,
        sun: [-1.0 / l, 2.0 / l, -1.0 / l],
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

fn setting(direct: f32, colour: Option<[f32; 3]>, ambient: f32) -> NightLight {
    NightLight { direct, colour, ambient }
}

/// Today's night, none, and nights well past both ends (a moon as strong as the sun, an
/// ambient as bright as the day's, a coloured moon).
fn settings() -> Vec<NightLight> {
    vec![
        NightLight::default(),
        setting(0.0, None, 0.0),
        setting(0.0, Some([1.0, 0.0, 0.0]), 0.0),
        setting(1.0, Some([0.1, 0.3, 1.0]), 1.0),
        setting(0.05, None, 0.6),
    ]
}

fn uniforms(p: &VoxelParams, l: &Look) -> crate::voxel::VoxelUniforms {
    p.uniforms(0, false, FrameClock::default(), l)
}

/// The day's states: a clear noon, a high morning sun, an overcast afternoon in a storm with
/// rain and fog, all at full daylight.
fn days() -> Vec<Eased> {
    let morning = Eased { day_phase: 0.38, daylight: 1.0, sun_elevation: 35f32.to_radians(), ..Eased::DRY };
    let storm = Eased {
        day_phase: 0.6,
        daylight: 1.0,
        sun_elevation: 50f32.to_radians(),
        cloud_cover: 0.9,
        storm: 1.0,
        rain: [0.0, 0.3, 1.0],
        rain_rate: 2e-4,
        fog: 0.5,
        ..Eased::DRY
    };
    vec![Eased::DRY, morning, storm]
}

/// Requirement 4: by day every input of the picture is the same at any night setting.
#[test]
fn by_day_the_picture_inputs_do_not_depend_on_the_night_light() {
    let base = params(NightLight::default());
    for e in days() {
        let want_look = look(&e, &base);
        let want = uniforms(&base, &want_look);
        for n in settings() {
            let p = params(n);
            let got_look = look(&e, &p);
            assert!(got_look == want_look, "{n:?} at {e:?}: the day's look moved");
            assert!(
                bytemuck::bytes_of(&uniforms(&p, &got_look)) == bytemuck::bytes_of(&want),
                "{n:?} at {e:?}: the day's uniforms moved"
            );
        }
    }
}

/// The light terms a texel's colour is made of, as the walk reads them (world.wgsl
/// `ladderLight` and `litBy`): the ambient product (`ambientC`), the directional term on a
/// ladder and smooth (`ambientC * dayK.x`, `ambientC * dayK.y`), the lean's strength
/// (`sunK.w`) and the lean it adds (`sunLean * sunK.w`); then the look's own lit values (the
/// fog's and the rain's light, the flat tier's tint, the unlit water's level).
fn light_terms(e: &Eased, n: NightLight) -> Vec<(String, f32)> {
    let p = params(n);
    let l = look(e, &p);
    let u = uniforms(&p, &l);
    let mut out = Vec::new();
    for i in 0..3 {
        out.push((format!("ambientC[{i}]"), u.ambient[i]));
        out.push((format!("ambientC*dayK.x[{i}]"), u.ambient[i] * u.day_k[0]));
        out.push((format!("ambientC*dayK.y[{i}]"), u.ambient[i] * u.day_k[1]));
        out.push((format!("sunLean*sunK.w[{i}]"), u.sun_lean[i] * u.sun[3]));
        out.push((format!("fog_colour[{i}]"), l.fog_colour[i]));
        out.push((format!("rain_colour[{i}]"), l.rain_colour[i]));
        out.push((format!("tint[{i}]"), l.tint[i]));
    }
    out.push(("sunK.w".into(), u.sun[3]));
    out.push(("unlit".into(), l.unlit));
    out
}

/// The day clock's daylight at elevation `el` (radians): a smooth rise through the horizon.
fn daylight_at(el: f32) -> f32 {
    smoothstep(-6.0, 6.0, el.to_degrees())
}

/// Requirement 5: no jump as the sun crosses the horizon, at dusk and at dawn, for no sky
/// light at night and for a bright, coloured one. The steepest continuous slope here is the
/// daylight's (smoothstep over -6..6 degrees: 0.125 a degree, about 7.2 a radian at the
/// horizon), times terms of order one; so a step of 2e-5 rad across the horizon moves any of
/// them by well under 1e-3 (about 1.5e-4 at most), while a moon switched on without its fade,
/// or a night ambient set outright under the horizon, jumps by a whole share (0.05 or more).
#[test]
fn the_light_has_no_jump_as_the_sun_crosses_the_horizon() {
    let d = 1e-5f32;
    for n in [setting(0.0, None, 0.0), setting(1.0, Some([0.1, 0.3, 1.0]), 1.0), NightLight::default()] {
        // Dawn (phase about a quarter) and dusk (about three quarters), clear and in rain.
        for (phase, cloud, storm) in [(0.25f32, 0.0f32, 0.0f32), (0.75, 0.0, 0.0), (0.75, 0.6, 1.0)] {
            let at = |el: f32| Eased {
                day_phase: phase,
                daylight: daylight_at(el),
                sun_elevation: el,
                cloud_cover: cloud,
                storm,
                ..Eased::DRY
            };
            let (below, above) = (light_terms(&at(-d), n), light_terms(&at(d), n));
            for ((what, b), (_, a)) in below.iter().zip(&above) {
                assert!(b.is_finite() && a.is_finite(), "{n:?} phase {phase}: {what} not finite");
                assert!(
                    (a - b).abs() <= 1e-3,
                    "{n:?} phase {phase} cloud {cloud}: {what} jumps from {b} under the horizon to {a} over it"
                );
            }
        }
    }
}

/// Night states: deep and clear, a twilight under the horizon, overcast in a storm with rain,
/// fog and a lightning flash.
fn nights() -> Vec<Eased> {
    let deep = Eased { day_phase: 0.0, daylight: 0.0, sun_elevation: -50f32.to_radians(), ..Eased::DRY };
    let twilight = Eased { day_phase: 0.8, daylight: daylight_at(-4f32.to_radians()), sun_elevation: -4f32.to_radians(), ..Eased::DRY };
    let storm = Eased {
        cloud_cover: 1.0,
        storm: 1.0,
        rain: [0.0, 0.0, 1.0],
        rain_rate: 3e-4,
        haze: [0.0, 0.0, 1.0],
        fog: 1.0,
        flash: 0.5,
        bolt: 0.5,
        ..deep
    };
    vec![deep, twilight, storm]
}

/// Requirement 2 (both knobs at 0): nothing is NaN or negative, and with no flash the ambient
/// product and the directional term are next to nothing, so unlit, non-glowing ground is
/// black (8-bit black is under 1/255 in linear light even before the gain).
#[test]
fn a_night_with_no_sky_light_is_finite_non_negative_and_dark() {
    let n = setting(0.0, None, 0.0);
    for e in nights() {
        let p = params(n);
        let l = look(&e, &p);
        let u = uniforms(&p, &l);
        let colours = [
            ("ambient", l.ambient), ("sun_lean", l.sun_lean), ("sky", l.sky), ("sky_horizon", l.sky_horizon),
            ("haze", l.haze), ("cloud_body", l.cloud_body), ("cloud_lit", l.cloud_lit), ("tint", l.tint),
            ("rain_colour", l.rain_colour), ("fog_colour", l.fog_colour), ("flash_colour", l.flash_colour),
        ];
        for (what, c) in colours {
            assert!(c.iter().all(|v| v.is_finite() && *v >= 0.0), "{what} {c:?} at {e:?}");
        }
        for (what, v) in [("ambient_level", l.ambient_level), ("sun_strength", l.sun_strength), ("sun_tint", l.sun_tint), ("unlit", l.unlit)] {
            assert!(v.is_finite() && v >= 0.0, "{what} {v} at {e:?}");
        }
        for (what, v) in [("ambientC", u.ambient), ("dayK", u.day_k), ("sunK", u.sun), ("sunLean", u.sun_lean)] {
            assert!(v.iter().all(|c| c.is_finite()), "{what} {v:?} at {e:?}");
        }
        assert_eq!(l.sun_strength, 0.0, "no directional light at night with night_direct 0, at {e:?}");
        assert_eq!(u.sun[3], 0.0, "no lean toward a light that is not there, at {e:?}");
        if e.flash == 0.0 && e.sun_elevation < -6f32.to_radians() {
            for i in 0..3 {
                assert!(u.ambient[i] <= 1e-5, "the ambient product {:?} at {e:?}", u.ambient);
                assert!(u.ambient[i] * u.day_k[1] <= 1e-5, "the directional term at {e:?}");
            }
        }
    }
}

/// Requirement 2 on the walk's inputs, where no emitter's light is near: the light of a
/// non-glowing texel is the ambient product plus the directional term (`ambientC` and
/// `ambientC * dayK`, each times the texel's own sky, sun and gain), so neither may grow as
/// `night_ambient` or `night_direct` is lowered, in any night weather, a lightning flash
/// included (the flash is the weather's, not the sky light's: it must not be magnified by
/// a dimmer night).
#[test]
fn lowering_a_night_knob_never_raises_a_light_term() {
    let today = NightLight::default();
    let chains = [
        ("night_ambient", [today, NightLight { ambient: today.ambient / 3.0, ..today }, NightLight { ambient: 0.0, ..today }]),
        ("night_direct", [today, NightLight { direct: today.direct / 3.0, ..today }, NightLight { direct: 0.0, ..today }]),
    ];
    let terms = |e: &Eased, n: NightLight| {
        let p = params(n);
        let u = uniforms(&p, &look(e, &p));
        [0, 1, 2].map(|i| [u.ambient[i], u.ambient[i] * u.day_k[0], u.ambient[i] * u.day_k[1]])
    };
    let names = ["ambientC", "ambientC*dayK.x", "ambientC*dayK.y"];
    for e in nights() {
        for (knob, chain) in &chains {
            for w in chain.windows(2) {
                let (hi, lo) = (terms(&e, w[0]), terms(&e, w[1]));
                for i in 0..3 {
                    for k in 0..3 {
                        assert!(
                            lo[i][k] <= hi[i][k] * (1.0 + 1e-5) + 1e-7,
                            "lowering {knob} from {:?} to {:?} raised {}[{i}] from {} to {} at {e:?}",
                            w[0], w[1], names[k], hi[i][k], lo[i][k]
                        );
                    }
                }
            }
        }
    }
}

/// Requirement 6: each knob at zero keeps the other's light. `night_direct = 0` leaves the
/// ambient product exactly as it was; `night_ambient = 0` leaves the directional term the
/// walk adds (`ambientC * dayK`, the light's own strength in the ambient's hue) as it was at
/// today's ambient (the shader's documented contract: "the sun or the moon keeps its own
/// strength"), within float rounding. Flash-free nights: a flash adds to the ambient product
/// and is the monotonicity test's business.
#[test]
fn each_knob_at_zero_keeps_the_others_light() {
    let today = NightLight::default();
    for e in nights().into_iter().filter(|e| e.flash == 0.0) {
        let lit = |n: NightLight| {
            let p = params(n);
            let l = look(&e, &p);
            (l, uniforms(&p, &l))
        };
        let (_, both) = lit(today);
        let (_, no_direct) = lit(NightLight { direct: 0.0, ..today });
        assert_eq!(no_direct.ambient, both.ambient, "night_direct 0 moved the ambient at {e:?}");
        assert!(no_direct.ambient[..3].iter().all(|c| *c > 0.0));

        let (l, no_ambient) = lit(NightLight { ambient: 0.0, ..today });
        assert!(l.sun_strength > 0.0, "night_ambient 0 took the directional light at {e:?}");
        for i in 0..3 {
            for k in 0..2 {
                let (kept, was) = (no_ambient.ambient[i] * no_ambient.day_k[k], both.ambient[i] * both.day_k[k]);
                assert!(was > 0.0);
                assert!(
                    (kept - was).abs() <= 1e-3 * was,
                    "night_ambient 0: the directional term dayK[{k}] channel {i} is {kept}, was {was}, at {e:?}"
                );
            }
        }
        assert_eq!(no_ambient.sun, both.sun, "night_ambient 0 moved the directional light's direction or lean");
    }
}

/// Requirement 1, the commit's claim "no change at today's levels": the new floor on the
/// ambient level (and the uniform's old 1e-3 one) never acts at today's night, whatever the
/// weather, so the level the walk divides by is the level itself.
#[test]
fn todays_night_never_reaches_the_ambient_floor() {
    let p = params(NightLight::default());
    for e in nights() {
        let l = look(&e, &p);
        assert!(l.ambient_level > 1e-3, "today's ambient level {} at {e:?}", l.ambient_level);
        assert_eq!(uniforms(&p, &l).day_k[2], l.ambient_level);
    }
}
