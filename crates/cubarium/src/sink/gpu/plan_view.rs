//! The plan view advances on presentation frames, including while the simulation is paused.
use crate::voxel::plan::PlanConfig;
use cubarium_gpu::wgpu_backend::render_core::plan::{PlanLook, PlanTreatment};
#[cfg(test)]
use cubarium_gpu::wgpu_backend::render_core::plan::PlanStyle;

pub(super) struct PlanView {
    pub(super) enabled: bool,
    pub(super) treatment: PlanTreatment,
    /// SHADE-LIVE: the solid treatment's volumetric shading share set at run time (the dev
    /// menu), for this session only; `None`: the config's or the preset's.
    solid_shading: Option<f32>,
    shown: PlanTreatment,
    phase: f32,
}

impl PlanView {
    pub(super) fn new(config: &PlanConfig) -> Self {
        Self {
            enabled: config.enabled,
            treatment: config.treatment,
            solid_shading: None,
            shown: config.treatment,
            phase: if config.enabled { 1.0 } else { 0.0 },
        }
    }

    /// Set the solid treatment's volumetric shading share, clamped to 0 to 1; it holds until
    /// set again (a non-finite share is ignored).
    pub(super) fn set_solid_shading(&mut self, share: f32) {
        if share.is_finite() {
            self.solid_shading = Some(share.clamp(0.0, 1.0));
        }
    }

    /// The solid treatment's volumetric shading share in use.
    pub(super) fn solid_shading(&self, config: &PlanConfig) -> f32 {
        self.solid_shading.unwrap_or_else(|| config.style(PlanTreatment::Solid).volumetric_shading)
    }

    pub(super) fn advance(&mut self, dt: f32, config: &PlanConfig) -> PlanLook {
        let mut step = dt / config.transition_seconds;
        // A treatment change fades the previous lines away before bringing in the new set.
        if self.treatment != self.shown {
            let down = self.phase.min(step);
            self.phase -= down;
            step -= down;
            if self.phase == 0.0 {
                self.shown = self.treatment;
            }
        }
        if self.enabled && self.shown == self.treatment {
            self.phase = (self.phase + step).min(1.0);
        } else {
            self.phase = (self.phase - step).max(0.0);
        }

        if self.phase == 0.0 {
            return PlanLook::default();
        }
        let mut style = config.style(self.shown);
        if self.shown == PlanTreatment::Solid {
            style.volumetric_shading = self.solid_shading(config);
        }
        PlanLook { amount: self.phase * self.phase * (3.0 - 2.0 * self.phase), treatment: self.shown, style }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_mode_reverses_in_flight_and_returns_to_the_original_normal_look() {
        let cfg = PlanConfig::default();
        let mut view = PlanView::new(&cfg);
        let normal = view.advance(0.0, &cfg);
        view.enabled = true;
        let dt = cfg.transition_seconds / 4.0;
        let a = view.advance(dt, &cfg).amount;
        let b = view.advance(dt, &cfg).amount;
        assert!(0.0 < a && a < b && b < 1.0);
        view.enabled = false;
        assert_eq!(view.advance(0.0, &cfg).amount, b);
        assert!(view.advance(dt, &cfg).amount < b);
        assert_eq!(view.advance(cfg.transition_seconds, &cfg), normal);
    }

    #[test]
    fn plan_treatment_change_eases_the_visible_lines_out_then_in() {
        let cfg = PlanConfig { enabled: true, ..Default::default() };
        let mut view = PlanView::new(&cfg);
        let original = view.advance(0.0, &cfg);
        view.treatment = PlanTreatment::Volumetric;
        let fading = view.advance(cfg.transition_seconds * 0.5, &cfg);
        assert!(fading.amount > 0.0 && fading.amount < original.amount);
        assert_eq!(fading.treatment, original.treatment);
        let next = view.advance(cfg.transition_seconds, &cfg);
        assert_eq!(next.treatment, view.treatment);
        assert!(0.0 < next.amount && next.amount < 1.0);
    }

    #[test]
    fn a_live_solid_shading_share_reaches_the_plan_pass_style_clamped_and_only_for_solid() {
        let cfg = PlanConfig { enabled: true, treatment: PlanTreatment::Solid, ..Default::default() };
        let mut view = PlanView::new(&cfg);
        let configured = cfg.style(PlanTreatment::Solid);
        assert_eq!(view.solid_shading(&cfg), configured.volumetric_shading, "starts at the config's share");
        assert_eq!(view.advance(0.0, &cfg).style, configured);
        // Two shares on either side of the configured one, so the change shows whatever the preset is.
        for share in [0.15, 0.85] {
            view.set_solid_shading(share);
            assert_eq!(view.solid_shading(&cfg), share);
            let style = view.advance(0.0, &cfg).style;
            assert_eq!(style, PlanStyle { volumetric_shading: share, ..configured }, "only the share changes");
        }
        view.set_solid_shading(1.7);
        assert_eq!(view.advance(0.0, &cfg).style.volumetric_shading, 1.0);
        view.set_solid_shading(-0.4);
        assert_eq!(view.advance(0.0, &cfg).style.volumetric_shading, 0.0);
        view.set_solid_shading(f32::NAN);
        assert_eq!(view.solid_shading(&cfg), 0.0, "a non-finite share is ignored");
        // Set out of the plan view and on another treatment, it holds for the solid one.
        let cfg = PlanConfig::default();
        let mut view = PlanView::new(&cfg);
        view.set_solid_shading(0.35);
        view.enabled = true;
        view.treatment = PlanTreatment::Volumetric;
        let volumetric = view.advance(cfg.transition_seconds, &cfg);
        assert_eq!(volumetric.style, cfg.style(PlanTreatment::Volumetric), "other treatments are untouched");
        view.treatment = PlanTreatment::Solid;
        view.advance(cfg.transition_seconds, &cfg);
        assert_eq!(view.advance(cfg.transition_seconds, &cfg).style.volumetric_shading, 0.35);
    }
}
