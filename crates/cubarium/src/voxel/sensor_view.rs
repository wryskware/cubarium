//! **The drone's sensor view** (`[sensor]`, SENSOR stage 2): its numbers. In the drone camera,
//! where plants hide an animal, a tight patch round it is drawn in the plan view's cyber look
//! (`render_core::sensor`). The look takes the plan view's `[plan.solid]`; these are its own.
use anyhow::{Result, ensure};
use cubarium_gpu::wgpu_backend::render_core::sensor::{SensorStyle, SLOTS};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SensorConfig {
    /// How far the patch reaches from the animal's silhouette, as a share of its height on
    /// screen (Wrysk: "fairly tight").
    pub reach: f32,
    /// The least reach, pixels at 1080 lines.
    pub reach_least_px: f32,
    /// The patch's outer band, where it goes over to the normal picture, as a share of the reach.
    pub band: f32,
    /// The plants' outlines in the patch, as a share of the plan look's line (Wrysk: "fade the
    /// plants").
    pub plant_outline: f32,
    /// The animal's fill, times the plan look's solid fill (Wrysk: "shade the animal a bit").
    pub animal_fill: f32,
    /// Seconds a patch takes to ease in when its animal is hidden, and out when it is seen.
    pub ease_seconds: f32,
    /// Which animals (Wrysk 2026-12-15): the animal picked on the drone's screen, at any range.
    /// `nearby` (a dev switch, off; Wrysk: "B could be like a tech tree upgrade") adds the
    /// others within `range_m` metres of the drone, nearest first, `most` in all.
    pub nearby: bool,
    pub range_m: f32,
    pub most: usize,
}

impl Default for SensorConfig {
    fn default() -> Self {
        let s = SensorStyle::DEFAULT;
        Self {
            reach: s.reach, reach_least_px: s.reach_least_px, band: s.band, plant_outline: s.plant_outline,
            animal_fill: s.animal_fill, ease_seconds: s.ease_s, nearby: false, range_m: RANGE_M, most: SLOTS,
        }
    }
}

/// The `nearby` switch's range, metres from the drone.
pub const RANGE_M: f32 = 20.0;

impl SensorConfig {
    pub fn style(&self) -> SensorStyle {
        SensorStyle {
            reach: self.reach, reach_least_px: self.reach_least_px, band: self.band, plant_outline: self.plant_outline,
            animal_fill: self.animal_fill, ease_s: self.ease_seconds,
        }
    }

    pub(crate) fn validate(&self) -> Result<()> {
        for (name, v) in [("reach", self.reach), ("reach_least_px", self.reach_least_px), ("band", self.band),
            ("plant_outline", self.plant_outline), ("animal_fill", self.animal_fill), ("ease_seconds", self.ease_seconds),
            ("range_m", self.range_m)] {
            ensure!(v.is_finite() && v >= 0.0, "[sensor] {name} must be finite and non-negative");
        }
        ensure!(self.band <= 1.0, "[sensor] band is a share of the reach, at most 1");
        ensure!((1..=SLOTS).contains(&self.most), "[sensor] most must be 1 to {SLOTS}");
        Ok(())
    }
}
