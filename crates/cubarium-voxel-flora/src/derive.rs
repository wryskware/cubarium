//! **Flora rate derivation layer** (ECO-C4a): computes photosynthetic assimilation, upkeep,
//! leaf senescence, foliage/wood growth caps, fruit/nectar rates, glassfilm, latticevine,
//! glowcap, and litter/wood decomposition from [`EcologyClocks`] and compact per-species
//! biological benchmarks (Earth tropical/subtropical NPP, leaf lifespan, basal respiration
//! share, crop output, and crown geometry) instead of hand-typed per-second constants.
//!
//! Deliberately hand-set (not derived from clocks):
//! - `transpiration_m_per_s`: `TURF-FIX` (`24 mm/sim-h` closed canopy, hydrological closure).
//! - `carrion_decomposition`: `1.5 h` (`1/5400 /s`) real-time scavenging window so a predator
//!   kill feeds a pack across multiple meals rather than rotting on the bio-year clock.
//! - Standing physical masses (`wood_max`, `alpha`, `specific_leaf_area_m2_per_kg`,
//!   `foliage_kg_per_unit = 1.0`, crown geometry) and species habitat/founding thresholds.

use std::f64::consts::PI;

use cubarium_voxel::weather::EcologyClocks;

use crate::{FloraConfig, Species, SpeciesConfig, VineConfig};

/// Reference `P_world` anchoring standing crop caps and periphyton standing capacity, so raising
/// `p_world` scales photosynthetic throughput without inflating standing biomass. A plant's
/// basal upkeep was anchored here too until 2026-12-14; it is now derived at `p_world`
/// ([`photo_maintenance`]).
pub const P_BIOMASS_REF: f64 = 3.0;

/// Nominal soil Monod factor `N / (N + K_N)` at default `initial_mineral = 1.0`, `nutrient_half = 0.5`.
pub const NOMINAL_MONOD: f64 = 1.0 / (1.0 + 0.5);

/// Reference 0.25 m grid cell area (`0.0625 m²`) used as the minimum footprint for ground cover,
/// small emergent reeds, and authored latticevine faces.
pub const REF_CELL_AREA_M2: f64 = 0.25 * 0.25;

/// Hand-set real-time carrion decay constant (`tau = 1.5 h = 5,400 s` = 7.5 twelve-min days):
/// decouples carcass persistence from the accelerated biological year so a single Frondgrazer
/// kill feeds a Veilhound pack across multiple meals.
pub const CARRION_DECOMPOSITION_PER_S: f64 = 1.0 / 5_400.0;

/// Compact biological benchmarks for one photosynthetic stand species (Earth tropical/subtropical).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PhotoSpec {
    /// Earth foliage NPP per m² of footprint per Earth year (kg dry / m² / yr).
    pub earth_npp_kg_m2_yr: f64,
    /// Biological leaf lifespan (Earth-days of active plant time).
    pub leaf_life_bio_days: f64,
    /// Basal stem/root respiration as a share of reference GPP (`0.08..0.15`).
    pub basal_resp_frac: f64,
    /// Earth fruit dry yield per m² of crown per Earth year (kg dry / m² / yr; 0 if none).
    pub earth_fruit_kg_m2_yr: f64,
    /// Earth nectar dry sugar per m² of crown per Earth year (kg dry / m² / yr; 0 if none).
    pub earth_nectar_kg_m2_yr: f64,
}

