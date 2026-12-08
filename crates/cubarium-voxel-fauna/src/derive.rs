//! **Fauna rate derivation layer** (ECO-C4a): computes animal metabolic upkeep, sleep upkeep,
//! cruise motor respiration, healing speed/cost, median lifespans, structural growth caps,
//! reproduction clocks, larval development, pack provisioning, nursing rates, and tree-guard
//! colony turnover from [`EcologyClocks`] and compact per-lineage biological specs instead of
//! scattered hand-set per-second constants.
//!
//! Deliberately hand-set (not derived from clocks):
//! - Physical body masses (`gut_mass_factor`, `body_max`, `body_min` / `birth_body` fractions)
//!   and hull geometry (`adult_*_m`, anchor fractions, step/wade/drown limits).
//! - Real-time movement, perception, combat, and behaviour clocks (cruise BL/s, yaw cap,
//!   strike windup/lunge/recovery, flush timings, scent/sight/hearing ranges, reflex timers).
//! - Assimilation yields, protein digestibilities, `stomach_k`, `scope_e`, and `mass_exponent`
//!   (gut `digestion_s` and `bite_per_body_s` are derived from `maintenance_per_s` via
//!   `gut_mass_gut`, so they scale automatically with `EcologyClocks`).
//! - Lanternjaw dormant-egg and first-instar parasite hooks (`DORMANT_EGGS_PLACEHOLDER`,
//!   `lanternjaw_juvenile_factor`) kept clean for the separate `eco-lj-grow` branch.

use cubarium_voxel::weather::EcologyClocks;

use crate::colony::ColonyTable;
use crate::knobs::PredationConfig;
use crate::Founder;

/// Endotherm rest-to-awake basal metabolism ratio on an Earth day (`0.50`).
pub const ENDOTHERM_SLEEP_BASE: f64 = 0.50;
/// Ectotherm rest-to-awake basal metabolism ratio on an Earth day (`0.30`).
pub const ECTOTHERM_SLEEP_BASE: f64 = 0.30;

/// Compact biological benchmarks for one animal lineage (Earth BMR, thermoregulation,
/// cruise-to-basal ratio, lifespan in biological years, and juvenile growth fraction).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnimalSpec {
    /// Earth daily resting energy turnover (`kg dry equivalent / kg dry body / Earth day`).
    pub bmr_per_earth_day: f64,
    /// Endotherm-like (`true`: 0.50 base sleep upkeep) vs ectotherm-like (`false`: 0.30).
    pub endotherm: bool,
    /// Full-cruise locomotion cost as a multiple of awake basal upkeep.
    pub motor_over_upkeep: f64,
    /// Median lifespan in biological years (`clocks.bio_year_s`).
    pub lifespan_bio_years: f64,
    /// Fraction of median lifespan to grow from `body_min` to `body_max` at full reserve.
    pub growth_life_frac: f64,
}

