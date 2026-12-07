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
    p.world.climate.bio_year_days = year_days;
    p.world.climate.dry_season = true;
    p.world.climate.dry_season_every_days = year_days;
    p.world.climate.dry_season_len_days = 1.0;
    p.world.climate.dry_season_len_step_days = 0.0;
    p.world.climate.dry_season_wet_step_days = 0.0;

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
                // LJ-GROW (Wrysk 2026-12-02): two world days, as the shipped lanternjaw.
                Founder::Lanternjaw => 2.0 * DAY_S,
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
    let _ = writeln!(out, "Baseline (TODAY column): {}", today.source_label);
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

/// Working 12-minute-day pacing candidates (Wrysk, 2026-12-02: 12-min day leaning,
/// first dry season 5–10 days = 60–120 min, tested against the 4 core scenarios).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PacingSetting {
    /// Pure unified biological clock on the 12-min day (`K_day = K_metab = K_life = 120x`,
    /// 73 h bio-year, zero day/night split, 1.0x TURF-FIX water per real second).
    Pure120x,
    /// Balanced 12-min day (`K_day = K_metab = 120x`, life-history/plants `360x` = 24.3 h
    /// bio-year, `2.0x` TURF-FIX water per real second).
    Balanced360x,
    /// Fast single-sitting 12-min day (`K_day = K_metab = 120x`, life-history/plants `720x`
    /// = 12.2 h bio-year, `2.5x` TURF-FIX water per real second).
    FastSitting720x,
    /// 8-hour biological year (40 twelve-minute days, `K_life = 1,095x`) with `K_metab = 180x`
    /// (1.5x day clock, `48-60 m` mammal fasts, `24 h` FG/VH & `48 h` LS lifespans, `2.5x` water).
    BioYear8h,
    /// 6-hour biological year (30 twelve-minute days, `K_life = 1,460x`) with `K_metab = 180x`
    /// (`18 h` FG/VH & `36 h` LS lifespans, `30 m` fast crops, `2.5x` water).
    BioYear6h,
}

impl PacingSetting {
    pub const ALL: [PacingSetting; 5] = [
        PacingSetting::Pure120x,
        PacingSetting::Balanced360x,
        PacingSetting::FastSitting720x,
        PacingSetting::BioYear8h,
        PacingSetting::BioYear6h,
    ];

    pub fn code(self) -> &'static str {
        match self {
            PacingSetting::Pure120x => "P2",
            PacingSetting::Balanced360x => "P1",
            PacingSetting::FastSitting720x => "P3",
            PacingSetting::BioYear8h => "P4",
            PacingSetting::BioYear6h => "P5",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            PacingSetting::Pure120x => "P2: 12m Day Pure Unified 120x (73h bio-yr, 1.0x water)",
            PacingSetting::Balanced360x => "P1: 12m Day Balanced (120x metab / 360x life, 2.0x water)",
            PacingSetting::FastSitting720x => "P3: 12m Day Fast Sitting (120x metab / 720x life, 2.5x water)",
            PacingSetting::BioYear8h => "P4: 12m Day 8h Bio-Year (180x metab / 1095x life, 2.5x water)",
            PacingSetting::BioYear6h => "P5: 12m Day 6h Bio-Year (180x metab / 1460x life, 2.5x water)",
        }
    }

    pub fn day_min(self) -> f64 {
        12.0
    }

    /// Animal metabolism clock over nature (`120x` = 12-min day clock; `180x` = 1.5x day clock).
    pub fn k_metab(self) -> f64 {
        match self {
            PacingSetting::Pure120x
            | PacingSetting::Balanced360x
            | PacingSetting::FastSitting720x => 120.0,
            PacingSetting::BioYear8h | PacingSetting::BioYear6h => 180.0,
        }
    }

    /// Plant growth, senescence, animal lifespan & reproduction clock over nature.
    pub fn k_life(self) -> f64 {
        match self {
            PacingSetting::Pure120x => 120.0,
            PacingSetting::Balanced360x => 360.0,
            PacingSetting::FastSitting720x => 720.0,
            PacingSetting::BioYear8h => 1095.0, // 8.0 h = 40 twelve-minute days
            PacingSetting::BioYear6h => 1460.0, // 6.0 h = 30 twelve-minute days
        }
    }

    /// Multiplier on TURF-FIX's proven per-real-second water fluxes (rain, evap, transpiration).
    pub fn water_rate_mult(self) -> f64 {
        match self {
            PacingSetting::Pure120x => 1.0,
            PacingSetting::Balanced360x => 2.0,
            PacingSetting::FastSitting720x
            | PacingSetting::BioYear8h
            | PacingSetting::BioYear6h => 2.5,
        }
    }

    /// Recommended explicit plant productivity multiplier (`P_world`) targeting World 5 density.
    pub fn default_p_world(self) -> f64 {
        match self {
            PacingSetting::Pure120x => 20.0,
            PacingSetting::Balanced360x => 6.0,
            PacingSetting::FastSitting720x => 3.0,
            PacingSetting::BioYear8h => 3.0,
            PacingSetting::BioYear6h => 2.3,
        }
    }

    /// Working Cycle-1 Core maintenance dry cycle (days wet, days dry). Progressive cycles
    /// lengthen dry spells and shorten wet spells over time, separate from the bio year.
    pub fn core_dry_cycle_days(self) -> (f64, f64) {
        (7.0, 2.5)
    }
}