/// Biological benchmarks for each photosynthetic species.
pub const fn photo_spec(species: Species) -> Option<PhotoSpec> {
    match species {
        Species::Bloomcrown => Some(PhotoSpec {
            earth_npp_kg_m2_yr: 1.20,
            leaf_life_bio_days: 90.0,
            basal_resp_frac: 0.10,
            earth_fruit_kg_m2_yr: 0.16,
            earth_nectar_kg_m2_yr: 0.030,
        }),
        Species::Umbrellafrond => Some(PhotoSpec {
            earth_npp_kg_m2_yr: 1.00,
            leaf_life_bio_days: 90.0,
            basal_resp_frac: 0.10,
            earth_fruit_kg_m2_yr: 0.0,
            earth_nectar_kg_m2_yr: 0.0,
        }),
        Species::Springturf => Some(PhotoSpec {
            earth_npp_kg_m2_yr: 1.50,
            leaf_life_bio_days: 30.0,
            basal_resp_frac: 0.10,
            earth_fruit_kg_m2_yr: 0.0,
            earth_nectar_kg_m2_yr: 0.0,
        }),
        Species::Stonecushion => Some(PhotoSpec {
            earth_npp_kg_m2_yr: 0.35,
            leaf_life_bio_days: 365.0,
            basal_resp_frac: 0.08,
            earth_fruit_kg_m2_yr: 0.0,
            earth_nectar_kg_m2_yr: 0.0,
        }),
        Species::Velvetpad => Some(PhotoSpec {
            earth_npp_kg_m2_yr: 0.50,
            leaf_life_bio_days: 365.0,
            basal_resp_frac: 0.08,
            earth_fruit_kg_m2_yr: 0.0,
            earth_nectar_kg_m2_yr: 0.0,
        }),
        Species::Vaulttree => Some(PhotoSpec {
            earth_npp_kg_m2_yr: 1.60,
            leaf_life_bio_days: 90.0,
            basal_resp_frac: 0.08,
            earth_fruit_kg_m2_yr: 0.04,
            earth_nectar_kg_m2_yr: 0.0,
        }),
        Species::Lanternberry => Some(PhotoSpec {
            earth_npp_kg_m2_yr: 1.20,
            leaf_life_bio_days: 90.0,
            basal_resp_frac: 0.10,
            earth_fruit_kg_m2_yr: 0.22,
            earth_nectar_kg_m2_yr: 0.015,
        }),
        Species::Siphonreed => Some(PhotoSpec {
            earth_npp_kg_m2_yr: 2.00,
            leaf_life_bio_days: 90.0,
            basal_resp_frac: 0.15,
            earth_fruit_kg_m2_yr: 0.0,
            earth_nectar_kg_m2_yr: 0.0,
        }),
        Species::Glowcap => None,
    }
}

/// Leaf senescence rate (`/s`) for a biological leaf lifespan in Earth-days on `clocks`.
pub fn leaf_senescence(clocks: EcologyClocks, leaf_life_bio_days: f64) -> f64 {
    365.0 / (leaf_life_bio_days * clocks.active_year_s())
}

/// Effective footprint area (`m²`) used for a species' per-stand NPP derivation.
pub fn stand_area_m2(sc: &SpeciesConfig) -> f64 {
    if sc.ground_cover {
        REF_CELL_AREA_M2
    } else {
        let r = sc.crown_radius_m[1];
        (PI * r * r).max(REF_CELL_AREA_M2)
    }
}

/// **A photosynthetic species' basal wood upkeep** (`/s` per unit wood), derived at the
/// productivity `p`: the basal respiration share of the gross production a stand of
/// `sc`'s footprint makes at `p`, spread over the active year and its full wood.
///
/// The light rule (Wrysk 2026-12-14, `design/flora.md` "How close plants stand"): a plant
/// pays upkeep at the rate it earns, so [`apply_photo_rates`] derives it at the world's
/// `p_world`, as income is. Until then it was derived at [`P_BIOMASS_REF`] (3), which left a
/// plant in full light earning 15 to 24 times its upkeep; those values are a save's retired
/// defaults (`crate::registry`). `sc` must hold its `build`, `wood_max` and crown geometry.
pub fn photo_maintenance(sc: &SpeciesConfig, spec: PhotoSpec, clocks: EcologyClocks, p: f64) -> f64 {
    let area = stand_area_m2(sc);
    let gpp_resp = (p * spec.earth_npp_kg_m2_yr * area) * (1.0 + sc.build) / (1.0 - spec.basal_resp_frac);
    (spec.basal_resp_frac * gpp_resp) / (clocks.active_year_s() * sc.wood_max)
}

