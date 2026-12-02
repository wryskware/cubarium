//! **Stage B ecology blueprint on paper**, checked directly through [`crate::lint::audit_params`]
//! and the sim's own [`crate::fauna::laws`] without modifying any sim default, registry row,
//! save format, or simulation law.
//!
//! Builds in-memory [`Params`] on a 512×512 @ 0.125 m (0.41 ha, World 5) footprint for three
//! candidate settings — all using **`1 org = 1 kg dry`** and an explicit world plant
//! productivity multiplier **`P_world`** (relative to Earth tropical/subtropical NPP per m²):
//!
//! 1. [`BlueprintSetting::FixedStatusQuo`] — Today's split clocks (animal metabolism on
//!    `K_day = 12×`, plants/seasons/lifespans on `K_year = 876×`, 10 h year), with units
//!    unified to `1 kg dry` and confirmed outliers (N-limitation, slow juvenile maturation,
//!    starvation-proof reserves, excessive gestation draw) repaired.
//! 2. [`BlueprintSetting::Unified365x`] — One biological clock `K_bio = 365×` (24 h year =
//!    12 game days), symmetric `night_clock_scale = K_day / K_bio = 12 / 365`, hydrology
//!    kept on `K_day = 12×` (`Water::DEFAULT` + TURF-FIX `48 mm/game-day`).
//! 3. [`BlueprintSetting::Unified876x`] — One biological clock `K_bio = 876×` (10 h year =
//!    5 game days), symmetric `night_clock_scale = K_day / K_bio = 12 / 876`, hydrology
//!    kept on `K_day = 12×`.

use std::f64::consts::PI;
use std::fmt::Write as _;

use cubarium_voxel::recipe::Water;
use cubarium_voxel::weather::NATURE_DAY_S;
use cubarium_voxel_fauna::{BirthMode, Food, Founder};
use cubarium_voxel_flora::{FloraConfig, Species};
use cubarium_voxel_sim::params::Params;

use crate::lint::{self, AuditReport, display_founder};

const WORLD_W: u32 = 512;
const WORLD_H: u32 = 256;
const WORLD_D: u32 = 512;
const VOXEL_M: f64 = 0.125;
const REF_VOXEL_M: f64 = 0.25;
const DAY_MIN: f64 = 120.0;
const DAY_S: f64 = DAY_MIN * 60.0; // 7,200 s
const DAYLIGHT: f64 = 0.67;
const K_DAY: f64 = NATURE_DAY_S / DAY_S; // 12.0

/// The three candidate ecology settings compared in Stage B.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlueprintSetting {
    FixedStatusQuo,
    Unified365x,
    Unified876x,
}

impl BlueprintSetting {
    pub const ALL: [BlueprintSetting; 3] = [
        BlueprintSetting::FixedStatusQuo,
        BlueprintSetting::Unified365x,
        BlueprintSetting::Unified876x,
    ];

    pub fn code(self) -> &'static str {
        match self {
            BlueprintSetting::FixedStatusQuo => "S1",
            BlueprintSetting::Unified365x => "S2",
            BlueprintSetting::Unified876x => "S3",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            BlueprintSetting::FixedStatusQuo => "S1: Fixed Status Quo (day metab, 10h yr)",
            BlueprintSetting::Unified365x => "S2: Unified Bio-Clock 365x (24h yr)",
            BlueprintSetting::Unified876x => "S3: Unified Bio-Clock 876x (10h yr)",
        }
    }

    /// World days per season-cycle year.
    pub fn year_days(self) -> f64 {
        match self {
            BlueprintSetting::FixedStatusQuo => 5.0,
            BlueprintSetting::Unified365x => 12.0,
            BlueprintSetting::Unified876x => 5.0,
        }
    }

    /// Plant / season biological clock multiplier over nature.
    pub fn k_year(self) -> f64 {
        (365.0 * NATURE_DAY_S) / (self.year_days() * DAY_S)
    }

    /// Recommended explicit plant productivity multiplier (`P_world`) targeting World 5
    /// populations (~65 frondgrazers, 4-8 veilhounds, 2-6 loftstriders, 30-40 seedporters).
    pub fn default_p_world(self) -> f64 {
        match self {
            BlueprintSetting::FixedStatusQuo => 0.5,
            BlueprintSetting::Unified365x => 15.0,
            BlueprintSetting::Unified876x => 15.0,
        }
    }
}

struct PlantSpec {
    species: Species,
    /// Mature standing leaf biomass per m² of crown/face footprint (kg dry / m²).
    leaf_kg_per_m2: f64,
    /// Mature leaf-to-wood ratio (`P_max / W_max`).
    alpha: f64,
    /// Real Earth tropical/subtropical foliage NPP (kg dry / m² / Earth-year).
    earth_npp_kg_m2_yr: f64,
    /// Biological leaf lifespan (Earth-days).
    leaf_life_bio_days: f64,
    /// Tissue mineral/N fraction.
    n_tissue: f64,
    /// Earth fruit dry production per m² of shrub crown (kg dry / m² / Earth-year).
    earth_fruit_kg_m2_yr: f64,
    /// Earth nectar dry sugar production per m² of crown (kg dry / m² / Earth-year).
    earth_nectar_kg_m2_yr: f64,
    /// Fruit / nectar mineral fraction (repaired for realistic seed/pollen-bearing diets).
    fruit_mineral: f64,
    nectar_mineral: f64,
}