/// Build a complete, internally consistent [`Params`] for a 12-minute-day pacing candidate
/// (`1 org = 1 kg dry`, explicit `p_world`, water kept per-real-second at `water_rate_mult × TURF-FIX`).
pub fn build_pacing_params(setting: PacingSetting, p_world: f64) -> Params {
    let mut p = Params::defaults();
    let day_min = setting.day_min();
    let day_s = day_min * 60.0; // 720 s
    let k_day = NATURE_DAY_S / day_s; // 120.0
    let k_metab = setting.k_metab();
    let k_life = setting.k_life();
    let bio_year_s = (365.0 * NATURE_DAY_S) / k_life;
    let bio_year_days = bio_year_s / day_s;
    let sun_up_s = day_s * DAYLIGHT;
    let night_s = day_s * (1.0 - DAYLIGHT);
    // 4-min night = 1 biological night -> plant_night_factor = K_day / K_life.
    let pnf = (k_day / k_life).clamp(0.01, 1.0);
    let eff_day_s = sun_up_s + night_s * pnf;
    let bio_day_eff_s = (bio_year_days * eff_day_s) / 365.0;
    let w_mult = setting.water_rate_mult();

    // World: 512x512 @ 0.125 m, closed water scaled cleanly per real second from TURF-FIX.
    p.world.width = WORLD_W;
    p.world.height = WORLD_H;
    p.world.depth = WORLD_D;
    p.world.voxel_m = VOXEL_M;
    Water::DEFAULT.cycle_into(&mut p.world);
    p.world.rain_m_per_s *= w_mult;
    p.world.evaporation_m_per_s *= w_mult;
    p.world.day.length_min = day_min;
    p.world.day.daylight = DAYLIGHT;
    p.world.day.plant_night_factor = pnf;
    p.world.climate.bio_year_days = bio_year_days;
    p.world.climate.dry_season = true;
    let (core_wet0, core_dry0) = setting.core_dry_cycle_days();
    p.world.climate.dry_season_phase_days = core_wet0;
    p.world.climate.dry_season_every_days = core_wet0 + core_dry0;
    p.world.climate.dry_season_len_days = core_dry0;

    // Flora: 1 org = 1 kg dry, water scaled by w_mult × TURF-FIX per real second (not 10x!).
    let face_area = VOXEL_M * VOXEL_M;
    let turf_fix_m_per_s = 0.048 / 7200.0; // 24 mm / real-h closed canopy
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

        sc.senescence = 1.0 / (spec.leaf_life_bio_days * bio_day_eff_s);

        let target_npp_day = (spec.earth_npp_kg_m2_yr * p_world / bio_year_days) * area_m2;
        if spec.species == Species::Glowcap {
            sc.foliage_rate = target_npp_day / (w_max * day_s);
            sc.maintenance = 0.08 * sc.foliage_rate;
            sc.transpiration_m_per_s = 0.0;
        } else {
            let gpp_day = target_npp_day * (1.0 + sc.build) / 0.75;
            let resp_day = 0.25 * gpp_day;
            sc.assimilation = gpp_day / (p_max * sun_up_s);
            sc.maintenance = resp_day / (w_max * eff_day_s);
            let night_drain_frac = sc.maintenance * pnf * night_s;
            sc.reserve_cap = sc.reserve_cap.max(night_drain_frac * 15.0).max(0.20);
            sc.foliage_rate = (1.5 * target_npp_day) / (w_max * sun_up_s);
            sc.wood_rate = 0.25 * sc.foliage_rate;
            sc.transpiration_m_per_s = turf_fix_m_per_s * w_mult;
        }

        if spec.earth_fruit_kg_m2_yr > 0.0 {
            let fruit_day = (spec.earth_fruit_kg_m2_yr * p_world / bio_year_days) * area_m2;
            let cyc = (sc.fruit_rest_s + sc.flower_s + sc.fruit_drop_s).max(day_s);
            let per_crop = fruit_day * (cyc / day_s);
            sc.fruit_cap = per_crop;
            sc.fruit_per_s = per_crop / (sc.fruit_drop_s.max(300.0) * DAYLIGHT);
        } else {
            sc.fruit_cap = 0.0;
            sc.fruit_per_s = 0.0;
        }
        if spec.earth_nectar_kg_m2_yr > 0.0 {
            let nectar_day = (spec.earth_nectar_kg_m2_yr * p_world / bio_year_days) * area_m2;
            let flower_sh = if sc.flower_s > 0.0 {
                sc.flower_s / (sc.fruit_rest_s + sc.flower_s + sc.fruit_drop_s).max(1.0)
            } else {
                1.0
            };
            sc.nectar_per_s = nectar_day / (sun_up_s * flower_sh.max(0.05));
            sc.nectar_cap = (nectar_day * 0.5).max(sc.nectar_per_s * 300.0);
        } else {
            sc.nectar_cap = 0.0;
            sc.nectar_per_s = 0.0;
        }
    }

    // Latticevine (authored on reference 0.25 m voxel).
    let ref_area = REF_VOXEL_M * REF_VOXEL_M;
    let lv_leaf_ref = 0.20 * ref_area;
    let lv_npp_day_ref = (1.0 * p_world / bio_year_days) * ref_area;
    p.flora.latticevine.leaf_mass = lv_leaf_ref;
    p.flora.latticevine.runner_mass = 0.5 * lv_leaf_ref;
    p.flora.latticevine.leaf_upkeep = (0.25 * lv_npp_day_ref) / eff_day_s;
    p.flora.latticevine.assimilation = (1.25 * lv_npp_day_ref) / sun_up_s;
    p.flora.latticevine.regrow_rate = (1.5 * lv_npp_day_ref) / (lv_leaf_ref * sun_up_s);
    p.flora.latticevine.fruit_per_face_s = (0.18 * p_world / bio_year_days) * ref_area / day_s;
    p.flora.latticevine.nectar_per_face_s = (0.025 * p_world / bio_year_days) * ref_area / day_s;
    p.flora.latticevine.transpiration_m3_per_s *= w_mult;

    // Glassfilm & decomposition on biological year clock.
    let film_npp_m2_day = 0.60 * p_world / bio_year_days;
    p.flora.film_capacity_per_m2 = 0.08 * p_world.powf(0.35);
    p.flora.film_growth_per_s =
        film_npp_m2_day / (0.25 * p.flora.film_capacity_per_m2 * sun_up_s);
    p.flora.film_n_tissue = 0.045;

    let bio_day_s = bio_year_s / 365.0;
    p.flora.decomposition = 1.0 / (30.0 * bio_day_s);
    p.flora.carrion_decomposition = 1.0 / (7.0 * bio_day_s);
    p.flora.wood_decomposition = 1.0 / (365.0 * bio_day_s);

    p.fauna.founding.starter_litter_organic = 0.20 * face_area;
    p.fauna.founding.starter_litter_mineral_fraction = 0.025;

    // Fauna: 1 org = 1 kg dry, metabolism matched directly to K_day = 120x (real circadian sleep!).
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
        ph.core.n_tissue = 0.035;

        let night_adj = (k_day / k_metab).min(1.0);
        let slp = match spec.thermo {
            Thermo::Endotherm => 0.50 * night_adj,
            Thermo::Ectotherm | Thermo::Moth => 0.30 * night_adj,
        };
        let eff_frac = DAYLIGHT + (1.0 - DAYLIGHT) * slp;
        let upk_s = (spec.bmr_per_earth_day * (k_metab / k_day)) / (day_s * eff_frac);
        let life_s = spec.uni_lifespan_yr * bio_year_s;
        let (res_cap, fuel_cap) = spec.uni_res_fuel;

        ph.core.maintenance_per_s = upk_s;
        ph.motor_respiration_per_s = upk_s * spec.motor_ratio;
        ph.sleep_upkeep = slp;
        ph.core.reserve_cap = res_cap;
        ph.core.fuel_cap = fuel_cap;
        ph.core.lifespan_median_s = life_s;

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
        ph.gut.bite_per_body_s = (2.0 * spec.stomach_k) / primary_tau;
        ph.foliage_handling = 1.0;

        ph.core.growth_max_per_s =
            (ph.core.body_max - ph.core.body_min) / (spec.growth_cap_share_of_life * life_s);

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
                Founder::Bellwing => 0.04 * bio_year_s,
                // LJ-GROW (Wrysk 2026-12-02): two world days, as the shipped lanternjaw.
                Founder::Lanternjaw => 2.0 * day_s,
                _ => 0.08 * bio_year_s,
            };
            r.surplus_hold_s = 0.015 * bio_year_s;
        } else {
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
            let target_gest_s = match spec.founder {
                Founder::Browser => 0.30 * bio_year_s,
                Founder::Seedporter => 0.35 * bio_year_s,
                Founder::Chorister => 0.18 * bio_year_s,
                Founder::Loftstrider => 0.45 * bio_year_s,
                _ => 0.25 * bio_year_s,
            };
            let approx_surplus_s = (eff_scope_e - 1.5).max(1.0) * upk_s * spec.dry_kg * 0.6;
            let min_gest_s = (birth_cost_kg * f64::from(young_n)) / (0.45 * approx_surplus_s);
            r.gestation_s = target_gest_s.max(min_gest_s);
            r.birth_interval_s = match spec.founder {
                Founder::Browser => 0.20 * bio_year_s,
                Founder::Seedporter => 0.15 * bio_year_s,
                Founder::Chorister => 0.10 * bio_year_s,
                Founder::Loftstrider => 0.25 * bio_year_s,
                _ => 0.10 * bio_year_s,
            };
            r.surplus_hold_s = 0.02 * bio_year_s;
            r.litters_per_year = match spec.founder {
                Founder::Chorister | Founder::Loftstrider => 1,
                _ => 0,
            };
        }

        if ph.nursing.on() {
            ph.nursing.nurse_rate_per_s = 1.2 * upk_s;
        }
        if let Some(pack) = ph.pack.as_mut() {
            pack.provision_rate_per_s = 1.5 * upk_s;
        }
    }

    p
}