/// Derive photosynthetic assimilation, basal upkeep (at `p_world`, [`photo_maintenance`]), senescence, foliage/wood growth caps,
/// propagule/seed-bank clocks, and (when active) fruit/nectar rates for `sc` from `spec` and
/// `clocks`. Expects `sc` to hold its `EcologyClocks::DEFAULT` timing fields on entry (as built
/// by `SpeciesConfig::*()`).
pub fn apply_photo_rates(sc: &mut SpeciesConfig, spec: PhotoSpec, clocks: EcologyClocks) {
    let area = stand_area_m2(sc);
    let photo_yr_s = clocks.photo_year_s();
    let yr_scale = clocks.bio_year_s / EcologyClocks::DEFAULT.bio_year_s;
    let p_max = sc.alpha * sc.wood_max;

    let npp_yr = clocks.p_world * spec.earth_npp_kg_m2_yr * area;
    let gpp_yr = npp_yr * (1.0 + sc.build) / (1.0 - spec.basal_resp_frac);

    sc.assimilation = gpp_yr / (NOMINAL_MONOD * photo_yr_s * p_max);
    sc.maintenance = photo_maintenance(sc, spec, clocks, clocks.p_world);
    sc.senescence = leaf_senescence(clocks, spec.leaf_life_bio_days);
    // Foliage regrowth ceiling at 2.5× steady-state NPP (1.5× over nominal monod) so grazed
    // canopies recover cleanly; wood builds at a quarter of foliage rate.
    sc.foliage_rate = (2.5 * npp_yr) / (photo_yr_s * sc.wood_max);
    sc.wood_rate = 0.25 * sc.foliage_rate;

    if (yr_scale - 1.0).abs() > 1e-12 {
        sc.propagule_rate /= yr_scale;
        sc.seed_max_age_s *= yr_scale;
        sc.seed_attrition_per_s = if sc.seed_max_age_s > 0.0 { 1.0 / sc.seed_max_age_s } else { 0.0 };
        sc.flower_s *= yr_scale;
        sc.fruit_drop_s *= yr_scale;
        sc.fruit_rest_s *= yr_scale;
    }

    if spec.earth_fruit_kg_m2_yr > 0.0 {
        let cyc = (sc.flower_s + sc.fruit_drop_s + sc.fruit_rest_s).max(clocks.day_s);
        let cap = (spec.earth_fruit_kg_m2_yr * P_BIOMASS_REF * area) * (cyc / clocks.bio_year_s);
        sc.fruit_cap = cap;
        sc.fruit_per_s = (clocks.p_world / P_BIOMASS_REF) * cap / (sc.fruit_drop_s.max(600.0) * clocks.daylight);
    }
    if spec.earth_nectar_kg_m2_yr > 0.0 {
        let cyc = (sc.flower_s + sc.fruit_drop_s + sc.fruit_rest_s).max(clocks.day_s);
        let flower_share = if sc.flower_s > 0.0 { (sc.flower_s / cyc).max(0.05) } else { 1.0 };
        let rate_at_ref = (spec.earth_nectar_kg_m2_yr * P_BIOMASS_REF * area) / (photo_yr_s * flower_share);
        let ref_photo_yr_s = EcologyClocks::DEFAULT.photo_year_s();
        let rate_at_default_clock =
            (spec.earth_nectar_kg_m2_yr * P_BIOMASS_REF * area) / (ref_photo_yr_s * flower_share);
        sc.nectar_per_s = rate_at_ref * (clocks.p_world / P_BIOMASS_REF);
        sc.nectar_cap = rate_at_default_clock * 300.0;
    }
}

/// Derive glowcap (saprotroph) cap flushing, upkeep, senescence, mycelium regrowth, and spore
/// saving from `clocks` and `sc.wood_max` (0.20 kg/m²/Earth-yr cap benchmark on `REF_CELL_AREA_M2`).
pub fn apply_glowcap_rates(sc: &mut SpeciesConfig, clocks: EcologyClocks) {
    let p_ratio = clocks.p_world / P_BIOMASS_REF;
    let yr_scale = clocks.bio_year_s / EcologyClocks::DEFAULT.bio_year_s;
    let cap_rate_ref = (0.20 * P_BIOMASS_REF * REF_CELL_AREA_M2) / (sc.wood_max * clocks.bio_year_s);
    sc.foliage_rate = cap_rate_ref * p_ratio;
    sc.maintenance = 0.08 * cap_rate_ref;
    sc.senescence = leaf_senescence(clocks, 30.0);
    sc.wood_rate = 0.002 * p_ratio / yr_scale;
    sc.substrate_uptake_per_s = 0.02 * p_ratio / yr_scale;
    sc.propagule_rate = 0.005 * sc.wood_max * p_ratio / yr_scale;
    if (yr_scale - 1.0).abs() > 1e-12 {
        sc.seed_max_age_s *= yr_scale;
        sc.seed_attrition_per_s = if sc.seed_max_age_s > 0.0 { 1.0 / sc.seed_max_age_s } else { 0.0 };
    }
}