const PLANTS: &[PlantSpec] = &[
    PlantSpec {
        species: Species::Bloomcrown,
        leaf_kg_per_m2: 0.24,
        alpha: 2.0,
        earth_npp_kg_m2_yr: 1.2,
        leaf_life_bio_days: 90.0,
        n_tissue: 0.030,
        earth_fruit_kg_m2_yr: 0.16,
        earth_nectar_kg_m2_yr: 0.030,
        fruit_mineral: 0.030,
        nectar_mineral: 0.015,
    },
    PlantSpec {
        species: Species::Umbrellafrond,
        leaf_kg_per_m2: 0.24,
        alpha: 2.0,
        earth_npp_kg_m2_yr: 1.0,
        leaf_life_bio_days: 90.0,
        n_tissue: 0.028,
        earth_fruit_kg_m2_yr: 0.0,
        earth_nectar_kg_m2_yr: 0.0,
        fruit_mineral: 0.030,
        nectar_mineral: 0.015,
    },
    PlantSpec {
        species: Species::Springturf,
        leaf_kg_per_m2: 0.25,
        alpha: 3.5,
        earth_npp_kg_m2_yr: 1.5,
        leaf_life_bio_days: 30.0,
        n_tissue: 0.030,
        earth_fruit_kg_m2_yr: 0.0,
        earth_nectar_kg_m2_yr: 0.0,
        fruit_mineral: 0.030,
        nectar_mineral: 0.015,
    },
    PlantSpec {
        species: Species::Stonecushion,
        leaf_kg_per_m2: 0.65,
        alpha: 3.0,
        earth_npp_kg_m2_yr: 0.35,
        leaf_life_bio_days: 365.0,
        n_tissue: 0.025,
        earth_fruit_kg_m2_yr: 0.0,
        earth_nectar_kg_m2_yr: 0.0,
        fruit_mineral: 0.030,
        nectar_mineral: 0.015,
    },
    PlantSpec {
        species: Species::Velvetpad,
        leaf_kg_per_m2: 0.27,
        alpha: 2.0,
        earth_npp_kg_m2_yr: 0.50,
        leaf_life_bio_days: 365.0,
        n_tissue: 0.028,
        earth_fruit_kg_m2_yr: 0.0,
        earth_nectar_kg_m2_yr: 0.0,
        fruit_mineral: 0.030,
        nectar_mineral: 0.015,
    },
    PlantSpec {
        species: Species::Glowcap,
        leaf_kg_per_m2: 0.06,
        alpha: 0.6,
        earth_npp_kg_m2_yr: 0.20, // fruiting cap production on damp shaded sites
        leaf_life_bio_days: 30.0,
        n_tissue: 0.045,
        earth_fruit_kg_m2_yr: 0.0,
        earth_nectar_kg_m2_yr: 0.0,
        fruit_mineral: 0.030,
        nectar_mineral: 0.015,
    },
    PlantSpec {
        species: Species::Vaulttree,
        leaf_kg_per_m2: 0.32,
        alpha: 0.85,
        earth_npp_kg_m2_yr: 1.6,
        leaf_life_bio_days: 90.0,
        n_tissue: 0.030,
        earth_fruit_kg_m2_yr: 0.04,
        earth_nectar_kg_m2_yr: 0.0,
        fruit_mineral: 0.030,
        nectar_mineral: 0.015,
    },
    PlantSpec {
        species: Species::Lanternberry,
        leaf_kg_per_m2: 0.35,
        alpha: 2.5,
        earth_npp_kg_m2_yr: 1.2,
        leaf_life_bio_days: 90.0,
        n_tissue: 0.030,
        earth_fruit_kg_m2_yr: 0.22,
        earth_nectar_kg_m2_yr: 0.015,
        fruit_mineral: 0.030,
        nectar_mineral: 0.015,
    },
    PlantSpec {
        species: Species::Siphonreed,
        leaf_kg_per_m2: 0.34,
        alpha: 1.5,
        earth_npp_kg_m2_yr: 2.0,
        leaf_life_bio_days: 90.0,
        n_tissue: 0.028,
        earth_fruit_kg_m2_yr: 0.0,
        earth_nectar_kg_m2_yr: 0.0,
        fruit_mineral: 0.030,
        nectar_mineral: 0.015,
    },
];

#[derive(Clone, Copy)]
enum Thermo {
    Endotherm,
    Ectotherm,
    /// Heterothermic moth: ectotherm-like perched resting rate with higher flight motor cost.
    Moth,
}

struct AnimalSpec {
    founder: Founder,
    thermo: Thermo,
    /// Real physical adult dry body mass (kg dry, ~0.30 × wet kg from hull geometry).
    dry_kg: f64,
    /// Birth/hatching body fraction of adult (`body_min / body_max`).
    birth_min_frac: f64,
    /// Breeding threshold fraction of adult (`birth_body / body_max`).
    breed_frac: f64,
    /// Kleiber resting specific BMR (kg dry food-eq / kg dry body / Earth-day).
    bmr_per_earth_day: f64,
    /// Full-cruise motor respiration / basal awake maintenance.
    motor_ratio: f64,
    /// Setting 1 (day-clock) daily awake upkeep fraction per game day.
    s1_upkeep_per_day: f64,
    /// Setting 1 median lifespan (real hours).
    s1_lifespan_h: f64,
    /// Unified-clock biological median lifespan (Earth-years).
    uni_lifespan_yr: f64,
    /// Reserve + fuel capacity fractions (`reserve_cap`, `fuel_cap`) in S1 vs unified clocks.
    s1_res_fuel: (f64, f64),
    uni_res_fuel: (f64, f64),
    /// Stomach capacity fraction `k` and Kleiber juvenile exponent.
    stomach_k: f64,
    gut_mass_exp: f64,
    /// Target energy-absorption scope (`gut_ceiling / awake_upkeep`).
    target_scope_e: f64,
    /// Primary food assimilation yield & protein digestibility.
    primary_yield: f64,
    primary_protein_dig: f64,
    /// Target structural growth time from `body_min` to `body_max` as a share of median lifespan.
    growth_cap_share_of_life: f64,
}