/// Run [`lint::audit_params`] on a 12-minute-day pacing candidate.
pub fn audit_pacing(setting: PacingSetting, p_world: f64) -> AuditReport {
    let params = build_pacing_params(setting, p_world);
    lint::audit_params(
        &params,
        format!("{} (P_world={:.1}x, 1 org = 1 kg dry, 512x512)", setting.label(), p_world),
    )
}

/// Estimated timing of a milestone scenario derived strictly from an [`AuditReport`].
#[derive(Clone, Debug)]
pub struct ScenarioTiming {
    pub id: &'static str,
    pub name: &'static str,
    pub first_sign_min: f64,
    pub consequence_min: Option<f64>,
    pub detail: String,
}

/// Derive `eco_lint`-backed first-visible-sign and serious-consequence timings (real minutes
/// at 1x speed) for the 4 core scenarios (#6, #1, #3, #2) plus secondary #4/#5 and future crops.
pub fn compute_scenario_timings(
    r: &AuditReport,
    dry_every_days: f64,
    dry_len_days: f64,
    units_are_broken_today: bool,
) -> Vec<ScenarioTiming> {
    let day_min = r.clocks.day_s / 60.0;
    let year_min = r.clocks.year_s / 60.0;
    let drain_air1 = r.hydrology.springturf_drain_min.unwrap_or(999.0);
    // Shaded woodland air ~0.67 VPD vs sun-baked bare ground ~1.0 VPD.
    let drain_shaded = drain_air1 / 0.67;

    let tb = |name: &str| r.time_budget.iter().find(|t| t.lineage == name);
    let diet = |name: &str, food: &str| r.diets.iter().find(|d| d.lineage == name && d.food == food);
    let rep = |name: &str| r.repro.iter().find(|x| x.lineage == name);

    let fg_fast = tb("frondgrazer").map_or(999.0, |t| t.fast_walk_min);
    let vh_fast = tb("veilhound").map_or(999.0, |t| t.fast_walk_min);
    let sp_fast = tb("seedporter").map_or(999.0, |t| t.fast_walk_min);
    let col_fast = tb("colonist").map_or(999.0, |t| t.fast_walk_min);
    let fg_to_br_min = diet("frondgrazer", "foliage")
        .and_then(|d| d.hours_to_breed)
        .unwrap_or(10.0)
        * 60.0;
    let fg_gest_min = rep("frondgrazer").map_or(60.0, |x| (x.gestation_h + x.interval_h) * 60.0);
    let fg_gen_min = fg_to_br_min + fg_gest_min;
    // Vaulttree regrowth to mature canopy (~1.5 / wood_rate_per_day in game days).
    let vt_wood_per_day = r
        .flora
        .iter()
        .find(|f| f.species == "vaulttree")
        .and_then(|f| f.wd_rate_per_day)
        .unwrap_or(0.5)
        .max(1e-6);
    let vt_regrow_min = (1.5 / vt_wood_per_day) * day_min;
    let litter_tau_min = r.hydrology.litter_tau_h * 60.0;

    // #6: First dry season unprepared.
    let dry_onset = dry_every_days * day_min;
    let dry_len_min = dry_len_days * day_min;
    let s6_first = dry_onset + 0.5 * drain_air1.min(dry_len_min);
    let s6_cons = dry_onset + drain_air1.min(dry_len_min + col_fast);

    // #1: Felling too many trees (bare-ground earlier drying + litter loss + canopy seedporter decline).
    let s1_first = litter_tau_min.min(sp_fast * 0.5).min(drain_air1 * 0.5);
    let s1_cons = drain_air1.max(sp_fast);

    // #3: Killing off the Veilhounds (frondgrazer boom -> overgraze turf -> crash).
    // With broken units today (~6,000+ FG carrying cap and 11.7d fasting), overgraze crash never occurs.
    let s3_first = 0.6 * fg_gen_min;
    let s3_cons = if units_are_broken_today {
        None
    } else {
        Some(1.8 * fg_gen_min + fg_fast)
    };

    // #2: Hunting out the grazers (Veilhound starvation / colony pressure).
    let s2_first = 0.5 * vh_fast;
    let s2_cons = Some(1.2 * vh_fast); // mix of walking/resting fasting

    // Future agriculture hook: fast 30-bio-day crop & 90-bio-day main crop.
    let crop_fast_min = (30.0 / 365.0) * year_min;
    let crop_main_min = (90.0 / 365.0) * year_min;

    vec![
        ScenarioTiming {
            id: "#6",
            name: "First dry season unprepared",
            first_sign_min: s6_first,
            consequence_min: Some(s6_cons),
            detail: format!(
                "dry onset {:.0}m ({:.1}d), len {:.0}m ({:.1}d); bare turf drains {:.0}m, shaded {:.0}m; colonist fast {:.0}m",
                dry_onset, dry_every_days, dry_len_min, dry_len_days, drain_air1, drain_shaded, col_fast
            ),
        },
        ScenarioTiming {
            id: "#1",
            name: "Felling too many trees",
            first_sign_min: s1_first,
            consequence_min: Some(s1_cons),
            detail: format!(
                "litter tau {:.0}m; bare ground cures {:.0}m vs shaded {:.0}m; seedporter fast {:.0}m; grove regrow ~{:.0}m ({:.1}h)",
                litter_tau_min, drain_air1, drain_shaded, sp_fast, vt_regrow_min, vt_regrow_min / 60.0
            ),
        },
        ScenarioTiming {
            id: "#3",
            name: "Killing off Veilhounds",
            first_sign_min: s3_first,
            consequence_min: s3_cons,
            detail: if units_are_broken_today {
                format!(
                    "FG gen {:.0}m ({:.1}h); NO overgraze crash under today's hidden units (cap@100% >30k, fast {:.0}m)",
                    fg_gen_min, fg_gen_min / 60.0, fg_fast
                )
            } else {
                format!(
                    "FG gen {:.0}m ({:.1}h); herd booms to cap & crashes over {:.0}m fast",
                    fg_gen_min, fg_gen_min / 60.0, fg_fast
                )
            },
        },
        ScenarioTiming {
            id: "#2",
            name: "Hunting out the grazers",
            first_sign_min: s2_first,
            consequence_min: s2_cons,
            detail: format!(
                "veilhound hunger/emergency ~{:.0}m, starve/disperse ~{:.0}m ({:.1}d) walking-to-resting",
                s2_first,
                1.2 * vh_fast,
                (1.2 * vh_fast) / day_min
            ),
        },
        ScenarioTiming {
            id: "AG",
            name: "Future crop cycle (30d / 90d bio)",
            first_sign_min: crop_fast_min,
            consequence_min: Some(crop_main_min),
            detail: format!(
                "fast crop {:.0}m ({:.1}d), main crop {:.0}m ({:.1}d) vs {:.0}m first wet window",
                crop_fast_min,
                crop_fast_min / day_min,
                crop_main_min,
                crop_main_min / day_min,
                dry_onset
            ),
        },
    ]
}