/// Biological benchmarks for each animal lineage (`None` for the sessile tree-guard `Colony`,
/// whose worker turnover is derived separately in [`colony_derived`]).
pub const fn animal_spec(founder: Founder) -> Option<AnimalSpec> {
    match founder {
        Founder::Bellwing => Some(AnimalSpec {
            bmr_per_earth_day: 0.045,
            endotherm: false,
            motor_over_upkeep: 3.0,
            // BELLWING-LIFE (2026-12-07): a nesting adult, not a moth. At 0.5 a female raised
            // two young in her life (two broods of two a year), one of each sex: replacement
            // at best, so any loss of young would shrink the lineage below its patches. At 1.0
            // she raises four and the patches, not her life, hold the numbers.
            lifespan_bio_years: 1.0,
            growth_life_frac: 0.20,
        }),
        Founder::Seedporter => Some(AnimalSpec {
            bmr_per_earth_day: 0.045,
            endotherm: true,
            motor_over_upkeep: 0.8,
            lifespan_bio_years: 3.0,
            growth_life_frac: 0.25,
        }),
        Founder::Browser => Some(AnimalSpec {
            bmr_per_earth_day: 0.027,
            endotherm: true,
            motor_over_upkeep: 0.8,
            lifespan_bio_years: 3.0,
            growth_life_frac: 0.25,
        }),
        Founder::Loftstrider => Some(AnimalSpec {
            bmr_per_earth_day: 0.017,
            endotherm: true,
            motor_over_upkeep: 0.8,
            lifespan_bio_years: 6.0,
            growth_life_frac: 0.25,
        }),
        Founder::Chorister => Some(AnimalSpec {
            bmr_per_earth_day: 0.025,
            endotherm: true,
            motor_over_upkeep: 0.8,
            lifespan_bio_years: 3.0,
            growth_life_frac: 0.25,
        }),
        Founder::Lanternjaw => Some(AnimalSpec {
            bmr_per_earth_day: 0.006,
            endotherm: false,
            motor_over_upkeep: 1.0,
            lifespan_bio_years: 2.0,
            growth_life_frac: 0.25,
        }),
        Founder::Blind => Some(AnimalSpec {
            bmr_per_earth_day: 0.009,
            endotherm: false,
            motor_over_upkeep: 1.0,
            lifespan_bio_years: 1.5,
            growth_life_frac: 0.22,
        }),
        Founder::Capgnawer => Some(AnimalSpec {
            bmr_per_earth_day: 0.008,
            endotherm: false,
            motor_over_upkeep: 1.0,
            lifespan_bio_years: 1.5,
            growth_life_frac: 0.22,
        }),
        Founder::RippleSnail => Some(AnimalSpec {
            bmr_per_earth_day: 0.012,
            endotherm: false,
            motor_over_upkeep: 1.0,
            lifespan_bio_years: 1.5,
            growth_life_frac: 0.22,
        }),
        Founder::Colonist => Some(AnimalSpec {
            bmr_per_earth_day: 0.028,
            endotherm: true,
            motor_over_upkeep: 0.8,
            lifespan_bio_years: 5.0,
            growth_life_frac: 0.25,
        }),
        // RS-SEAMS (design note 2026-12-03): an insect at the bellwing's ectotherm rates; adults
        // live "up to 6 [world days] in shelter" (0.15 of the 40-day year), and that is the
        // median a body table carries. A starting knob, tuned with the rimling's stocks.
        Founder::Rimling => Some(AnimalSpec {
            bmr_per_earth_day: 0.045,
            endotherm: false,
            motor_over_upkeep: 3.0,
            lifespan_bio_years: 0.15,
            growth_life_frac: 0.20,
        }),
        // RS-SEAMS (design note 2026-12-03, its table 3): the note's spend is the seedporter's
        // scaled to a 24 g body by mass to the -0.25 power, (0.024 / 0.45)^-0.25 = 2.08 times
        // its rate, so the seedporter's basal rate and motor ratio times 2.08; an endotherm;
        // median life 3 years; first breeding at 1 year of it (a third).
        Founder::Skewgaze => Some(AnimalSpec {
            bmr_per_earth_day: 0.045 * 2.08,
            endotherm: true,
            motor_over_upkeep: 0.8,
            lifespan_bio_years: 3.0,
            growth_life_frac: 0.33,
        }),
        Founder::Colony => None,
    }
}

/// Sleep upkeep fraction of awake basal upkeep under `clocks`.
pub fn sleep_upkeep(endotherm: bool, clocks: EcologyClocks) -> f64 {
    let base = if endotherm { ENDOTHERM_SLEEP_BASE } else { ECTOTHERM_SLEEP_BASE };
    (base / clocks.k_metab_over_day).min(1.0)
}

/// Daily awake metabolic need `f` (fraction of body mass per world day if awake continuously).
pub fn daily_awake_need(spec: AnimalSpec, clocks: EcologyClocks) -> f64 {
    let su = sleep_upkeep(spec.endotherm, clocks);
    spec.bmr_per_earth_day * clocks.k_metab_over_day / clocks.eff_day_frac(su)
}

/// Basal awake maintenance rate (`/s`, organic per unit body per second).
pub fn maintenance_per_s(spec: AnimalSpec, clocks: EcologyClocks) -> f64 {
    daily_awake_need(spec, clocks) / clocks.day_s
}

/// Full-cruise locomotion respiration rate (`/s`, organic per unit body per second).
pub fn motor_respiration_per_s(spec: AnimalSpec, clocks: EcologyClocks) -> f64 {
    spec.motor_over_upkeep * maintenance_per_s(spec, clocks)
}

/// Median lifespan in simulated seconds.
pub fn lifespan_median_s(spec: AnimalSpec, clocks: EcologyClocks) -> f64 {
    spec.lifespan_bio_years * clocks.bio_year_s
}

/// Maximum structural growth rate (`organic / s`) from `body_min` to `body_max`.
pub fn growth_max_per_s(body_max: f64, body_min: f64, spec: AnimalSpec, clocks: EcologyClocks) -> f64 {
    (body_max - body_min) / (spec.growth_life_frac * lifespan_median_s(spec, clocks))
}

/// Shared wound healing speed (wound units / s: a 0.5 wound closes in 1.5 world days).
pub fn wound_heal_per_s(clocks: EcologyClocks) -> f64 {
    0.5 / (1.5 * clocks.day_s)
}

/// Per-lineage healing cost (organic per unit wound per unit body: `+30 %` of awake upkeep at
/// full healing speed).
pub fn heal_cost_for(spec: AnimalSpec, clocks: EcologyClocks) -> f64 {
    0.3 * maintenance_per_s(spec, clocks) / wound_heal_per_s(clocks)
}