/// **The mycelium's rates and times from the world day** (MYC-FIELD,
/// `design/glowcap-troops-plan-2026-12-14.md`, the knob table): each a share per world day
/// over `day_s`, so a day is the same story at any day length. At the 720 s day these are
/// the plan's per-second values.
pub fn apply_mycelium_rates(mc: &mut crate::MyceliumConfig, clocks: EcologyClocks) {
    let day = if clocks.day_s > 0.0 { clocks.day_s } else { EcologyClocks::DEFAULT.day_s };
    // Doubles in 173 s (a quarter day) on wet ground: an inoculated face fills in about a day.
    mc.growth_per_s = 2.88 / day;
    // 14 % of the mycelium a day.
    mc.upkeep_per_s = 0.144 / day;
    // A wet network sends a quarter of its mass a day to its store.
    mc.fruit_per_s = 0.252 / day;
    // Pays upkeep, fruiting and full growth at the yield: (0.144 + 0.252 + 2.88) / 0.4, a day.
    mc.uptake_per_s = 8.64 / day;
    // Pays upkeep and fruiting at darkness 0.5 and wetness 0.6, with a little to spread.
    mc.seep_per_s = 1.44 / day;
    // A front of about 0.37 m a day on wet ground.
    mc.spread_per_s = 0.576 / day;
    // Bone dry in shade: half gone in 3 days (ln 2 / 3 a day).
    mc.dry_death_per_s = std::f64::consts::LN_2 / 3.0 / day;
    // Dry open meadow (sun 0.52): half gone in half a day with the shade rate.
    mc.sun_death_per_s = 2.16 / day;
    // Mycelium over its capacity follows its food down in minutes.
    mc.over_death_per_s = 1.44 / day;
    // Three game hours of wet ground before a flush; up within a night; one day; gone in
    // minutes.
    mc.flush_wet_s = day / 8.0;
    mc.troop_rise_s = day / 6.0;
    mc.troop_life_s = day;
    mc.troop_fade_s = day / 8.0;
}

/// Derive latticevine face assimilation, leaf upkeep, regrowth, nectar, and fruit rates from `clocks`.
pub fn apply_vine_rates(vc: &mut VineConfig, clocks: EcologyClocks) {
    let photo_yr_s = clocks.photo_year_s();
    let active_yr_s = clocks.active_year_s();
    let npp_yr = 1.0 * clocks.p_world * REF_CELL_AREA_M2;
    let npp_ref = 1.0 * P_BIOMASS_REF * REF_CELL_AREA_M2;

    vc.assimilation = (1.25 * npp_yr) / photo_yr_s;
    vc.leaf_upkeep = (0.20 * 1.25 * npp_ref) / active_yr_s;
    vc.regrow_rate = (1.20 * vc.assimilation) / vc.leaf_mass;
    vc.nectar_per_face_s = (0.025 * clocks.p_world * REF_CELL_AREA_M2) / clocks.bio_year_s;
    vc.fruit_per_face_s = (0.18 * clocks.p_world * REF_CELL_AREA_M2) / clocks.bio_year_s;
}

/// Glassfilm aquatic growth rate (`/s`) at `clocks` (0.60 kg/m²/Earth-yr periphyton benchmark).
pub fn film_growth_per_s(clocks: EcologyClocks) -> f64 {
    let cap = film_capacity_per_m2();
    (0.60 * clocks.p_world) / (0.25 * cap * clocks.photo_year_s())
}

/// Periphyton standing capacity (`kg dry / m²`) anchored at [`P_BIOMASS_REF`].
pub fn film_capacity_per_m2() -> f64 {
    0.08 * P_BIOMASS_REF.powf(0.35)
}

/// Land-side glassfilm growth rate (`/s`), one third of aquatic growth.
pub fn film_land_growth_per_s(clocks: EcologyClocks) -> f64 {
    film_growth_per_s(clocks) / 3.0
}

