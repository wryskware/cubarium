use super::*;

fn params() -> VoxelParams {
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
        ..crate::voxel::tests::params()
    }
}

/// The day clock's elevation and daylight at `phase` (daylight 0.67, 70° peak).
fn clock(phase: f32) -> (f32, f32) {
    let (rise, set) = (0.165, 0.835);
    let el = if (rise..set).contains(&phase) {
        (std::f32::consts::PI * (phase - rise) / 0.67).sin()
    } else {
        -(std::f32::consts::PI * (phase - set).rem_euclid(1.0) / 0.33).sin()
    } * 70f32.to_radians();
    (el, smoothstep(-6.0, 6.0, el.to_degrees()))
}

fn at(phase: f32, cloud: f32) -> Eased {
    let (el, dl) = clock(phase);
    Eased {
        day_phase: phase,
        daylight: dl,
        sun_elevation: el,
        cloud_cover: cloud,
        ..Eased::DRY
    }
}

#[test]
fn a_clear_noon_is_todays_picture() {
    let p = params();
    let l = noon(&p);
    assert_eq!(
        (l.sky, l.sky_horizon, l.haze),
        (p.sky, p.sky_horizon, p.haze_colour)
    );
    assert_eq!(
        (l.ambient, l.sun, l.sun_lean),
        (p.ambient_colour, p.sun, p.light)
    );
    assert_eq!(
        (l.ambient_level, l.sun_strength, l.sun_tint),
        (1.0, 1.0, p.sun_tint)
    );
    assert_eq!((l.tint, l.unlit), ([1.0; 3], 1.0));
    assert_eq!((l.stars, l.band, l.cloud_cover), (0.0, 0.0, 0.0));
    assert_eq!(
        (l.rain, l.rings, l.fog, l.flash, l.bolt),
        ([0.0; 3], 0.0, 0.0, 0.0, 0.0)
    );
    assert!(!l.animated());
}

#[test]
fn night_is_darker_starry_and_moonlit() {
    let p = params();
    let (day, night) = (noon(&p), look(&at(0.0, 0.0), &p));
    assert!(night.ambient_level < 0.5 * day.ambient_level);
    assert!(night.stars > 0.99 && night.animated());
    assert!(night.sun_strength > 0.0 && night.sun_strength <= MOON);
    assert!(luma(night.sky) < luma(day.sky) && luma(night.haze) < luma(day.haze));
    assert!(luma(night.tint) < 0.5);
    // The moonlight leans cool: bluer than red.
    assert!(night.sun_lean[2] > night.sun_lean[0]);
}

#[test]
fn the_sun_arcs_through_the_front_hemisphere() {
    let p = params();
    for k in 0..200 {
        let l = look(&at(k as f32 / 200.0, 0.0), &p);
        if l.sun_strength > 0.0 {
            assert!(
                l.sun[2] <= 0.0,
                "phase {}: behind the scene",
                k as f32 / 200.0
            );
            assert!(l.sun[1] > 0.0, "phase {}: lit from under the horizon", k as f32 / 200.0);
        }
    }
    // Morning sun from the left, evening from the right.
    assert!(look(&at(0.2, 0.0), &p).sun[0] < -0.8);
    assert!(look(&at(0.8, 0.0), &p).sun[0] > 0.4);
}

#[test]
fn dawn_is_warm_low_and_banded() {
    let p = params();
    let l = look(&at(0.17, 0.0), &p);
    assert!(l.sun_lean[0] > l.sun_lean[2], "{:?}", l.sun_lean);
    assert!(l.sun_tint > p.sun_tint);
    assert!(l.band > 0.5 * BAND_GAIN);
    assert!(l.sun_strength < 1.0);
    // Overcast hides the band and the sun.
    let grey = look(&at(0.17, 1.0), &p);
    assert!(grey.band < 0.5 * l.band && grey.sun_strength < 0.5 * l.sun_strength);
}

