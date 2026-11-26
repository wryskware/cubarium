//! Candidate appearances of the colony AI's world model.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PlanTreatment {
    #[default]
    Minimal,
    Volumetric,
    Solid,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
pub struct PlanStyle {
    /// Width in pixels at 1080 lines.
    pub line_width: f32,
    pub glow_strength: f32,
    pub bloom_strength: f32,
    pub scanline_strength: f32,
    pub fill_opacity: f32,
    /// Linear RGB. Organisms use their own material colours.
    pub terrain_blue: [f32; 3],
    pub terrain_violet: [f32; 3],
    pub water_colour: [f32; 3],
    pub background: [f32; 3],
    pub contour_interval: f32,
}

impl PlanTreatment {
    pub const fn style(self) -> PlanStyle {
        let palette = PlanStyle {
            terrain_blue: [0.035, 0.28, 0.96], terrain_violet: [0.37, 0.065, 0.95],
            water_colour: [0.012, 0.68, 0.90], background: [0.0010, 0.0018, 0.0060],
            contour_interval: 2.0, line_width: 1.0, glow_strength: 1.0,
            bloom_strength: 0.26, scanline_strength: 0.045, fill_opacity: 0.002,
        };
        match self {
            Self::Minimal => palette,
            Self::Volumetric => PlanStyle {
                line_width: 1.25, glow_strength: 1.25, bloom_strength: 0.85,
                scanline_strength: 0.08, fill_opacity: 0.22, ..palette
            },
            Self::Solid => PlanStyle {
                line_width: 1.5, glow_strength: 1.15, bloom_strength: 0.32,
                scanline_strength: 0.04, fill_opacity: 0.058,
                terrain_blue: [0.026, 0.47, 0.92], terrain_violet: [0.34, 0.072, 0.77],
                contour_interval: 3.0, ..palette
            },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlanLook {
    /// Frame-clock blend from the normal picture (0) into the model (1).
    pub amount: f32,
    pub treatment: PlanTreatment,
    pub style: PlanStyle,
}

impl PlanLook {
    pub const NORMAL: Self = Self {
        amount: 0.0, treatment: PlanTreatment::Minimal, style: PlanTreatment::Minimal.style(),
    };
}

impl Default for PlanLook {
    fn default() -> Self {
        Self::NORMAL
    }
}
