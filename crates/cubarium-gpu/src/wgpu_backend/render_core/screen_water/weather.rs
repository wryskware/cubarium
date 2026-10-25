//! WATER-V2B: continuous weather mapping and frame-clock input easing. No GPU needed.
use super::{Breeze, LAYERS, ROWS, ScreenFrame, ScreenWater};
use serde::{Deserialize, Serialize};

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
    /// Multiplier on the plants' actual packet/flutter/weather strength.
    pub wind_gain: f32,
    /// Exponential wind response time, frame seconds.
    pub wind_ease_s: f32,
    /// Exponential falling rain response time, frame seconds.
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

/// Independent of render history: resetting antialiasing must not reset the weather.
#[derive(Default)]
pub(crate) struct WeatherState {
    last: Option<f64>,
    wind: f32,
    rain: f32,
}

impl WeatherState {
    pub(crate) fn advance(
        &mut self,
        k: WeatherInputs,
        seconds: f64,
        wind: f32,
        rain: f32,
    ) -> (f32, f32) {
        let rain = rain.clamp(0.0, 1.0);
        let wind = wind.max(0.0) * k.wind_gain;
        if let Some(last) = self.last.filter(|last| *last <= seconds) {
            let dt = (seconds - last) as f32;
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