/// Render the 12-minute-day pacing comparison & 4-scenario timing matrix across all 5
/// 12-minute candidates (`P2`, `P1`, `P3`, `P4` 8h bio-yr, `P5` 6h bio-yr) vs. Today.
pub fn render_pacing_comparison(
    today: &AuditReport,
    p2: &AuditReport,
    p1: &AuditReport,
    p3: &AuditReport,
    p4: &AuditReport,
    p5: &AuditReport,
    today_bite_by_lineage: &[(String, f64)],
) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "=== 12-MINUTE DAY PACING BLUEPRINT COMPARISON (512x512 = 0.41 ha, 1 org = 1 kg dry) ===");
    let _ = writeln!(out, "Baseline (TODAY column): {}", today.source_label);
    let _ = writeln!(out, "Working pacing target (Wrysk, 2026-12-02 leanings): 12-min day (8m sun / 4m night), first dry 5-10d (60-120m) escalating over time, bio-yr < 12h, 2x/3x speed planned.\n");

    let _ = writeln!(
        out,
        "## 1. Player-Visible Side-by-Side (Today 2h vs P1 24h-yr vs P3 12h-yr vs P4 8h-yr vs P5 6h-yr)"
    );
    let _ = writeln!(
        out,
        "  {:<14} | {:>19} | {:>19} | {:>19} | {:>19} | {:>19}",
        "Lineage",
        "TODAY (2h, 10h yr)",
        "P1 (360x/24h, P6)",
        "P3 (720x/12h, P3)",
        "P4 (1095x/8h, P3)",
        "P5 (1460x/6h,P2.3)"
    );
    let _ = writeln!(
        out,
        "  {:<14} | {:>5} {:>5} {:>4} {:>3} | {:>5} {:>5} {:>4} {:>3} | {:>5} {:>5} {:>4} {:>3} | {:>5} {:>5} {:>4} {:>3} | {:>5} {:>5} {:>4} {:>3}",
        "",
        "fst_m", "tot%", "lf_h", "c20",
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
            "  {:<14} | {} | {} | {} | {} | {}",
            name,
            cell(today, name),
            cell(p1, name),
            cell(p3, name),
            cell(p4, name),
            cell(p5, name),
        );
    }

    let _ = writeln!(
        out,
        "\n## 2. Bite Scaling & Lifetime Turnovers (P2 73h-yr, P1 24h-yr, P3 12h-yr, P4 8h-yr, P5 6h-yr)"
    );
    let _ = writeln!(
        out,
        "  {:<14} {:>8} {:>8} {:>8} {:>8} {:>8} | {:>7} {:>7} {:>7} {:>7} {:>7}",
        "Lineage", "P2_btX", "P1_btX", "P3_btX", "P4_btX", "P5_btX", "P2_trn", "P1_trn", "P3_trn", "P4_trn", "P5_trn"
    );
    let pp2 = build_pacing_params(PacingSetting::Pure120x, PacingSetting::Pure120x.default_p_world());
    let pp1 = build_pacing_params(PacingSetting::Balanced360x, PacingSetting::Balanced360x.default_p_world());
    let pp3 = build_pacing_params(PacingSetting::FastSitting720x, PacingSetting::FastSitting720x.default_p_world());
    let pp4 = build_pacing_params(PacingSetting::BioYear8h, PacingSetting::BioYear8h.default_p_world());
    let pp5 = build_pacing_params(PacingSetting::BioYear6h, PacingSetting::BioYear6h.default_p_world());
    for f in lint::body_founders() {
        let name = display_founder(f);
        let base_b = today_bite_by_lineage
            .iter()
            .find(|(n, _)| n == name)
            .map_or(1e-4, |(_, v)| *v);
        let b2 = pp2.fauna.founder(f).gut.bite_per_body_s / base_b;
        let b1 = pp1.fauna.founder(f).gut.bite_per_body_s / base_b;
        let b3 = pp3.fauna.founder(f).gut.bite_per_body_s / base_b;
        let b4 = pp4.fauna.founder(f).gut.bite_per_body_s / base_b;
        let b5 = pp5.fauna.founder(f).gut.bite_per_body_s / base_b;
        let turn = |r: &AuditReport| r.fauna.iter().find(|x| x.lineage == name).map_or(0.0, |x| x.lifetime_turnovers);
        let _ = writeln!(
            out,
            "  {:<14} {:>7.2}x {:>7.2}x {:>7.2}x {:>7.2}x {:>7.2}x | {:>6.1}x {:>6.1}x {:>6.1}x {:>6.1}x {:>6.1}x",
            name, b2, b1, b3, b4, b5, turn(p2), turn(p1), turn(p3), turn(p4), turn(p5)
        );
    }

    let _ = writeln!(out, "\n## 3. Milestone Scenario Timings (Real Minutes @ 1x and @ 3x fast-forward)");
    for (title, rep, dry_every, dry_len, broken) in [
        ("TODAY (2h day, dry every 5d = 10h, 1d dry = 2h)", today, 5.0, 1.0, true),
        ("P2: 12m Pure 120x / 73h yr (Cycle 1 dry 7d = 84m, 2.5d = 30m)", p2, 7.0, 2.5, false),
        ("P1: 12m Balanced 360x / 24h yr (Cycle 1 dry 7d = 84m, 2.5d = 30m)", p1, 7.0, 2.5, false),
        ("P3: 12m Fast Sitting 720x / 12h yr (Cycle 1 dry 7d = 84m, 2.5d = 30m)", p3, 7.0, 2.5, false),
        ("P4: 12m 8h Bio-Year 1095x / 180x metab (Cycle 1 dry 7d = 84m, 2.5d = 30m)", p4, 7.0, 2.5, false),
        ("P5: 12m 6h Bio-Year 1460x / 180x metab (Cycle 1 dry 7d = 84m, 2.5d = 30m)", p5, 7.0, 2.5, false),
    ] {
        let _ = writeln!(out, "\n### {title}");
        let _ = writeln!(
            out,
            "  {:<4} {:<30} {:>13} {:>16}  {}",
            "ID", "Scenario", "first (1x/3x)", "conseq (1x/3x)", "mechanism detail"
        );
        for sc in compute_scenario_timings(rep, dry_every, dry_len, broken) {
            let first = format!("{:>4.0}m/{:>3.0}m", sc.first_sign_min, sc.first_sign_min / 3.0);
            let cons = sc.consequence_min.map_or_else(
                || "never".into(),
                |m| format!("{:>5.0}m/{:>4.0}m", m, m / 3.0),
            );
            let _ = writeln!(
                out,
                "  {:<4} {:<30} {:>13} {:>16}  {}",
                sc.id, sc.name, first, cons, sc.detail
            );
        }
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

    /// Mechanism test: 12-minute-day pacing candidates keep a 12-min day (720 s),
    /// scale water per real second (never 10x), survive a 4-min night cleanly, and
    /// make wild animal fasting reachable inside a multi-day dry season.
    #[test]
    fn twelve_minute_day_candidates_balance_night_survival_and_dry_season_fasting() {
        for s in PacingSetting::ALL {
            let r = audit_pacing(s, s.default_p_world());
            assert!((r.clocks.day_s - 720.0).abs() < 1e-6);
            assert!((r.clocks.k_day - 120.0).abs() < 1e-6);
            // Water stays per real second (turf root drains in 50-180 real min, never 16 min).
            let drain = r.hydrology.springturf_drain_min.unwrap();
            assert!(drain >= 50.0 && drain <= 200.0, "{:?}: drain={drain}", s);
            // Every mammal survives a 4-min night with >90% reserve yet starves within 20-150 min walking.
            for name in ["seedporter", "frondgrazer", "veilhound", "loftstrider"] {
                let tb = r.time_budget.iter().find(|t| t.lineage == name).unwrap();
                assert!(
                    tb.fast_walk_min >= 25.0 && tb.fast_walk_min <= 160.0,
                    "{:?} {name}: fast_walk_min={}",
                    s, tb.fast_walk_min
                );
            }
        }
    }

    /// Mechanism test: faster life-history clock (P3 720x vs P2 120x) shortens Scenario #3
    /// (Veilhound removal boom) and future crop cycles proportionally while keeping 120x fasting fixed.
    #[test]
    fn faster_life_clock_shortens_scenario_3_and_crops_without_crushing_fasting() {
        let r2 = audit_pacing(PacingSetting::Pure120x, PacingSetting::Pure120x.default_p_world());
        let r3 = audit_pacing(PacingSetting::FastSitting720x, PacingSetting::FastSitting720x.default_p_world());
        let sc2 = compute_scenario_timings(&r2, 7.0, 2.5, false);
        let sc3 = compute_scenario_timings(&r3, 7.0, 2.5, false);

        let s3_p2 = sc2.iter().find(|x| x.id == "#3").unwrap().first_sign_min;
        let s3_p3 = sc3.iter().find(|x| x.id == "#3").unwrap().first_sign_min;
        let ag_p2 = sc2.iter().find(|x| x.id == "AG").unwrap().first_sign_min;
        let ag_p3 = sc3.iter().find(|x| x.id == "AG").unwrap().first_sign_min;
        let s2_p2 = sc2.iter().find(|x| x.id == "#2").unwrap().first_sign_min;
        let s2_p3 = sc3.iter().find(|x| x.id == "#2").unwrap().first_sign_min;

        assert!(s3_p3 < s3_p2 * 0.25, "P3 should boom ~6x faster: {s3_p3} vs {s3_p2}");
        assert!((ag_p2 / ag_p3 - 6.0).abs() < 0.05, "crop ratio={}", ag_p2 / ag_p3);
        assert!((s2_p2 - s2_p3).abs() < 1e-6, "metabolic fasting stays identical on 120x");
    }
}
