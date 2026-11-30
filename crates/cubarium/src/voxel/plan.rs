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
    /// Line width in pixels at 1080 lines of render height.
    pub line_width: Option<f32>,
    pub glow_strength: Option<f32>,
    pub bloom_strength: Option<f32>,
    pub scanline_strength: Option<f32>,
    pub fill_opacity: Option<f32>,
    /// Terrain edge colours, water and background, as linear RGB triplets.
    pub terrain_blue: Option<[f32; 3]>,
    pub terrain_violet: Option<[f32; 3]>,
    pub water_colour: Option<[f32; 3]>,
    pub background: Option<[f32; 3]>,
    /// Spacing of the solid treatment's height contours, in voxels.
    pub contour_interval: Option<f32>,
    /// Solid treatment: how much of the volumetric treatment's shading (the glow through
    /// each cell, the surface lift and, in proportion, its bloom) it takes, 0 to 1.
    pub volumetric_shading: Option<f32>,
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
            terrain_blue: overrides.terrain_blue.unwrap_or(base.terrain_blue),
            terrain_violet: overrides.terrain_violet.unwrap_or(base.terrain_violet),
            water_colour: overrides.water_colour.unwrap_or(base.water_colour),
            background: overrides.background.unwrap_or(base.background),
            contour_interval: overrides.contour_interval.unwrap_or(base.contour_interval),
            volumetric_shading: overrides.volumetric_shading.unwrap_or(base.volumetric_shading),
            // A share of the volumetric treatment as configured, not only its preset.
            volumetric_fill: self.volumetric.fill_opacity.unwrap_or(PlanTreatment::Volumetric.style().fill_opacity),
            volumetric_bloom: self.volumetric.bloom_strength.unwrap_or(PlanTreatment::Volumetric.style().bloom_strength),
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
            ensure!(s.contour_interval.is_finite() && s.contour_interval > 0.0,
                "[plan] {treatment:?} contour_interval must be positive and finite");
            for (name, rgb) in [("terrain_blue", s.terrain_blue), ("terrain_violet", s.terrain_violet),
                                ("water_colour", s.water_colour), ("background", s.background)] {
                ensure!(rgb.iter().all(|c| c.is_finite() && *c >= 0.0),
                    "[plan] {treatment:?} {name} channels must be finite and non-negative");
            }
            for (name, value) in [("scanline_strength", s.scanline_strength), ("fill_opacity", s.fill_opacity),
                                  ("volumetric_shading", s.volumetric_shading)] {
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

    #[test]
    fn solid_volumetric_shading_follows_the_config_and_borrows_the_configured_volumetric_amounts() {
        assert_eq!(PlanConfig::default().style(PlanTreatment::Solid).volumetric_shading,
            PlanTreatment::Solid.style().volumetric_shading, "with nothing configured the preset's share is used");
        let cfg: crate::voxel::VoxelConfig = toml::from_str(
            "[plan.solid]\nvolumetric_shading = 0.5\n[plan.volumetric]\nfill_opacity = 0.4\nbloom_strength = 1.5",
        ).unwrap();
        cfg.plan.validate().unwrap();
        let solid = cfg.plan.style(PlanTreatment::Solid);
        assert_eq!((solid.volumetric_shading, solid.volumetric_fill, solid.volumetric_bloom), (0.5, 0.4, 1.5));
        assert!(toml::from_str::<crate::voxel::VoxelConfig>("[plan.solid]\nvolumetric_shading = 1.5").is_err(),
            "a share above 1 was accepted");
    }
}