#[test]
fn easing_moves_every_frame_and_never_jumps() {
    let mut e = WeatherEase::default();
    let first = e.advance(&Weather::CLEAR_NOON, 0.0, 256, 0.0);
    assert_eq!(first.cloud_cover, 0.0);
    let overcast = Weather {
        cloud_cover: 1.0,
        ..Weather::CLEAR_NOON
    };
    let mut last = 0.0;
    for _ in 0..60 * 60 {
        let c = e.advance(&overcast, 1.0 / 60.0, 256, 0.0).cloud_cover;
        assert!(c > last && c - last < 0.01);
        last = c;
    }
    assert!(last > 0.99);
}

#[test]
fn the_phase_eases_the_short_way_round() {
    let mut e = WeatherEase::default();
    e.advance(
        &Weather {
            day_phase: 0.99,
            ..Weather::CLEAR_NOON
        },
        0.0,
        256,
        0.0,
    );
    let p = e
        .advance(
            &Weather {
                day_phase: 0.01,
                ..Weather::CLEAR_NOON
            },
            0.1,
            256,
            0.0,
        )
        .day_phase;
    assert!(!(0.02..0.99).contains(&p), "went the long way: {p}");
}

#[test]
fn clouds_drift_round_the_ring() {
    let mut e = WeatherEase::default();
    e.advance(&Weather::CLEAR_NOON, 0.0, 10, 0.0);
    let d = (0..100)
        .map(|_| e.advance(&Weather::CLEAR_NOON, 1.0, 10, 0.0).drift)
        .fold(0.0, f32::max);
    assert!(d < 10.0 && d > 0.0);
}

/// The day sky (checkpoint 1b) is whole at noon, absent at night and on the horizon (so
/// the dawn and dusk band are checkpoint 1's), and comes in without a jump.
#[test]
fn the_day_sky_leaves_twilight_and_night_alone() {
    let p = params();
    assert_eq!(noon(&p).day, 1.0);
    assert_eq!(look(&at(0.0, 0.0), &p).day, 0.0);
    assert_eq!(look(&at(0.165, 0.0), &p).day, 0.0);
    let mut last = 0.0f32;
    for i in 0..=1000 {
        let d = look(&at(0.1 + 0.4 * i as f32 / 1000.0, 0.0), &p).day;
        assert!(
            (d - last).abs() < 0.02,
            "day sky jumps at step {i}: {last} -> {d}"
        );
        last = d;
    }
}

/// A strike: dark before it, a fast attack to a calm peak, gone within about 300 ms of
/// each stroke, one or two re-strokes, and never more than three flashes in a second.
#[test]
fn a_strike_flashes_fast_decays_smoothly_and_stays_calm() {
    for seed in [0u32, 1, 0xDEAD_BEEF, 0x1234_5677] {
        assert_eq!(strike_light(-0.01, seed), (0.0, 0.0));
        let (peak, _) = strike_light(STROKE_ATTACK_S, seed);
        assert!(peak > 0.9 && peak <= 1.0, "peak {peak}");
        let (tail, _) = strike_light(STROKE_ATTACK_S + 0.3, seed);
        assert!(
            tail < 0.05,
            "seed {seed:x}: {tail} left 300 ms after the stroke"
        );
        // Count the flashes: rises of the fill by more than a tenth.
        let (mut flashes, mut low, mut rising) = (0, 1.0f32, false);
        let mut last = 0.0f32;
        for k in 0..=4000 {
            let (f, _) = strike_light(k as f64 * 0.001, seed);
            if f < last && rising {
                rising = false;
                low = f;
            }
            if f > low + 0.1 && !rising {
                rising = true;
                flashes += 1;
            }
            low = low.min(f);
            last = f;
        }
        assert!(
            (2..=3).contains(&flashes),
            "seed {seed:x}: {flashes} flashes"
        );
        assert_eq!(strike_light(4.0, seed), (0.0, 0.0));
    }
}

