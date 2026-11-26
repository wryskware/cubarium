//! Presentation settings for the hosted plan view. A missing knob takes that treatment's preset.
use anyhow::{Result, ensure};
use cubarium_gpu::wgpu_backend::render_core::plan::{PlanStyle, PlanTreatment};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PlanConfig {
    pub enabled: bool,
    pub treatment: PlanTreatment,
    /// Duration of a full normal-to-plan transition on the frame clock.
    pub transition_seconds: f32,
    pub minimal: PlanTuning,
    pub volumetric: PlanTuning,
    pub solid: PlanTuning,
}

impl Default for PlanConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            treatment: PlanTreatment::Minimal,
            transition_seconds: 0.32,
            minimal: PlanTuning::default(),
            volumetric: PlanTuning::default(),
            solid: PlanTuning::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PlanTuning {
    /// Pixel width at the render resolution.
    pub line_width: Option<f32>,
    pub glow_strength: Option<f32>,
    pub bloom_strength: Option<f32>,
    pub scanline_strength: Option<f32>,
    pub fill_opacity: Option<f32>,
}

impl PlanConfig {
    pub fn style(&self, treatment: PlanTreatment) -> PlanStyle {
        let overrides = match treatment {
            PlanTreatment::Minimal => self.minimal,
            PlanTreatment::Volumetric => self.volumetric,
            PlanTreatment::Solid => self.solid,
        };
        let base = treatment.style();
        PlanStyle {
            line_width: overrides.line_width.unwrap_or(base.line_width),
            glow_strength: overrides.glow_strength.unwrap_or(base.glow_strength),
            bloom_strength: overrides.bloom_strength.unwrap_or(base.bloom_strength),
            scanline_strength: overrides.scanline_strength.unwrap_or(base.scanline_strength),
            fill_opacity: overrides.fill_opacity.unwrap_or(base.fill_opacity),
        }
    }

    pub(crate) fn validate(&self) -> Result<()> {
        ensure!(self.transition_seconds.is_finite() && self.transition_seconds > 0.0,
            "[plan] transition_seconds must be positive and finite");
        for treatment in [PlanTreatment::Minimal, PlanTreatment::Volumetric, PlanTreatment::Solid] {
            let s = self.style(treatment);
            for (name, value) in [("line_width", s.line_width), ("glow_strength", s.glow_strength), ("bloom_strength", s.bloom_strength)] {
                ensure!(value.is_finite() && value >= 0.0, "[plan] {treatment:?} {name} must be finite and non-negative");
            }
            for (name, value) in [("scanline_strength", s.scanline_strength), ("fill_opacity", s.fill_opacity)] {
                ensure!((0.0..=1.0).contains(&value), "[plan] {treatment:?} {name} must be in [0, 1]");
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_settings_override_only_the_named_treatment_and_knob() {
        let cfg: crate::voxel::VoxelConfig = toml::from_str(
            "[plan]\nenabled = true\ntreatment = 'volumetric'\n[plan.volumetric]\nline_width = 3.75",
        ).unwrap();
        cfg.plan.validate().unwrap();
        let treatment = cfg.plan.treatment;
        assert!(cfg.plan.enabled);
        assert_eq!(treatment, PlanTreatment::Volumetric);
        assert_eq!(cfg.plan.style(treatment), PlanStyle { line_width: 3.75, ..treatment.style() });
        assert_eq!(cfg.plan.style(PlanTreatment::Minimal), PlanTreatment::Minimal.style());
    }
}
