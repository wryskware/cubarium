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
    /// Solid treatment only: the share (0 to 1) of the volumetric treatment's face shading
    /// it takes, the glow through each cell and the surface lift, with that share of its bloom.
    /// The dark base, edges and contours stay. 0 draws the plain solid treatment.
    #[serde(default)]
    pub volumetric_shading: f32,
    /// The volumetric treatment's fill opacity and bloom, the amounts a full share brings in.
    #[serde(default = "volumetric_fill")]
    pub volumetric_fill: f32,
    #[serde(default = "volumetric_bloom")]
    pub volumetric_bloom: f32,
}

const VOLUMETRIC_FILL: f32 = 0.22;
const VOLUMETRIC_BLOOM: f32 = 0.85;

fn volumetric_fill() -> f32 { VOLUMETRIC_FILL }
fn volumetric_bloom() -> f32 { VOLUMETRIC_BLOOM }

impl PlanTreatment {
    pub const fn style(self) -> PlanStyle {
        let palette = PlanStyle {
            terrain_blue: [0.035, 0.28, 0.96], terrain_violet: [0.37, 0.065, 0.95],
            water_colour: [0.012, 0.68, 0.90], background: [0.0010, 0.0018, 0.0060],
            contour_interval: 2.0, line_width: 1.0, glow_strength: 1.0,
            bloom_strength: 0.26, scanline_strength: 0.045, fill_opacity: 0.002,
            volumetric_shading: 0.0, volumetric_fill: VOLUMETRIC_FILL, volumetric_bloom: VOLUMETRIC_BLOOM,
        };
        match self {
            Self::Minimal => palette,
            Self::Volumetric => PlanStyle {
                line_width: 1.25, glow_strength: 1.25, bloom_strength: VOLUMETRIC_BLOOM,
                scanline_strength: 0.08, fill_opacity: VOLUMETRIC_FILL, ..palette
            },
            Self::Solid => PlanStyle {
                line_width: 1.5, glow_strength: 1.15, bloom_strength: 0.32,
                scanline_strength: 0.04, fill_opacity: 0.058,
                terrain_blue: [0.026, 0.47, 0.92], terrain_violet: [0.34, 0.072, 0.77],
                // Wrysk, 2026-11-26: "i like 50%" (a working value; to be tuned in game,
                // "somewhere between 25 and 50 might be a better final value").
                contour_interval: 3.0, volumetric_shading: 0.5, ..palette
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