/// Derive litter/wood decomposition and glassfilm rates on `fc` from `clocks`, keeping
/// `carrion_decomposition` at the hand-set real-time scavenging constant.
pub fn apply_film_and_decomp(fc: &mut FloraConfig, clocks: EcologyClocks) {
    fc.decomposition = 365.0 / (30.0 * clocks.bio_year_s);
    fc.wood_decomposition = 1.0 / clocks.bio_year_s;
    fc.carrion_decomposition = CARRION_DECOMPOSITION_PER_S;

    let cap = film_capacity_per_m2();
    let growth = film_growth_per_s(clocks);
    fc.film_capacity_per_m2 = cap;
    fc.film_growth_per_s = growth;
    // 15:1 growth-to-upkeep ratio preserves the 2.2 m open-water light floor.
    fc.film_maintenance_per_s = growth / 15.0;
    fc.film_land_growth_per_s = growth / 3.0;
    fc.film_land_capacity_per_m2 = 0.5 * cap;
    fc.film_land_capacity_wet_per_m2 = cap;
    fc.film_seed_per_m2 = 0.5 * cap;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Doubling `p_world` doubles photosynthetic rates, a plant's basal upkeep (the light rule,
    /// Wrysk 2026-12-14: upkeep is derived at the productivity income is), film growth,
    /// latticevine growth/crops, and glowcap regrowth while leaving the glowcap's and the
    /// latticevine's upkeep, leaf senescence, standing masses, carrion decay, and TURF-FIX
    /// transpiration untouched.
    #[test]
    fn p_world_scales_production_and_plant_upkeep_without_moving_senescence_or_transpiration() {
        let base = FloraConfig::derived(EcologyClocks::DEFAULT);
        let fast = FloraConfig::derived(EcologyClocks {
            p_world: 2.0 * EcologyClocks::DEFAULT.p_world,
            ..EcologyClocks::DEFAULT
        });

        for sp in Species::ALL {
            let a = base.species(sp);
            let b = fast.species(sp);
            assert_eq!(a.wood_max, b.wood_max, "{sp:?} wood_max");
            assert_eq!(a.alpha, b.alpha, "{sp:?} alpha");
            assert_eq!(a.transpiration_m_per_s, b.transpiration_m_per_s, "{sp:?} TURF-FIX transpiration");
            if photo_spec(sp).is_some() {
                assert!((b.maintenance / a.maintenance - 2.0).abs() <= 1e-12, "{sp:?} maintenance doubles");
            } else {
                assert!((b.maintenance - a.maintenance).abs() <= 1e-12, "{sp:?} glowcap maintenance invariant");
            }
            assert!((b.senescence - a.senescence).abs() <= 1e-12, "{sp:?} senescence invariant");
            assert!((b.foliage_rate / a.foliage_rate - 2.0).abs() <= 1e-12, "{sp:?} foliage_rate doubles");
            assert!((b.wood_rate / a.wood_rate - 2.0).abs() <= 1e-12, "{sp:?} wood_rate doubles");
            if photo_spec(sp).is_some() {
                assert!((b.assimilation / a.assimilation - 2.0).abs() <= 1e-12, "{sp:?} assimilation doubles");
            }
            if a.fruit_per_s > 0.0 {
                assert!((b.fruit_per_s / a.fruit_per_s - 2.0).abs() <= 1e-12, "{sp:?} fruit_per_s doubles");
                assert_eq!(a.fruit_cap, b.fruit_cap, "{sp:?} fruit_cap anchored");
            }
            if a.nectar_per_s > 0.0 {
                assert!((b.nectar_per_s / a.nectar_per_s - 2.0).abs() <= 1e-12, "{sp:?} nectar_per_s doubles");
                assert_eq!(a.nectar_cap, b.nectar_cap, "{sp:?} nectar_cap anchored");
            }
        }
        assert!((fast.film_growth_per_s / base.film_growth_per_s - 2.0).abs() <= 1e-12);
        assert!((fast.film_growth_per_s / fast.film_maintenance_per_s - 15.0).abs() <= 1e-12);
        assert!((fast.latticevine.assimilation / base.latticevine.assimilation - 2.0).abs() <= 1e-12);
        assert!((fast.latticevine.leaf_upkeep - base.latticevine.leaf_upkeep).abs() <= 1e-12);
        assert_eq!(fast.carrion_decomposition, base.carrion_decomposition);
    }

    /// **The light rule's upkeep, by hand** (Wrysk 2026-12-14): at the default clocks a
    /// photosynthetic species' basal upkeep is derived at `p_world` = 18 where it was derived
    /// at [`P_BIOMASS_REF`] = 3, so six times what it was. Lanternberry by hand: grown crown
    /// radius 0.4375 m (footprint pi 0.4375^2 = 0.6013 m^2), NPP 1.2 kg/m^2/yr, basal share
    /// 0.10, build 0.2, so its basal respiration at P is `0.10 * P * 1.2 * 0.6013 * 1.2 / 0.9`
    /// kg/yr, over the active year `28,800 * (0.67 + 0.11 * 0.33)` s and its `wood_max` 0.069.
    #[test]
    fn plant_upkeep_is_derived_at_the_worlds_productivity() {
        let clocks = EcologyClocks::DEFAULT;
        let fc = FloraConfig::derived(clocks);
        for sp in Species::ALL {
            let Some(spec) = photo_spec(sp) else { continue };
            let sc = fc.species(sp);
            let old = photo_maintenance(sc, spec, clocks, P_BIOMASS_REF);
            assert!((sc.maintenance / old - 6.0).abs() <= 1e-12, "{sp:?}: {} against {old}", sc.maintenance);
            // The save's old default, retired, is that value to the bit: a save made before
            // the rule loads at the new upkeep.
            assert_eq!(Some(old.to_bits()), crate::registry::retired_maintenance(sp).map(f64::to_bits), "{sp:?}");
        }
        let sc = fc.species(Species::Lanternberry);
        let area = std::f64::consts::PI * 0.4375 * 0.4375;
        let by_hand = 0.10 * 18.0 * 1.2 * area * 1.2 / 0.9 / (28_800.0 * (0.67 + 0.11 * 0.33) * 0.069);
        assert_eq!((sc.crown_radius_m[1], sc.build, sc.wood_max), (0.4375, 0.2, 0.069), "fixture: the lanternberry worked above");
        assert!((sc.maintenance / by_hand - 1.0).abs() <= 1e-12, "{} against {by_hand}", sc.maintenance);
    }

    /// Doubling `bio_year_s` halves every biological-year per-second plant and decay rate while
    /// keeping real-time carrion scavenging decay and TURF-FIX transpiration invariant.
    #[test]
    fn bio_year_scales_all_plant_and_litter_rates_inversely() {
        let base = FloraConfig::derived(EcologyClocks::DEFAULT);
        let slow = FloraConfig::derived(EcologyClocks {
            bio_year_s: 2.0 * EcologyClocks::DEFAULT.bio_year_s,
            ..EcologyClocks::DEFAULT
        });

        for sp in Species::ALL {
            let a = base.species(sp);
            let b = slow.species(sp);
            assert!((b.maintenance / a.maintenance - 0.5).abs() <= 1e-12, "{sp:?} maintenance halves");
            assert!((b.senescence / a.senescence - 0.5).abs() <= 1e-12, "{sp:?} senescence halves");
            assert!((b.foliage_rate / a.foliage_rate - 0.5).abs() <= 1e-12, "{sp:?} foliage_rate halves");
            assert!((b.wood_rate / a.wood_rate - 0.5).abs() <= 1e-12, "{sp:?} wood_rate halves");
            assert!((b.propagule_rate / a.propagule_rate - 0.5).abs() <= 1e-12, "{sp:?} propagule_rate halves");
            assert!((b.seed_max_age_s / a.seed_max_age_s - 2.0).abs() <= 1e-12, "{sp:?} seed_max_age doubles");
            if photo_spec(sp).is_some() {
                assert!((b.assimilation / a.assimilation - 0.5).abs() <= 1e-12, "{sp:?} assimilation halves");
            }
            if a.fruit_per_s > 0.0 {
                assert!((b.fruit_cap - a.fruit_cap).abs() <= 1e-12, "{sp:?} fruit_cap invariant");
                assert!((b.fruit_per_s / a.fruit_per_s - 0.5).abs() <= 1e-12, "{sp:?} fruit_per_s halves");
            }
            if a.nectar_per_s > 0.0 {
                assert!((b.nectar_cap - a.nectar_cap).abs() <= 1e-12, "{sp:?} nectar_cap invariant");
                assert!((b.nectar_per_s / a.nectar_per_s - 0.5).abs() <= 1e-12, "{sp:?} nectar_per_s halves");
            }
            assert_eq!(a.transpiration_m_per_s, b.transpiration_m_per_s);
        }
        assert!((slow.decomposition / base.decomposition - 0.5).abs() <= 1e-12);
        assert!((slow.wood_decomposition / base.wood_decomposition - 0.5).abs() <= 1e-12);
        assert!((slow.film_growth_per_s / base.film_growth_per_s - 0.5).abs() <= 1e-12);
        assert!((slow.film_growth_per_s / slow.film_maintenance_per_s - 15.0).abs() <= 1e-12);
        assert_eq!(slow.carrion_decomposition, base.carrion_decomposition);
    }
}
