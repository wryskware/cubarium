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
}

impl PlanTreatment {
    pub const fn style(self) -> PlanStyle {
        match self {
            Self::Minimal => PlanStyle {
                line_width: 1.0, glow_strength: 1.0, bloom_strength: 0.26,
                scanline_strength: 0.045, fill_opacity: 0.002,
            },
            Self::Volumetric => PlanStyle {
                line_width: 1.25, glow_strength: 1.25, bloom_strength: 0.85,
                scanline_strength: 0.08, fill_opacity: 0.22,
            },
            Self::Solid => PlanStyle {
                line_width: 1.1, glow_strength: 1.05, bloom_strength: 0.38,
                scanline_strength: 0.04, fill_opacity: 0.038,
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