/// Rain comes in and goes out over seconds, a change of mode cross-fades, and nothing jumps
/// between two frames.
#[test]
fn rain_fades_in_and_out_and_modes_cross_fade() {
    let mut e = WeatherEase::default();
    e.advance(&Weather::CLEAR_NOON, 0.0, 256, 0.0);
    let shower = Weather {
        rain: Rain::Shower,
        rain_m_per_s: R0,
        ..Weather::CLEAR_NOON
    };
    let pour = Weather {
        rain: Rain::Downpour,
        rain_m_per_s: 2.5 * R0,
        ..Weather::CLEAR_NOON
    };
    let mut last = [0.0f32; 3];
    let mut half = None;
    for k in 1..=60 * 30 {
        let w = if k < 60 * 15 { &shower } else { &pour };
        let r = e.advance(w, 1.0 / 60.0, 256, 0.0).rain;
        for i in 0..3 {
            assert!(
                (r[i] - last[i]).abs() < 0.02,
                "frame {k}: {last:?} -> {r:?}"
            );
        }
        if half.is_none() && r[1] > 0.5 {
            half = Some(k);
        }
        last = r;
    }
    let half = half.expect("the shower came in") as f32 / 60.0;
    assert!((0.5..5.0).contains(&half), "half in after {half} s");
    assert!(last[1] < 0.01 && last[2] > 0.99, "{last:?}");
}

/// The rings on open water follow the rain rate: none when it is dry, sparser in a
/// drizzle than in a shower, denser again in a downpour, and never past full.
#[test]
fn ring_density_follows_the_rain_rate() {
    let p = params();
    let rings = |rate: f32| {
        look(
            &Eased {
                rain_rate: rate * R0,
                ..Eased::DRY
            },
            &p,
        )
        .rings
    };
    assert_eq!(rings(0.0), 0.0);
    assert!(0.0 < rings(0.1) && rings(0.1) < rings(1.0));
    assert!(rings(1.0) < rings(2.5) && rings(2.5) <= 1.0);
}

/// Fog glows in the sun's colour: at dawn it leans warm, at noon it does not.
#[test]
fn dawn_fog_glows_warm() {
    let p = params();
    let fog = |phase: f32| {
        look(
            &Eased {
                fog: 1.0,
                ..at(phase, 0.0)
            },
            &p,
        )
    };
    let dawn = fog(0.2);
    assert!(dawn.fog > 0.0 && dawn.animated());
    let warmth = |c: [f32; 3]| c[0] / c[2];
    assert!(warmth(dawn.fog_light()) > warmth(fog(0.5).fog_light()));
}

#[test]
fn each_fog_motion_has_its_own_code_and_a_bounded_uniform() {
    let codes: Vec<f32> = [
        FogMode::Fixed,
        FogMode::Breathing,
        FogMode::Flowing,
        FogMode::Deep,
    ]
    .iter()
    .map(|m| m.code())
    .collect();
    for (i, a) in codes.iter().enumerate() {
        assert!(codes[i + 1..].iter().all(|b| b != a), "{codes:?}");
    }
    let wild = FogMotion {
        mode: FogMode::Deep,
        breath: 3.0,
        breath_s: 0.0,
        flow: -1.0,
    };
    let [mode, breath, period, flow] = wild.uniform();
    assert_eq!(mode, FogMode::Deep.code());
    assert!((0.0..=1.0).contains(&breath) && period >= 1.0 && flow >= 0.0);
}

/// The rain's haze follows the mode by its own slower ease: it gathers and thins a little
/// every frame, lags the streaks both ways, and lingers after they stop.
#[test]
fn the_rain_haze_gathers_and_thins_slower_than_the_streaks() {
    let mut e = WeatherEase::default();
    e.advance(&Weather::CLEAR_NOON, 0.0, 256, 0.0);
    let drizzle = Weather {
        rain: Rain::Drizzle,
        rain_m_per_s: 0.1 * R0,
        ..Weather::CLEAR_NOON
    };
    let mut last = 0.0f32;
    for k in 1..=60 * 30 {
        let w = if k <= 60 * 5 {
            &drizzle
        } else {
            &Weather::CLEAR_NOON
        };
        let s = e.advance(w, 1.0 / 60.0, 256, 0.0);
        assert!(
            (s.haze[0] - last).abs() < 0.01,
            "frame {k}: {last} -> {}",
            s.haze[0]
        );
        if k == 60 * 5 {
            assert!(s.haze[0] < s.rain[0], "the haze lags the streaks in: {s:?}");
        }
        if k == 60 * 30 {
            assert!(
                s.rain[0] == 0.0 && s.haze[0] > 0.0,
                "the haze outlasts the streaks: {s:?}"
            );
        }
        last = s.haze[0];
    }
}