const ANIMALS: &[AnimalSpec] = &[
    AnimalSpec {
        founder: Founder::Bellwing,
        thermo: Thermo::Moth,
        dry_kg: 0.003,
        birth_min_frac: 0.10,
        breed_frac: 0.50,
        bmr_per_earth_day: 0.045,
        motor_ratio: 3.0,
        s1_upkeep_per_day: 0.15,
        s1_lifespan_h: 12.0,
        uni_lifespan_yr: 0.25,
        s1_res_fuel: (0.20, 0.10),
        uni_res_fuel: (0.30, 0.15),
        stomach_k: 0.03,
        gut_mass_exp: 0.65,
        target_scope_e: 10.0,
        primary_yield: 0.90,
        primary_protein_dig: 0.85,
        growth_cap_share_of_life: 0.20,
    },
    AnimalSpec {
        founder: Founder::RippleSnail,
        thermo: Thermo::Ectotherm,
        dry_kg: 0.040,
        birth_min_frac: 0.12,
        breed_frac: 0.40,
        bmr_per_earth_day: 0.012,
        motor_ratio: 1.0,
        s1_upkeep_per_day: 0.04,
        s1_lifespan_h: 24.0,
        uni_lifespan_yr: 1.5,
        s1_res_fuel: (0.20, 0.10),
        uni_res_fuel: (0.30, 0.15),
        stomach_k: 0.02,
        gut_mass_exp: 0.55,
        target_scope_e: 7.0,
        primary_yield: 0.50,
        primary_protein_dig: 0.75,
        growth_cap_share_of_life: 0.22,
    },
    AnimalSpec {
        founder: Founder::Blind,
        thermo: Thermo::Ectotherm,
        dry_kg: 0.120,
        birth_min_frac: 0.12,
        breed_frac: 0.40,
        bmr_per_earth_day: 0.009,
        motor_ratio: 1.0,
        s1_upkeep_per_day: 0.05,
        s1_lifespan_h: 24.0,
        uni_lifespan_yr: 1.5,
        s1_res_fuel: (0.20, 0.10),
        uni_res_fuel: (0.30, 0.15),
        stomach_k: 0.025,
        gut_mass_exp: 0.55,
        target_scope_e: 7.0,
        primary_yield: 0.50,
        primary_protein_dig: 0.75,
        growth_cap_share_of_life: 0.22,
    },
    AnimalSpec {
        founder: Founder::Capgnawer,
        thermo: Thermo::Ectotherm,
        dry_kg: 0.180,
        birth_min_frac: 0.12,
        breed_frac: 0.40,
        bmr_per_earth_day: 0.008,
        motor_ratio: 1.0,
        s1_upkeep_per_day: 0.05,
        s1_lifespan_h: 24.0,
        uni_lifespan_yr: 1.5,
        s1_res_fuel: (0.20, 0.10),
        uni_res_fuel: (0.30, 0.15),
        stomach_k: 0.025,
        gut_mass_exp: 0.55,
        target_scope_e: 7.0,
        primary_yield: 0.50,
        primary_protein_dig: 0.75,
        growth_cap_share_of_life: 0.22,
    },
    AnimalSpec {
        founder: Founder::Seedporter,
        thermo: Thermo::Endotherm,
        dry_kg: 0.450,
        birth_min_frac: 0.10,
        breed_frac: 0.60,
        bmr_per_earth_day: 0.045,
        motor_ratio: 0.8,
        s1_upkeep_per_day: 0.10,
        s1_lifespan_h: 32.0,
        uni_lifespan_yr: 3.0,
        s1_res_fuel: (0.18, 0.07),
        uni_res_fuel: (0.25, 0.10),
        stomach_k: 0.05,
        gut_mass_exp: 0.75,
        target_scope_e: 7.0,
        primary_yield: 0.65,
        primary_protein_dig: 0.80,
        growth_cap_share_of_life: 0.25,
    },
    AnimalSpec {
        founder: Founder::Lanternjaw,
        thermo: Thermo::Ectotherm,
        dry_kg: 0.900,
        birth_min_frac: 0.05,
        breed_frac: 0.35,
        bmr_per_earth_day: 0.006,
        motor_ratio: 1.0,
        s1_upkeep_per_day: 0.07,
        s1_lifespan_h: 24.0,
        uni_lifespan_yr: 2.0,
        s1_res_fuel: (0.25, 0.10),
        uni_res_fuel: (0.35, 0.15),
        stomach_k: 0.15,
        gut_mass_exp: 0.65,
        target_scope_e: 8.0,
        primary_yield: 0.75,
        primary_protein_dig: 0.90,
        growth_cap_share_of_life: 0.25,
    },
    AnimalSpec {
        founder: Founder::Browser,
        thermo: Thermo::Endotherm,
        dry_kg: 5.500,
        birth_min_frac: 0.10,
        breed_frac: 0.60,
        bmr_per_earth_day: 0.027,
        motor_ratio: 0.8,
        s1_upkeep_per_day: 0.08,
        s1_lifespan_h: 24.0,
        uni_lifespan_yr: 3.0,
        s1_res_fuel: (0.18, 0.07),
        uni_res_fuel: (0.25, 0.10),
        stomach_k: 0.06,
        gut_mass_exp: 0.75,
        target_scope_e: 7.0,
        primary_yield: 0.45,
        primary_protein_dig: 0.70,
        growth_cap_share_of_life: 0.25,
    },
    AnimalSpec {
        founder: Founder::Chorister,
        thermo: Thermo::Endotherm,
        dry_kg: 7.500,
        birth_min_frac: 0.09,
        breed_frac: 0.60,
        bmr_per_earth_day: 0.025,
        motor_ratio: 1.0,
        s1_upkeep_per_day: 0.10,
        s1_lifespan_h: 24.0,
        uni_lifespan_yr: 3.0,
        s1_res_fuel: (0.20, 0.10),
        uni_res_fuel: (0.30, 0.15),
        stomach_k: 0.20,
        gut_mass_exp: 0.65,
        target_scope_e: 9.0,
        primary_yield: 0.82,
        primary_protein_dig: 0.90,
        growth_cap_share_of_life: 0.22,
    },
    AnimalSpec {
        founder: Founder::Loftstrider,
        thermo: Thermo::Endotherm,
        dry_kg: 36.000,
        birth_min_frac: 0.10,
        breed_frac: 0.60,
        bmr_per_earth_day: 0.017,
        motor_ratio: 0.8,
        s1_upkeep_per_day: 0.05,
        s1_lifespan_h: 48.0,
        uni_lifespan_yr: 6.0,
        s1_res_fuel: (0.20, 0.10),
        uni_res_fuel: (0.28, 0.12),
        stomach_k: 0.06,
        gut_mass_exp: 0.75,
        target_scope_e: 7.0,
        primary_yield: 0.45,
        primary_protein_dig: 0.70,
        growth_cap_share_of_life: 0.25,
    },
    AnimalSpec {
        founder: Founder::Colonist,
        thermo: Thermo::Endotherm,
        dry_kg: 5.000,
        birth_min_frac: 0.10,
        breed_frac: 0.60,
        bmr_per_earth_day: 0.028,
        motor_ratio: 0.8,
        s1_upkeep_per_day: 0.08,
        s1_lifespan_h: 48.0,
        uni_lifespan_yr: 5.0,
        s1_res_fuel: (0.18, 0.07),
        uni_res_fuel: (0.25, 0.10),
        stomach_k: 0.05,
        gut_mass_exp: 0.75,
        target_scope_e: 7.0,
        primary_yield: 0.70,
        primary_protein_dig: 0.85,
        growth_cap_share_of_life: 0.25,
    },
];

