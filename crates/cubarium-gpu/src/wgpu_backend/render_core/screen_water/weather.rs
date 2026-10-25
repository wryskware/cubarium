//! WATER-V2B: continuous weather mapping and presentation-time input easing. No GPU needed.
use super::{Breeze, LAYERS, ROWS, ScreenFrame, ScreenWater};
use serde::{Deserialize, Serialize};
use std::time::Instant;

/// `[water.weather]`; defaults and registry live in `cubarium_voxel::registry`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WeatherInputs {
    /// Calm breeze strength, dry packet peaks.
    pub wind_calm: f32,
    /// Lake breeze strength, dry packet peaks.
    pub wind_lake: f32,
    /// Lively breeze strength, dry packet peaks.
    pub wind_lively: f32,
    /// Multiplier on sustained weather wind plus the plants' packet/flutter strength.
    pub wind_gain: f32,
    /// Exponential wind response time, seconds between frames as viewed.
    pub wind_ease_s: f32,
    /// Exponential falling rain response time, seconds between frames as viewed.
    pub rain_ease_s: f32,
    /// Additional slope per unit falling rain (the rain rings' 0..1 density).
    pub rain_roughness: f32,
    /// Multiplier on today's rain-ring strength; density still follows falling rain.
    pub ring_gain: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WeatherWater {
    pub inputs: WeatherInputs,
    pub presets: [ScreenWater; 3],
}

impl WeatherWater {
    /// Clamped piecewise smoothstep. The middle anchor is exactly lake.
    pub fn position(&self, wind: f32) -> f32 {
        let k = self.inputs;
        let smooth = |x: f32| {
            let t = x.clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        };
        if wind <= k.wind_lake {
            smooth((wind - k.wind_calm) / (k.wind_lake - k.wind_calm))
        } else {
            1.0 + smooth((wind - k.wind_lake) / (k.wind_lively - k.wind_lake))
        }
    }

    fn segment(&self, wind: f32) -> (usize, f32) {
        let p = self.position(wind);
        if p <= 1.0 { (0, p) } else { (1, p - 1.0) }
    }

    /// Every continuous preset knob is interpolated; rain can only increase slopes.
    pub fn mapped(&self, wind: f32, rain: f32) -> ScreenWater {
        let (i, t) = self.segment(wind);
        let mut w = self.presets[i].mix(self.presets[i + 1], t);
        let gain = 1.0 + self.inputs.rain_roughness * rain.clamp(0.0, 1.0);
        w.ripple_tilt = w.ripple_tilt.map(|v| v * gain);
        w.streak_tilt *= gain;
        w.rings *= self.inputs.ring_gain;
        w
    }

    pub(crate) fn block(&self, frame: &ScreenFrame, wind: f32, rain: f32) -> [[f32; 4]; ROWS] {
        let (i, t) = self.segment(wind);
        let mut rows = self.mapped(wind, rain).block(frame);
        let gain = 1.0 + self.inputs.rain_roughness * rain.clamp(0.0, 1.0);
        // Crossfade stable periodic lattices. Interpolating wavelengths or velocities
        // would round cell counts and rephase old clock offsets, making waves pop.
        for (bank, weight) in [1.0 - t, t].into_iter().enumerate() {
            let preset = self.presets[i + bank].block(frame);
            for l in 0..LAYERS {
                let src = 7 + 2 * l;
                let dst = 7 + 2 * (bank * LAYERS + l);
                rows[dst] = preset[src];
                rows[dst + 1] = preset[src + 1];
                rows[dst + 1][2] *= weight * gain;
            }
        }
        rows
    }
}

/// Hosts supply elapsed wall time; captures supply video frame time. Standalone
/// callers that supply neither retain a wall-clock fallback.
pub(crate) struct PresentationClock {
    epoch: Instant,
    pub seconds: Option<f64>,
}

impl Default for PresentationClock {
    fn default() -> Self {
        Self {
            epoch: Instant::now(),
            seconds: None,
        }
    }
}