/// Tree-guard colony median lifespan in simulated seconds (`6.0` biological years = 48 h at 8 h/yr).
pub fn colony_lifespan_s(clocks: EcologyClocks) -> f64 {
    6.0 * clocks.bio_year_s
}

/// Derive shared predation clocks (`egg_viability_median_s`, `wound_heal_per_s`, `heal_cost`,
/// `egg_upkeep_per_s`) from `clocks`.
pub fn predation_derived(clocks: EcologyClocks) -> PredationConfig {
    let yr_scale = clocks.bio_year_s / EcologyClocks::DEFAULT.bio_year_s;
    let k_scale = clocks.k_metab_over_day / EcologyClocks::DEFAULT.k_metab_over_day;
    PredationConfig {
        egg_viability_median_s: 0.5 * clocks.bio_year_s,
        wound_heal_per_s: wound_heal_per_s(clocks),
        heal_cost: 0.047 * k_scale,
        egg_upkeep_per_s: 2.0e-6 / yr_scale,
        ..PredationConfig::default()
    }
}

/// Derive tree-guard colony turnover and brood clocks from `clocks` so the colony stays locked
/// to Bellwing larval development when `bio_year_s` moves.
pub fn colony_derived(clocks: EcologyClocks) -> ColonyTable {
    let yr_scale = clocks.bio_year_s / EcologyClocks::DEFAULT.bio_year_s;
    let base = ColonyTable::default();
    ColonyTable {
        attack_m2_per_h: base.attack_m2_per_h / yr_scale,
        handling_s: base.handling_s * yr_scale,
        worker_death_per_s: base.worker_death_per_s / yr_scale,
        brood_s: clocks.bio_year_s / 8.0,
        swarm_per_h: base.swarm_per_h / yr_scale,
        ..base
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FaunaConfig, Food};

    /// Doubling `day_s` (at fixed `bio_year_s` and `k_metab_over_day`) halves every animal's
    /// per-second upkeep, motor respiration, gut bite rate, nursing rate, pack provisioning,
    /// and wound healing speed while doubling gut digestion times (`scope_E` invariant) and
    /// leaving physical masses and lifespans untouched.
    #[test]
    fn day_length_scales_metabolic_rates_inversely_and_preserves_scope_e() {
        let base = FaunaConfig::derived(EcologyClocks::DEFAULT);
        let slow_day = FaunaConfig::derived(EcologyClocks {
            day_s: 2.0 * EcologyClocks::DEFAULT.day_s,
            ..EcologyClocks::DEFAULT
        });

        assert!((slow_day.life.ecological_day_s / base.life.ecological_day_s - 2.0).abs() <= 1e-12);
        assert!((slow_day.predation.wound_heal_per_s / base.predation.wound_heal_per_s - 0.5).abs() <= 1e-12);
        assert!((slow_day.settlement.latrine.urgent_after_s / base.settlement.latrine.urgent_after_s - 2.0).abs() <= 1e-12);
        assert!((slow_day.settlement.latrine.hold_s / base.settlement.latrine.hold_s - 2.0).abs() <= 1e-12);

        for f in Founder::ALL {
            if animal_spec(f).is_none() {
                continue;
            }
            let a = base.founder(f);
            let b = slow_day.founder(f);
            assert_eq!(a.core.body_max, b.core.body_max, "{f:?} body_max invariant");
            assert_eq!(a.core.lifespan_median_s, b.core.lifespan_median_s, "{f:?} lifespan invariant");
            assert!((b.core.maintenance_per_s / a.core.maintenance_per_s - 0.5).abs() <= 1e-12, "{f:?} upkeep halves");
            assert!((b.motor_respiration_per_s / a.motor_respiration_per_s - 0.5).abs() <= 1e-12, "{f:?} motor halves");
            assert!((b.gut.bite_per_body_s / a.gut.bite_per_body_s - 0.5).abs() <= 1e-12, "{f:?} bite halves");
            for food in Food::ALL {
                let tau_a = a.gut.digestion_s[food.index()];
                let tau_b = b.gut.digestion_s[food.index()];
                assert!((tau_b / tau_a - 2.0).abs() <= 1e-12, "{f:?} {food:?} tau doubles");
                // Absorption scope = (yield * k / tau) / upkeep stays invariant.
                let scope_a = (a.yield_for(food) * a.gut.stomach_k / tau_a) / a.core.maintenance_per_s;
                let scope_b = (b.yield_for(food) * b.gut.stomach_k / tau_b) / b.core.maintenance_per_s;
                assert!((scope_b - scope_a).abs() <= 1e-10, "{f:?} {food:?} scope_E invariant");
            }
        }
        let sp_a = base.founder(Founder::Seedporter);
        let sp_b = slow_day.founder(Founder::Seedporter);
        assert!((sp_b.nursing.nurse_rate_per_s / sp_a.nursing.nurse_rate_per_s - 0.5).abs() <= 1e-12);
        let vh_a = base.founder(Founder::Chorister).pack.unwrap();
        let vh_b = slow_day.founder(Founder::Chorister).pack.unwrap();
        assert!((vh_b.provision_rate_per_s / vh_a.provision_rate_per_s - 0.5).abs() <= 1e-12);
    }

    /// Doubling `bio_year_s` (at fixed `day_s`) doubles lifespans, gestation/breeding intervals,
    /// weaning/independence ages, larval period, dormant-egg viability, and colony brood lag,
    /// while halving growth caps, larval mortality rates, and colony worker turnover, and keeping
    /// daily metabolic rates untouched.
    #[test]
    fn bio_year_scales_life_history_and_colony_without_moving_daily_upkeep() {
        let base = FaunaConfig::derived(EcologyClocks::DEFAULT);
        let slow_yr = FaunaConfig::derived(EcologyClocks {
            bio_year_s: 2.0 * EcologyClocks::DEFAULT.bio_year_s,
            ..EcologyClocks::DEFAULT
        });

        assert!((slow_yr.predation.egg_viability_median_s / base.predation.egg_viability_median_s - 2.0).abs() <= 1e-12);
        assert!((slow_yr.predation.egg_upkeep_per_s / base.predation.egg_upkeep_per_s - 0.5).abs() <= 1e-12);
        assert!((slow_yr.colony.brood_s / base.colony.brood_s - 2.0).abs() <= 1e-12);
        assert!((slow_yr.colony.worker_death_per_s / base.colony.worker_death_per_s - 0.5).abs() <= 1e-12);

        for f in Founder::ALL {
            let a = base.founder(f);
            let b = slow_yr.founder(f);
            assert!((b.core.lifespan_median_s / a.core.lifespan_median_s - 2.0).abs() <= 1e-12, "{f:?} lifespan doubles");
            if animal_spec(f).is_some() {
                assert!((b.core.maintenance_per_s - a.core.maintenance_per_s).abs() <= 1e-12, "{f:?} upkeep invariant");
                assert!((b.core.growth_max_per_s / a.core.growth_max_per_s - 0.5).abs() <= 1e-12, "{f:?} growth halves");
                assert!((b.core.reproduction.birth_interval_s / a.core.reproduction.birth_interval_s - 2.0).abs() <= 1e-12);
            }
        }
        // BELLWING-LIFE: the nesting table's brood interval is stated in biological years.
        let bw_a = base.founder(Founder::Bellwing).nest.unwrap();
        let bw_b = slow_yr.founder(Founder::Bellwing).nest.unwrap();
        assert!((bw_b.brood_interval_s / bw_a.brood_interval_s - 2.0).abs() <= 1e-12);

        let sp_a = base.founder(Founder::Seedporter).nursing;
        let sp_b = slow_yr.founder(Founder::Seedporter).nursing;
        assert!((sp_b.weaning_age_s / sp_a.weaning_age_s - 2.0).abs() <= 1e-12);

        let vh_a = base.founder(Founder::Chorister).pack.unwrap();
        let vh_b = slow_yr.founder(Founder::Chorister).pack.unwrap();
        assert!((vh_b.independence_age_s / vh_a.independence_age_s - 2.0).abs() <= 1e-12);
        assert!((vh_b.litter_interval_s / vh_a.litter_interval_s - 2.0).abs() <= 1e-12);
    }

    /// Changing `k_metab_over_day` shifts daily metabolic burn (`daily_burn = maintenance * day_s * eff_frac`)
    /// proportionally while keeping night sleep rate invariant in absolute Earth terms.
    #[test]
    fn metabolic_clock_ratio_scales_daily_burn_proportionally() {
        let base = FaunaConfig::derived(EcologyClocks::DEFAULT);
        let fast_m = FaunaConfig::derived(EcologyClocks {
            k_metab_over_day: 2.0 * EcologyClocks::DEFAULT.k_metab_over_day,
            ..EcologyClocks::DEFAULT
        });

        for f in Founder::ALL {
            if animal_spec(f).is_none() {
                continue;
            }
            let a = base.founder(f);
            let b = fast_m.founder(f);
            let burn_a = a.core.maintenance_per_s * EcologyClocks::DEFAULT.day_s * EcologyClocks::DEFAULT.eff_day_frac(a.sleep_upkeep);
            let burn_b = b.core.maintenance_per_s * EcologyClocks::DEFAULT.day_s * EcologyClocks::DEFAULT.eff_day_frac(b.sleep_upkeep);
            assert!((burn_b / burn_a - 2.0).abs() <= 1e-12, "{f:?} daily burn doubles with k_metab_over_day");
        }
    }
}