/// YEAR-SUN: `e` at `phase` under a season of noon height `noon_deg` (the day clock's own is
/// 70°), sun size `size` and light `brightness`; the elevation scaled from today's day to the
/// season's noon as the simulation's sine does.
fn season(phase: f32, noon_deg: f32, size: f32, brightness: f32) -> Eased {
    let e = at(phase, 0.0);
    Eased {
        sun_elevation: e.sun_elevation * noon_deg / NOON_ELEVATION_DEG,
        noon_elevation: noon_deg.to_radians(),
        sun_size: size,
        sun_brightness: brightness,
        ..e
    }
}

#[test]
fn todays_season_draws_todays_sun_and_no_disc_without_its_gain() {
    let p = params();
    let today = look(&at(0.4, 0.0), &p);
    let same = look(&season(0.4, NOON_ELEVATION_DEG, 1.0, 1.0), &p);
    assert_eq!(today, same);
    assert_eq!((same.sun_disc, same.sun_disc_light), ([0.0; 4], 0.0));
    // A clear noon keeps the configured sun itself.
    assert_eq!(look(&season(0.5, NOON_ELEVATION_DEG, 1.0, 1.0), &p).sun, p.sun);
}

#[test]
fn the_tilt_season_raises_and_lowers_the_drawn_noon_sun() {
    let p = params();
    let height = |noon: f32| look(&season(0.5, noon, 1.0, 1.0), &p).sun[1];
    let today = height(NOON_ELEVATION_DEG);
    assert!(height(85.0) > today + 0.05, "summer {} today {today}", height(85.0));
    assert!(height(50.0) < today - 0.05, "winter {} today {today}", height(50.0));
    // Never past straight up.
    assert!(height(90.0) <= SUN_TOP_DEG.to_radians().sin() + 1e-5);
}

#[test]
fn the_distance_season_sizes_the_disc_and_scales_the_light() {
    let p = VoxelParams { sun_disc: 1.0, ..params() };
    let (mid, near, far) = (look(&season(0.4, 70.0, 1.0, 1.0), &p), look(&season(0.4, 70.0, 1.2, 1.4), &p),
        look(&season(0.4, 70.0, 0.8, 0.6), &p));
    assert!((near.sun_disc[3] / mid.sun_disc[3] - 1.2).abs() < 1e-5 && (far.sun_disc[3] / mid.sun_disc[3] - 0.8).abs() < 1e-5);
    assert!((near.sun_strength / mid.sun_strength - 1.4).abs() < 1e-5 && (far.sun_strength / mid.sun_strength - 0.6).abs() < 1e-5);
    assert!((near.sun_disc_light / mid.sun_disc_light - 1.4).abs() < 1e-5);
    // The disc points where the light comes from while the sun is above the shadow floor.
    let d = mid.sun_disc;
    let dot = d[0] * mid.sun[0] + d[1] * mid.sun[1] + d[2] * mid.sun[2];
    assert!(dot > 0.999, "{dot}");
    // It sets on the horizon: still drawn while its centre is under the horizon but its top edge
    // is not, none once wholly below it, and none at night. By hand: at phase 0.837 the clock's
    // sun is 70° x sin(pi x 0.002 / 0.33) = 1.33° under, drawn at 1.33° x 54.7/70 = 1.04° under,
    // inside the 2° radius; at 0.84 it is 3.33° under, drawn 2.60° under: wholly below.
    let setting = look(&season(0.837, 70.0, 1.0, 1.0), &p).sun_disc;
    assert!(setting[3] > 0.0 && setting[1] < 0.0 && setting[1] > -setting[3].sin(), "{setting:?}");
    assert_eq!(look(&season(0.84, 70.0, 1.0, 1.0), &p).sun_disc, [0.0; 4]);
    assert_eq!(look(&season(0.0, 70.0, 1.0, 1.0), &p).sun_disc, [0.0; 4]);
}

/// The independent test pass (YEAR-SUN-TESTS).
#[path = "year_indep_tests.rs"]
mod year_indep;