impl PresentationClock {
    pub fn seconds(&self) -> f64 {
        self.seconds
            .unwrap_or_else(|| self.epoch.elapsed().as_secs_f64())
    }
}

/// Independent of render history: resetting antialiasing must not reset the weather.
#[derive(Default)]
pub(crate) struct WeatherState {
    last: Option<f64>,
    wind: f32,
    rain: f32,
}

impl WeatherState {
    /// Sample weather on the simulation clock, but ease it on the presentation clock.
    pub(crate) fn frame(
        &mut self,
        k: WeatherInputs,
        frame: &ScreenFrame,
        ring: f64,
        wind_override: Option<f32>,
        rain: f32,
        presentation_seconds: f64,
    ) -> (f32, f32) {
        let wind = wind_override.unwrap_or_else(|| {
            wind_level(frame.breeze, frame.rain)
                + wind(frame.breeze, ring, frame.seconds, frame.rain)
        });
        self.advance(k, presentation_seconds, wind, rain)
    }

    pub(crate) fn advance(
        &mut self,
        k: WeatherInputs,
        seconds: f64,
        wind: f32,
        rain: f32,
    ) -> (f32, f32) {
        let rain = rain.clamp(0.0, 1.0);
        let wind = wind.max(0.0) * k.wind_gain;
        if let Some(last) = self.last {
            let dt = (seconds - last).max(0.0) as f32;
            let ease = |old: f32, target: f32, tau: f32| {
                if dt == 0.0 {
                    old
                } else if tau <= 0.0 {
                    target
                } else {
                    old + (target - old) * -(-dt / tau).exp_m1()
                }
            };
            self.wind = ease(self.wind, wind, k.wind_ease_s);
            self.rain = ease(self.rain, rain, k.rain_ease_s);
        } else {
            self.wind = wind;
            self.rain = rain;
        }
        self.last = Some(seconds);
        (self.wind, self.rain)
    }
}

/// Breeze has no sustained level. Use each wet weather's full dry-peak-relative
/// strength (1 + its Breeze gain), weighted by its shower/downpour share. Drizzle
/// and dry weather add no sustained wind; the traveling gust still adds on top.
fn wind_level(breeze: Breeze, rain: [f32; 3]) -> f32 {
    (f64::from(rain[1]) * (1.0 + breeze.shower_gain).max(0.0)
        + f64::from(rain[2]) * (1.0 + breeze.storm_gain).max(0.0)) as f32
}

/// Sample the same traveling packet, peak variation, flutter and rain gains as plants,
/// at the camera's focus on the ring. The shader keeps the per-pixel gust as well.
pub(crate) fn wind(breeze: Breeze, ring: f64, seconds: f64, rain: [f32; 3]) -> f32 {
    breeze.strength(ring, seconds, rain) as f32
}