/// Build a complete, internally consistent [`Params`] for a Stage B candidate setting
/// with explicit plant productivity multiplier `p_world` (relative to Earth NPP per m²).
/// Does not mutate any global or code default.
pub fn build_params(setting: BlueprintSetting, p_world: f64) -> Params {
    let mut p = Params::defaults();
    let year_days = setting.year_days();
    let year_s = year_days * DAY_S;
    let k_year = setting.k_year();
    let sun_up_s = DAY_S * DAYLIGHT;
    let night_s = DAY_S * (1.0 - DAYLIGHT);
    let pnf = match setting {
        BlueprintSetting::FixedStatusQuo => 0.05,
        BlueprintSetting::Unified365x | BlueprintSetting::Unified876x => K_DAY / k_year,
    };
    let eff_day_s = sun_up_s + night_s * pnf;
    // Effective active seconds per biological day (365 bio-days = 1 year).
    let bio_day_eff_s = (year_days * eff_day_s) / 365.0;

    // World: World 5 512x512 @ 0.125 m geometry, hydrology kept on K_day = 12x (Water::DEFAULT).
    p.world.width = WORLD_W;
    p.world.height = WORLD_H;
    p.world.depth = WORLD_D;
    p.world.voxel_m = VOXEL_M;
    Water::DEFAULT.cycle_into(&mut p.world);
    p.world.day.length_min = DAY_MIN;
    p.world.day.daylight = DAYLIGHT;
    p.world.day.plant_night_factor = pnf;
    p.world.climate.dry_season = true;
    p.world.climate.dry_season_every_days = year_days;
    p.world.climate.dry_season_len_days = 1.0;

    // Flora: 1 org = 1 kg dry everywhere (foliage_kg_per_unit = 1.0), TURF-FIX transpiration untouched.
    let face_area = VOXEL_M * VOXEL_M;
    p.flora = FloraConfig::default();
    for spec in PLANTS {
        let sc = p.flora.species_mut(spec.species);
        let area_m2 = if sc.ground_cover {
            face_area
        } else {
            (PI * sc.crown_radius_m[1] * sc.crown_radius_m[1]).max(face_area)
        };
        let p_max = spec.leaf_kg_per_m2 * area_m2;
        let w_max = p_max / spec.alpha;
        sc.foliage_kg_per_unit = 1.0;
        sc.alpha = spec.alpha;
        sc.wood_max = w_max;
        sc.n_tissue = spec.n_tissue;
        sc.fruit_mineral_fraction = spec.fruit_mineral;
        sc.nectar_mineral_fraction = spec.nectar_mineral;

        // Senescence from real biological leaf lifespan on the plant clock.
        sc.senescence = 1.0 / (spec.leaf_life_bio_days * bio_day_eff_s);

        // Target daily NPP per plant in kg dry / game-day from Earth NPP * P_world.
        let target_npp_day = (spec.earth_npp_kg_m2_yr * p_world / year_days) * area_m2;
        if spec.species == Species::Glowcap {
            // Saprotroph cap production rate.
            sc.foliage_rate = target_npp_day / (w_max * DAY_S);
            sc.maintenance = 0.08 * sc.foliage_rate;
            sc.transpiration_m_per_s = 0.0;
        } else {
            // Plant respiration ~ 25% of GPP -> GPP = (1 + build) * NPP / 0.75.
            let gpp_day = target_npp_day * (1.0 + sc.build) / 0.75;
            let resp_day = 0.25 * gpp_day;
            sc.assimilation = gpp_day / (p_max * sun_up_s);
            sc.maintenance = resp_day / (w_max * eff_day_s);
            // Cap dark-respiration night drain cleanly by holding sufficient reserve_cap.
            let night_drain_frac = sc.maintenance * pnf * night_s;
            sc.reserve_cap = sc.reserve_cap.max(night_drain_frac * 15.0).max(0.20);
            // Foliage regrowth ceiling at 1.5x steady-state NPP so grazed canopies recover.
            sc.foliage_rate = (1.5 * target_npp_day) / (w_max * sun_up_s);
            sc.wood_rate = 0.25 * sc.foliage_rate;
            // Keep TURF-FIX approved 48 mm/game-day closed-canopy transpiration untouched.
            sc.transpiration_m_per_s = 0.048 / DAY_S;
        }

        // Fruit & nectar in kg dry from Earth benchmarks * P_world.
        if spec.earth_fruit_kg_m2_yr > 0.0 {
            let fruit_day = (spec.earth_fruit_kg_m2_yr * p_world / year_days) * area_m2;
            let cyc = (sc.fruit_rest_s + sc.flower_s + sc.fruit_drop_s).max(DAY_S);
            let per_crop = fruit_day * (cyc / DAY_S);
            sc.fruit_cap = per_crop;
            sc.fruit_per_s = per_crop / (sc.fruit_drop_s.max(600.0) * DAYLIGHT);
        } else {
            sc.fruit_cap = 0.0;
            sc.fruit_per_s = 0.0;
        }
        if spec.earth_nectar_kg_m2_yr > 0.0 {
            let nectar_day = (spec.earth_nectar_kg_m2_yr * p_world / year_days) * area_m2;
            let flower_sh = if sc.flower_s > 0.0 {
                sc.flower_s / (sc.fruit_rest_s + sc.flower_s + sc.fruit_drop_s).max(1.0)
            } else {
                1.0
            };
            sc.nectar_per_s = nectar_day / (sun_up_s * flower_sh.max(0.05));
            sc.nectar_cap = (nectar_day * 0.5).max(sc.nectar_per_s * 600.0);
        } else {
            sc.nectar_cap = 0.0;
            sc.nectar_per_s = 0.0;
        }
    }

    // Latticevine: authored on reference 0.25 m voxel (rescaled by area in flora_for_world()).
    let ref_area = REF_VOXEL_M * REF_VOXEL_M;
    let lv_leaf_ref = 0.20 * ref_area; // 0.20 kg dry/m2 leaf cover
    let lv_npp_day_ref = (1.0 * p_world / year_days) * ref_area;
    p.flora.latticevine.leaf_mass = lv_leaf_ref;
    p.flora.latticevine.runner_mass = 0.5 * lv_leaf_ref;
    p.flora.latticevine.leaf_upkeep = (0.25 * lv_npp_day_ref) / eff_day_s;
    p.flora.latticevine.assimilation = (1.25 * lv_npp_day_ref) / sun_up_s;
    p.flora.latticevine.regrow_rate = (1.5 * lv_npp_day_ref) / (lv_leaf_ref * sun_up_s);
    p.flora.latticevine.fruit_per_face_s = (0.18 * p_world / year_days) * ref_area / DAY_S;
    p.flora.latticevine.nectar_per_face_s = (0.025 * p_world / year_days) * ref_area / DAY_S;

    // Glassfilm (aquatic biofilm): 0.6 kg dry / m2 / Earth-yr * P_world.
    let film_npp_m2_day = 0.60 * p_world / year_days;
    p.flora.film_capacity_per_m2 = 0.08 * p_world.powf(0.35);
    p.flora.film_growth_per_s =
        film_npp_m2_day / (0.25 * p.flora.film_capacity_per_m2 * sun_up_s);
    p.flora.film_n_tissue = 0.045;

    // Decomposition: scaled to biological clock (30 bio-day litter, 7 bio-day carrion, 365 bio-day wood).
    let bio_day_s = year_s / 365.0;
    p.flora.decomposition = 1.0 / (30.0 * bio_day_s);
    p.flora.carrion_decomposition = 1.0 / (7.0 * bio_day_s);
    p.flora.wood_decomposition = 1.0 / (365.0 * bio_day_s);

    // Starter litter organic per face in kg dry (~0.2 kg/m2 * face_area).
    p.fauna.founding.starter_litter_organic = 0.20 * face_area;
    p.fauna.founding.starter_litter_mineral_fraction = 0.025; // realistic conditioned litter N (2.5%)

    // Fauna: 1 org = 1 kg dry (mass_scale = 1.0 for every lineage).
    let bio_days_per_game_day = 365.0 / year_days;
    for spec in ANIMALS {
        let juv_factor = if spec.founder == Founder::Lanternjaw {
            let def_b0 = p.fauna.founder(Founder::Lanternjaw).core.body_min;
            p.fauna
                .digestion_food_factor(Founder::Lanternjaw, def_b0, Food::Carrion)
                .max(0.1)
        } else {
            1.0
        };
        let ph = &mut p.fauna.founders[spec.founder.index()];
        ph.mass_scale = 1.0;
        ph.core.body_max = spec.dry_kg;
        ph.core.body_min = spec.dry_kg * spec.birth_min_frac;
        ph.core.birth_body = spec.dry_kg * spec.breed_frac;
        ph.core.n_tissue = 0.035; // standard animal dry-tissue N (~3.5%, C:N ~14)

        let (upk_s, slp, (res_cap, fuel_cap), life_s) = match setting {
            BlueprintSetting::FixedStatusQuo => {
                let u = spec.s1_upkeep_per_day / DAY_S;
                let s = match spec.thermo {
                    Thermo::Endotherm => 0.50,
                    Thermo::Ectotherm | Thermo::Moth => 0.30,
                };
                (u, s, spec.s1_res_fuel, spec.s1_lifespan_h * 3600.0)
            }
            BlueprintSetting::Unified365x | BlueprintSetting::Unified876x => {
                let night_sc = K_DAY / k_year;
                let eff_frac = DAYLIGHT + (1.0 - DAYLIGHT) * night_sc;
                let u = (spec.bmr_per_earth_day * bio_days_per_game_day) / (DAY_S * eff_frac);
                (u, night_sc, spec.uni_res_fuel, spec.uni_lifespan_yr * year_s)
            }
        };

        ph.core.maintenance_per_s = upk_s;
        ph.motor_respiration_per_s = upk_s * spec.motor_ratio;
        ph.sleep_upkeep = slp;
        ph.core.reserve_cap = res_cap;
        ph.core.fuel_cap = fuel_cap;
        ph.core.lifespan_median_s = life_s;

        // Yields & protein digestibility (fixes fruit/litter/nectar N-limitation).
        for fd in Food::ALL {
            let (y, pd) = match fd {
                Food::Carrion | Food::Larva => (spec.primary_yield.max(0.75), spec.primary_protein_dig.max(0.90)),
                Food::Nectar => (spec.primary_yield.max(0.90), spec.primary_protein_dig.max(0.85)),
                Food::Fruit => (spec.primary_yield.max(0.65), spec.primary_protein_dig.max(0.80)),
                Food::CapTissue | Food::Film => (spec.primary_yield.max(0.50), spec.primary_protein_dig.max(0.75)),
                Food::Foliage => (spec.primary_yield.max(0.45), spec.primary_protein_dig.max(0.70)),
                Food::Litter => {
                    if spec.founder == Founder::Capgnawer {
                        (0.25, 0.70)
                    } else {
                        (spec.primary_yield.max(0.50), spec.primary_protein_dig.max(0.75))
                    }
                }
            };
            ph.yield_by_food[fd.index()] = y;
            ph.protein_digestibility[fd.index()] = pd;
        }

        // Gut sized so energy-absorption ceiling = target_scope_e * awake upkeep.
        // In Setting 1 (day-clock upkeep vs year-clock lifespan), juveniles need a higher
        // growth scope so they mature inside ~25% of median lifespan; compute the exact
        // allometric growth integral from body_min to birth_body, accounting for any
        // juvenile digestion_food_factor (e.g. lanternjaw carrion).
        let e = spec.gut_mass_exp;
        let b0 = ph.core.body_min;
        let b1 = ph.core.birth_body;
        let bmax = ph.core.body_max;
        let allom_int = if (1.0 - e).abs() > 1e-6 {
            (b1.powf(1.0 - e) - b0.powf(1.0 - e)) / ((1.0 - e) * bmax.powf(1.0 - e))
        } else {
            (b1 / b0).ln()
        };
        let min_scope_for_growth = 1.2 + (allom_int / (0.20 * life_s * upk_s * juv_factor));
        let eff_scope_e = spec.target_scope_e.max(min_scope_for_growth);

        ph.gut.stomach_k = spec.stomach_k;
        ph.gut.mass_exponent = spec.gut_mass_exp;
        let mut primary_tau = 120.0;
        for fd in Food::ALL {
            let y = ph.yield_for(fd).max(0.10);
            let tau = (y * spec.stomach_k) / (eff_scope_e * upk_s);
            ph.gut.digestion_s[fd.index()] = tau;
            if ph.diet.eats(fd) {
                primary_tau = tau;
            }
        }
        // Standard bite rule: bite_per_body_s = 2 * stomach_k / tau (fills stomach in 0.5 tau).
        ph.gut.bite_per_body_s = (2.0 * spec.stomach_k) / primary_tau;
        ph.foliage_handling = 1.0;

        // Structural growth cap: allows maturing to adult in `growth_cap_share_of_life` of lifespan.
        ph.core.growth_max_per_s =
            (ph.core.body_max - ph.core.body_min) / (spec.growth_cap_share_of_life * life_s);

        // Reproduction costs rescaled to real kg dry, with gestation draw <= 0.5x surplus.
        let res_cap_kg = ph.core.reserve_of(spec.dry_kg);
        let body_min_kg = ph.core.body_min;
        let birth_cost_kg = 1.8 * body_min_kg;
        if ph.core.reproduction.mode != BirthMode::Eggs && spec.founder != Founder::Bellwing {
            ph.core.birth_cost = birth_cost_kg;
        }
        let r = &mut ph.core.reproduction;
        if spec.founder == Founder::Colonist {
            r.breeds = false;
        } else if r.mode == BirthMode::Eggs || spec.founder == Founder::Bellwing {
            let egg_cost = if spec.founder == Founder::Bellwing {
                0.01 * spec.dry_kg
            } else {
                1.2 * body_min_kg
            };
            r.egg_organic = egg_cost;
            r.surplus_floor = 0.25 * egg_cost;
            r.clutch_max = match spec.founder {
                Founder::Bellwing => 5,
                Founder::Lanternjaw => 6,
                _ => 3,
            };
            r.birth_interval_s = match spec.founder {
                Founder::Bellwing => 0.04 * year_s,
                Founder::Lanternjaw => 0.35 * year_s,
                _ => 0.08 * year_s,
            };
            r.surplus_hold_s = 0.015 * year_s;
        } else {
            // Live birth (gestation): birth_cost = 1.8 * body_min (newborn + endowment).
            r.surplus_floor = 0.10 * res_cap_kg;
            let young_n = match spec.founder {
                Founder::Seedporter => 2,
                Founder::Chorister => 4,
                _ => 1,
            };
            r.young_per_birth = if spec.founder == Founder::Chorister {
                1
            } else {
                young_n
            };
            // Gestation spans realistic fraction of the year, never exceeding 0.45x adult surplus.
            let target_gest_s = match spec.founder {
                Founder::Browser => 0.30 * year_s,
                Founder::Seedporter => 0.35 * year_s,
                Founder::Chorister => 0.18 * year_s,
                Founder::Loftstrider => 0.45 * year_s,
                _ => 0.25 * year_s,
            };
            let approx_surplus_s = (eff_scope_e - 1.5).max(1.0) * upk_s * spec.dry_kg * 0.6;
            let min_gest_s = (birth_cost_kg * f64::from(young_n)) / (0.45 * approx_surplus_s);
            r.gestation_s = target_gest_s.max(min_gest_s);
            r.birth_interval_s = match spec.founder {
                Founder::Browser => 0.20 * year_s,
                Founder::Seedporter => 0.15 * year_s,
                Founder::Chorister => 0.10 * year_s,
                Founder::Loftstrider => 0.25 * year_s,
                _ => 0.10 * year_s,
            };
            r.surplus_hold_s = 0.02 * year_s;
            r.litters_per_year = match spec.founder {
                Founder::Chorister | Founder::Loftstrider => 1,
                _ => 0,
            };
        }

        // Scale care/nursing/provisioning rates cleanly to the lineage's metabolism.
        if ph.nursing.on() {
            ph.nursing.nurse_rate_per_s = 1.2 * upk_s;
        }
        if let Some(pack) = ph.pack.as_mut() {
            pack.provision_rate_per_s = 1.5 * upk_s;
        }
    }

    p
}