/// DUSK-SHADOWS: `look` with the sun at `deg` degrees of the simulation's height on the
/// setting side (the phase found on the test clock), the disc drawn.
fn setting(deg: f32) -> Look {
    let p = VoxelParams { sun_disc: 1.0, ..params() };
    let phase = (0..=20_000)
        .map(|k| 0.5 + 0.335 * k as f32 / 20_000.0)
        .find(|&ph| clock(ph).0.to_degrees() <= deg)
        .unwrap();
    look(&at(phase, 0.0), &p)
}

#[test]
fn the_light_comes_from_the_drawn_sun_whenever_it_lights_anything() {
    // Every lit moment of the day the light's direction is the disc's: no floor, no hold,
    // so the shadows stand where the sun in the sky casts them.
    let p = VoxelParams { sun_disc: 1.0, ..params() };
    let mut lit = 0;
    for k in 0..4000 {
        let l = look(&at(k as f32 / 4000.0, 0.0), &p);
        if l.sun_strength > 0.0 && l.sun_height > 0.0 {
            lit += 1;
            for i in 0..3 {
                assert!((l.sun[i] - l.sun_disc[i]).abs() < 1e-4,
                    "phase {}: light toward {:?}, the disc toward {:?}", k as f32 / 4000.0, l.sun, l.sun_disc);
            }
        }
    }
    assert!(lit > 1000, "only {lit} lit moments");
}

#[test]
fn setting_sun_shadows_lengthen_to_the_horizon_and_fade_with_its_light() {
    // Down the last 20° in hundredths of a degree: while the sun lights anything, every step
    // lowers the light (longer shadows) and never brightens it; at the horizon it is gone.
    let mut last: Option<Look> = None;
    let mut lit_under_12 = 0;
    for k in (0..=2000).rev() {
        let deg = k as f32 * 0.01;
        let l = setting(deg);
        if let Some(prev) = &last
            && l.sun_strength > 0.0
        {
            assert!(l.sun[1] < prev.sun[1], "{deg}°: the light rose or held ({} after {})", l.sun[1], prev.sun[1]);
            assert!(l.sun_strength <= prev.sun_strength, "{deg}°: the light brightened");
            if deg < 12.0 {
                lit_under_12 += 1;
            }
        }
        if l.sun_strength == 0.0 {
            assert_eq!(l.sun, [0.0; 3], "{deg}°: a light of no strength keeps a direction");
            assert_eq!(l.sun_tint, 0.0, "{deg}°: a light of no strength still tints");
        }
        last = Some(l);
    }
    // Lit, and moving, through the whole last 12° (the old floor held it still there).
    assert!(lit_under_12 > 1100, "lit for {lit_under_12} steps under 12°");
    // A quarter of a degree up the light is next to nothing but still comes from that low sun.
    let tail = setting(0.25);
    assert!(tail.sun_strength > 0.0 && tail.sun_strength < 0.01 && tail.sun[1] < 0.25f32.to_radians().sin());
    // On the horizon the sun's light is gone (the moon, rising opposite, not yet anything).
    assert!(setting(0.0).sun_strength < 1e-6);
}

#[test]
fn the_rising_moon_lights_from_its_own_height() {
    // After sunset the moon rises opposite: while it lights anything its light stands at the
    // moon's own drawn height (the sun's depth under the horizon, on the drawn path's scale).
    let p = params();
    let noon_el = (2.0 / 6f32.sqrt()).asin();
    let mut low = 0;
    for k in 0..2000 {
        let phase = (0.835 + 0.33 * k as f32 / 2000.0).rem_euclid(1.0);
        let e = at(phase, 0.0);
        let l = look(&e, &p);
        if e.sun_elevation < 0.0 && l.sun_strength > 0.0 {
            let moon = (-e.sun_elevation * noon_el / NOON_ELEVATION_DEG.to_radians()).min(noon_el);
            assert!((l.sun[1] - moon.sin()).abs() < 1e-4, "phase {phase}: moonlight from {} for a moon at {}", l.sun[1], moon.sin());
            if moon.to_degrees() < 12.0 {
                low += 1;
            }
        }
    }
    assert!(low > 50, "the moon lit only {low} moments under 12°");
}
