//! The plan view advances on presentation frames, including while the simulation is paused.
use crate::voxel::plan::PlanConfig;
use cubarium_gpu::wgpu_backend::render_core::plan::{PlanLook, PlanTreatment};

pub(super) struct PlanView {
    pub(super) enabled: bool,
    pub(super) treatment: PlanTreatment,
    shown: PlanTreatment,
    phase: f32,
}

impl PlanView {
    pub(super) fn new(config: &PlanConfig) -> Self {
        Self {
            enabled: config.enabled,
            treatment: config.treatment,
            shown: config.treatment,
            phase: if config.enabled { 1.0 } else { 0.0 },
        }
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
        PlanLook {
            amount: self.phase * self.phase * (3.0 - 2.0 * self.phase),
            treatment: self.shown,
            style: config.style(self.shown),
        }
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
}