/// Run [`lint::audit_params`] on a Stage B blueprint setting at `p_world`.
pub fn audit_setting(setting: BlueprintSetting, p_world: f64) -> AuditReport {
    let params = build_params(setting, p_world);
    lint::audit_params(
        &params,
        format!("{} (P_world={:.2}x, 1 org = 1 kg dry, 512x512)", setting.label(), p_world),
    )
}

/// Render a player-visible side-by-side comparison across baseline (`terrarium-wide.toml`
/// or World 5) and all three Stage B candidate settings, plus the `P_world` sensitivity grid.
pub fn render_comparison(
    today: &AuditReport,
    s1: &AuditReport,
    s2: &AuditReport,
    s3: &AuditReport,
    s2_earth1x: &AuditReport,
    today_bite_by_lineage: &[(String, f64)],
) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "=== STAGE B BLUEPRINT COMPARISON (512x512 = 0.41 ha, 1 org = 1 kg dry) ===");
    let _ = writeln!(
        out,
        "\n## Player-Visible Side-by-Side (Today vs S1 Fixed Status Quo vs S2 Unified 365x vs S3 Unified 876x)"
    );
    let _ = writeln!(
        out,
        "  {:<14} | {:>19} | {:>19} | {:>19} | {:>19}",
        "Lineage",
        "TODAY (w5/preset)",
        "S1 (day, P=0.5x)",
        "S2 (365x, P=15x)",
        "S3 (876x, P=15x)"
    );
    let _ = writeln!(
        out,
        "  {:<14} | {:>5} {:>5} {:>4} {:>3} | {:>5} {:>5} {:>4} {:>3} | {:>5} {:>5} {:>4} {:>3} | {:>5} {:>5} {:>4} {:>3}",
        "",
        "fst_m", "tot%", "lf_h", "c20",
        "fst_m", "tot%", "lf_h", "c20",
        "fst_m", "tot%", "lf_h", "c20",
        "fst_m", "tot%", "lf_h", "c20"
    );

    let cell = |r: &AuditReport, name: &str| {
        let tb = r.time_budget.iter().find(|t| t.lineage == name);
        let fa = r.fauna.iter().find(|f| f.lineage == name);
        let ca = r.carrying.iter().find(|c| c.lineage == name);
        let fst = tb.map_or(0.0, |t| t.fast_walk_min);
        let tot = tb.map_or(0.0, |t| t.forage_total_pct);
        let lf = fa.map_or(0.0, |f| f.lifespan_h);
        let c20 = ca.map_or(0.0, |c| c.adults_at_20pct_offtake);
        let fst_s = if fst >= 999.5 {
            format!("{:>5.0}", fst)
        } else {
            format!("{:>5.1}", fst)
        };
        let c20_s = if c20 >= 999.5 {
            format!("{:>3.0}", c20.min(999.0))
        } else if c20 >= 10.0 {
            format!("{:>3.0}", c20)
        } else {
            format!("{:>3.1}", c20)
        };
        format!("{fst_s} {:>5.1} {:>4.0} {c20_s}", tot, lf)
    };

    for f in lint::body_founders() {
        let name = display_founder(f);
        let _ = writeln!(
            out,
            "  {:<14} | {} | {} | {} | {}",
            name,
            cell(today, name),
            cell(s1, name),
            cell(s2, name),
            cell(s3, name),
        );
    }

    let _ = writeln!(
        out,
        "\n## Bite-Rate Scaling Required vs Today's bite_per_body_s (to keep eat <= ~10-14% of awake time)"
    );
    let _ = writeln!(
        out,
        "  {:<14} {:>10} {:>10} {:>10} {:>10} {:>10} {:>10}",
        "Lineage", "S1_biteX", "S2_biteX", "S3_biteX", "S1_turn", "S2_turn", "S3_turn"
    );
    let s1_p = build_params(BlueprintSetting::FixedStatusQuo, BlueprintSetting::FixedStatusQuo.default_p_world());
    let s2_p = build_params(BlueprintSetting::Unified365x, BlueprintSetting::Unified365x.default_p_world());
    let s3_p = build_params(BlueprintSetting::Unified876x, BlueprintSetting::Unified876x.default_p_world());
    for f in lint::body_founders() {
        let name = display_founder(f);
        let base_b = today_bite_by_lineage
            .iter()
            .find(|(n, _)| n == name)
            .map_or(1e-4, |(_, v)| *v);
        let b1 = s1_p.fauna.founder(f).gut.bite_per_body_s / base_b;
        let b2 = s2_p.fauna.founder(f).gut.bite_per_body_s / base_b;
        let b3 = s3_p.fauna.founder(f).gut.bite_per_body_s / base_b;
        let t1 = s1.fauna.iter().find(|r| r.lineage == name).map_or(0.0, |r| r.lifetime_turnovers);
        let t2 = s2.fauna.iter().find(|r| r.lineage == name).map_or(0.0, |r| r.lifetime_turnovers);
        let t3 = s3.fauna.iter().find(|r| r.lineage == name).map_or(0.0, |r| r.lifetime_turnovers);
        let _ = writeln!(
            out,
            "  {:<14} {:>9.2}x {:>9.1}x {:>9.1}x {:>9.1}x {:>9.1}x {:>9.1}x",
            name, b1, b2, b3, t1, t2, t3
        );
    }

    let _ = writeln!(
        out,
        "\n## Explicit Plant Productivity Multiplier P_world (512x512 = 0.41 ha, unified clock cap@20% offtake)"
    );
    let _ = writeln!(
        out,
        "  {:<14} {:<24} {:>8} {:>8} {:>8} {:>8} {:>8}",
        "Lineage", "guild_resource", "Earth 1x", "P=5x", "P=10x", "P=15x", "P=20x"
    );
    for c in &s2_earth1x.carrying {
        let e1 = c.adults_at_20pct_offtake;
        let _ = writeln!(
            out,
            "  {:<14} {:<24} {:>8.1} {:>8.1} {:>8.1} {:>8.1} {:>8.1}",
            c.lineage,
            c.guild_resource,
            e1,
            e1 * 5.0,
            e1 * 10.0,
            e1 * 15.0,
            e1 * 20.0
        );
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Mechanism test: every Stage B setting uses 1 org = 1 kg dry across all species
    /// and preserves TURF-FIX's 48 mm/game-day closed-canopy transpiration law.
    #[test]
    fn all_three_settings_use_one_kg_dry_and_preserve_turf_fix_transpiration() {
        for s in BlueprintSetting::ALL {
            let p = build_params(s, s.default_p_world());
            for sp in Species::ALL {
                let sc = p.flora.species(sp);
                assert!((sc.foliage_kg_per_unit - 1.0).abs() < 1e-12, "{:?} {:?}", s, sp);
                if sp == Species::Glowcap {
                    assert_eq!(sc.transpiration_m_per_s, 0.0);
                } else {
                    assert!((sc.transpiration_m_per_s * DAY_S * 1000.0 - 48.0).abs() < 1e-9);
                }
            }
            for f in lint::body_founders() {
                assert!((p.fauna.founder(f).mass_scale - 1.0).abs() < 1e-12);
            }
        }
    }

    /// Mechanism test: under a unified bio-clock, carrying capacity scales linearly with
    /// P_world and is invariant between 365x and 876x (both clocks move plants and animals together).
    #[test]
    fn unified_clock_carrying_scales_linearly_with_p_world_and_is_clock_invariant() {
        let r365_1 = audit_setting(BlueprintSetting::Unified365x, 1.0);
        let r365_10 = audit_setting(BlueprintSetting::Unified365x, 10.0);
        let r876_10 = audit_setting(BlueprintSetting::Unified876x, 10.0);

        for name in ["frondgrazer", "loftstrider", "seedporter", "veilhound"] {
            let c1 = r365_1.carrying.iter().find(|c| c.lineage == name).unwrap().adults_at_20pct_offtake;
            let c10 = r365_10.carrying.iter().find(|c| c.lineage == name).unwrap().adults_at_20pct_offtake;
            let c876 = r876_10.carrying.iter().find(|c| c.lineage == name).unwrap().adults_at_20pct_offtake;
            assert!((c10 / c1 - 10.0).abs() < 0.05, "{name}: {c1} vs {c10}");
            assert!((c876 / c10 - 1.0).abs() < 0.02, "{name}: 365x={c10} vs 876x={c876}");
        }
    }

    /// Mechanism test: raising the unified bio-clock from 365x to 876x (2.4x faster) shrinks
    /// 1x fasting walk windows by ~2.4x and raises required bite_per_body_s by ~2.4x.
    #[test]
    fn faster_unified_clock_shrinks_fasting_window_and_raises_bite_rate() {
        let p365 = build_params(BlueprintSetting::Unified365x, 15.0);
        let p876 = build_params(BlueprintSetting::Unified876x, 15.0);
        let r365 = lint::audit_params(&p365, "365");
        let r876 = lint::audit_params(&p876, "876");

        let fg365 = r365.time_budget.iter().find(|t| t.lineage == "frondgrazer").unwrap();
        let fg876 = r876.time_budget.iter().find(|t| t.lineage == "frondgrazer").unwrap();
        let ratio_fast = fg365.fast_walk_min / fg876.fast_walk_min;
        let ratio_bite = p876.fauna.founder(Founder::Browser).gut.bite_per_body_s
            / p365.fauna.founder(Founder::Browser).gut.bite_per_body_s;
        assert!((ratio_fast - 2.4).abs() < 0.1, "fast ratio={ratio_fast}");
        assert!((ratio_bite - 2.4).abs() < 0.1, "bite ratio={ratio_bite}");
    }

    /// Mechanism test: all three Stage B settings resolve the confirmed N-limitation,
    /// juvenile maturation, and gestation-draw outliers on every breeding lineage.
    #[test]
    fn all_three_settings_clear_confirmed_diet_growth_and_gestation_outliers() {
        for s in BlueprintSetting::ALL {
            let r = audit_setting(s, s.default_p_world());
            for d in &r.diets {
                // Capgnawer fallback litter is intentionally lower quality; check all primary diets.
                if d.lineage == "capgnawer" && d.food == "litter" {
                    continue;
                }
                assert!(
                    d.scope_n_adult >= 2.0,
                    "{:?} {} on {}: scope_N={}",
                    s, d.lineage, d.food, d.scope_n_adult
                );
                if let Some(pct) = d.breed_pct_of_lifespan {
                    assert!(
                        pct <= 35.0,
                        "{:?} {} on {}: breed_pct={}",
                        s, d.lineage, d.food, pct
                    );
                }
            }
            for rep in &r.repro {
                if rep.breeds {
                    assert!(
                        rep.gestation_share_of_surplus <= 1.0,
                        "{:?} {}: gest/S={}",
                        s, rep.lineage, rep.gestation_share_of_surplus
                    );
                }
            }
        }
    }
}