/// WATER-V2B independent tests (wv2b-tests).
#[cfg(test)]
#[path = "weather_indep_tests.rs"]
mod indep_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn weather() -> WeatherWater {
        WeatherWater {
            inputs: WeatherInputs {
                wind_calm: 0.0,
                wind_lake: 2.0,
                wind_lively: 5.0,
                wind_gain: 1.0,
                wind_ease_s: 2.0,
                rain_ease_s: 3.0,
                rain_roughness: 0.5,
                ring_gain: 1.0,
            },
            presets: [
                ScreenWater::calm(),
                ScreenWater::lake(),
                ScreenWater::lively(),
            ],
        }
    }

    #[test]
    fn anchors_and_clamps_equal_the_presets() {
        let w = weather();
        for (wind, i) in [(-10.0, 0), (0.0, 0), (2.0, 1), (5.0, 2), (100.0, 2)] {
            assert_eq!(w.mapped(wind, 0.0), w.presets[i]);
        }
        assert_eq!(w.mapped(3.0, -10.0), w.mapped(3.0, 0.0));
        assert_eq!(w.mapped(3.0, 10.0), w.mapped(3.0, 1.0));
    }

    #[test]
    fn wind_scale_and_roughness_are_monotone() {
        let w = weather();
        let mut prev = w.mapped(-1.0, 0.0);
        let mut pos = 0.0;
        for i in 0..=700 {
            let wind = i as f32 / 100.0 - 1.0;
            let now = w.mapped(wind, 0.0);
            assert!(w.position(wind) >= pos);
            for l in 0..3 {
                assert!(now.ripple_tilt[l] >= prev.ripple_tilt[l]);
            }
            assert!(now.streak_tilt >= prev.streak_tilt);
            pos = w.position(wind);
            prev = now;
        }
    }

    #[test]
    fn rain_only_adds_roughness() {
        let w = weather();
        for wind in [0.0, 1.0, 2.0, 4.0, 5.0, 9.0] {
            let dry = w.mapped(wind, 0.0);
            let mut prev = dry;
            for rain in [0.0, 0.1, 0.5, 1.0] {
                let wet = w.mapped(wind, rain);
                for l in 0..3 {
                    assert!(wet.ripple_tilt[l] >= prev.ripple_tilt[l]);
                }
                assert!(wet.streak_tilt >= prev.streak_tilt);
                assert_eq!(wet.mirror, dry.mirror);
                assert_eq!(wet.clarity, dry.clarity);
                prev = wet;
            }
        }
    }

    #[test]
    fn mapping_is_continuous_at_anchors() {
        let w = weather();
        for at in [0.0, 2.0, 5.0] {
            let a = w.mapped(at - 1e-4, 0.7).block(&frame());
            let b = w.mapped(at + 1e-4, 0.7).block(&frame());
            // The scalar knobs (first seven rows) have no lattice quantisation.
            for (a, b) in a[..7].iter().flatten().zip(b[..7].iter().flatten()) {
                assert!((a - b).abs() < 1e-3, "{at}: {a} {b}");
            }
        }
    }

    fn frame() -> ScreenFrame {
        ScreenFrame {
            seconds: 1234.5,
            breeze: Breeze::default(),
            rain: [0.0; 3],
            world: [512, 512],
            wrap_z: true,
        }
    }

    #[test]
    fn crossfade_keeps_each_lattice_and_its_phase() {
        let w = weather();
        let f = frame();
        let a = w.block(&f, 0.5, 0.0);
        let b = w.block(&f, 1.5, 0.0);
        for l in 0..2 * LAYERS {
            let i = 7 + 2 * l;
            assert_eq!(a[i], b[i], "lattice or phase changed");
            assert_eq!(a[i + 1][..2], b[i + 1][..2]);
        }
        // At lake the active bank switches slots, but keeps the same phase and noise seed.
        let left = w.block(&f, 2.0 - 1e-3, 0.0);
        let right = w.block(&f, 2.0 + 1e-3, 0.0);
        for l in 0..LAYERS {
            let (a, b) = (7 + 2 * (LAYERS + l), 7 + 2 * l);
            assert_eq!(left[a], right[b]);
            for c in 0..4 {
                assert!((left[a + 1][c] - right[b + 1][c]).abs() < 1e-5);
            }
        }
    }

    #[test]
    fn frame_clock_easing_is_smooth_and_partition_independent() {
        let k = weather().inputs;
        let mut a = WeatherState::default();
        let mut b = WeatherState::default();
        a.advance(k, 0.0, 0.0, 0.0);
        b.advance(k, 0.0, 0.0, 0.0);
        assert_eq!(a.advance(k, 0.0, 5.0, 1.0), (0.0, 0.0));
        let once = a.advance(k, 1.0, 5.0, 1.0);
        let first = b.advance(k, 0.5, 5.0, 1.0);
        let twice = b.advance(k, 1.0, 5.0, 1.0);
        assert!(first.0 > 0.0 && first.0 < once.0 && once.0 < 5.0);
        assert!(first.1 > 0.0 && first.1 < once.1 && once.1 < 1.0);
        assert!((once.0 - twice.0).abs() < 1e-6 && (once.1 - twice.1).abs() < 1e-6);
    }

    #[test]
    fn storm_stays_at_or_past_lively_through_a_whole_breeze_period() {
        let w = WeatherWater {
            inputs: WeatherInputs {
                wind_lively: 2.0,
                wind_lake: 1.0,
                ..weather().inputs
            },
            ..weather()
        };
        let mut f = frame();
        f.breeze = Breeze {
            period_s: 30.0,
            rise_s: 5.0,
            hold_s: 8.0,
            fall_s: 5.0,
            storm_gain: 2.0,
            ..Breeze::default()
        };
        f.rain = [0.0, 0.0, 1.0];
        let mut storm = WeatherState::default();
        let mut gust_seen = false;
        let mut rest_seen = false;
        for i in 0..=120 {
            let t = f.breeze.period_s * f64::from(i) / 120.0;
            f.seconds = t;
            let gust = wind(f.breeze, 0.0, t, f.rain);
            gust_seen |= gust > 0.0;
            rest_seen |= gust == 0.0;
            let (ew, er) = storm.frame(w.inputs, &f, 0.0, None, 1.0, t);
            assert_eq!(w.position(ew), 2.0, "storm became calmer at {t}s");
            let wet = w.mapped(ew, er);
            assert!(
                wet.ripple_tilt
                    .iter()
                    .zip(w.presets[2].ripple_tilt)
                    .all(|(a, b)| *a > b)
            );
            assert!(wet.streak_tilt > w.presets[2].streak_tilt);
            if gust == 0.0 {
                let mut dry = WeatherState::default();
                let dry_frame = ScreenFrame {
                    rain: [0.0; 3],
                    ..f
                };
                let (wind, rain) = dry.frame(w.inputs, &dry_frame, 0.0, None, 0.0, 0.0);
                assert_eq!(w.mapped(wind, rain), w.presets[0]);
            }
        }
        assert!(
            gust_seen && rest_seen,
            "exercise both gusts and their quiet interval"
        );
    }

    #[test]
    fn sustained_wind_uses_weather_shares_and_gusts_add_on_top() {
        let b = Breeze {
            shower_gain: 0.5,
            storm_gain: 2.0,
            ..Breeze::default()
        };
        assert_eq!(wind_level(b, [0.0; 3]), 0.0);
        assert_eq!(wind_level(b, [1.0, 0.0, 0.0]), 0.0);
        assert_eq!(wind_level(b, [0.0, 1.0, 0.0]), 1.5);
        assert_eq!(wind_level(b, [0.0, 0.0, 1.0]), 3.0);
        assert_eq!(wind_level(b, [0.0, 0.4, 0.2]), 1.2);
        let f = ScreenFrame {
            seconds: b.rise_s + b.hold_s / 2.0,
            breeze: b,
            rain: [0.0, 0.0, 1.0],
            ..frame()
        };
        let mut s = WeatherState::default();
        let gust = wind(b, 0.0, f.seconds, f.rain);
        assert!(gust > 0.0);
        let (ew, _) = s.frame(weather().inputs, &f, 0.0, None, 1.0, 0.0);
        assert_eq!(ew, 3.0 + gust);
    }

    #[test]
    fn presentation_easing_is_independent_of_simulation_speed() {
        let k = weather().inputs;
        let mut normal = WeatherState::default();
        let mut fast = WeatherState::default();
        // No gust packet: changing simulation speed cannot change the target weather.
        let mut f = ScreenFrame {
            breeze: Breeze {
                period_s: 0.0,
                ..Breeze::default()
            },
            ..frame()
        };
        normal.frame(k, &f, 0.0, None, 0.0, 0.0);
        fast.frame(k, &f, 0.0, None, 0.0, 0.0);
        f.rain = [0.0, 0.0, 1.0];
        let target = wind_level(f.breeze, f.rain) * k.wind_gain;
        for i in 1..=60 {
            let presentation = f64::from(i) / 60.0;
            f.seconds = presentation;
            let a = normal.frame(k, &f, 0.0, None, 1.0, presentation);
            f.seconds = 20.0 * presentation;
            let b = fast.frame(k, &f, 0.0, None, 1.0, presentation);
            assert_eq!(
                a, b,
                "sim speed changed the response at presentation second {presentation}"
            );
            let expected = (
                target * -(-(presentation as f32) / k.wind_ease_s).exp_m1(),
                -(-(presentation as f32) / k.rain_ease_s).exp_m1(),
            );
            assert!((a.0 - expected.0).abs() < 1e-6 && (a.1 - expected.1).abs() < 1e-6);
        }
    }

    #[test]
    fn slow_capture_advances_weather_by_one_video_frame() {
        let k = weather().inputs;
        let mut clock = PresentationClock::default();
        let mut state = WeatherState::default();
        let f = frame();
        clock.seconds = Some(0.0);
        state.frame(k, &f, 0.0, Some(0.0), 0.0, clock.seconds());
        for frame_index in 1..=30u32 {
            let seconds = f64::from(frame_index) / 30.0;
            clock.seconds = Some(seconds);
            // Model two minutes of rendering per output frame without sleeping.
            clock.epoch =
                Instant::now() - std::time::Duration::from_secs(120 * u64::from(frame_index));
            assert_eq!(clock.seconds(), seconds);
            let (wind, rain) = state.frame(k, &f, 0.0, Some(5.0), 1.0, clock.seconds());
            assert_eq!(state.last, Some(seconds));
            let expected_wind = 5.0 * k.wind_gain * -(-(seconds as f32) / k.wind_ease_s).exp_m1();
            let expected_rain = -(-(seconds as f32) / k.rain_ease_s).exp_m1();
            assert!((wind - expected_wind).abs() < 1e-6);
            assert!((rain - expected_rain).abs() < 1e-6);
            // Warm-up/AA redraws at this timestamp cannot advance the ease.
            assert_eq!(
                state.frame(k, &f, 0.0, Some(5.0), 1.0, clock.seconds()),
                (wind, rain)
            );
        }
        clock.seconds = None;
        assert!(clock.seconds() >= 120.0 * 30.0);
    }

    #[test]
    fn backwards_or_repeated_clock_holds_both_inputs_then_resumes() {
        let k = weather().inputs;
        let mut s = WeatherState::default();
        s.advance(k, 10.0, 0.0, 0.0);
        let before = s.advance(k, 11.0, 2.0, 0.5);
        for clock in [10.5, 10.5] {
            assert_eq!(s.advance(k, clock, 5.0, 1.0), before);
        }
        let after = s.advance(k, 11.5, 5.0, 1.0);
        let expected = (
            before.0 + (5.0 * k.wind_gain - before.0) * -(-1.0 / k.wind_ease_s).exp_m1(),
            before.1 + (1.0 - before.1) * -(-1.0 / k.rain_ease_s).exp_m1(),
        );
        assert_eq!(after, expected);
        assert!(after.0 > before.0 && after.0 < 5.0 * k.wind_gain);
        assert!(after.1 > before.1 && after.1 < 1.0);
    }

    #[test]
    fn wind_uses_the_plants_packet_flutter_and_weather_gains() {
        let b = Breeze {
            period_s: 8.0,
            rise_s: 1.0,
            hold_s: 3.0,
            fall_s: 1.0,
            flutter: 0.5,
            flutter_s: 2.0,
            peak_vary: 0.0,
            sweeps: 0,
            shower_gain: 0.5,
            storm_gain: 2.0,
            ..Breeze::default()
        };
        assert_eq!(wind(b, 0.0, 7.0, [0.0; 3]), 0.0);
        assert_eq!(wind(b, 0.0, 2.0, [0.0; 3]), 0.75);
        assert_eq!(wind(b, 0.0, 2.0, [0.0, 1.0, 0.0]), 1.125);
        assert_eq!(wind(b, 0.0, 2.0, [0.0, 0.0, 1.0]), 2.25);
    }
}
