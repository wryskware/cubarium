//! **Stage A1–A3 reproducible ecology audit (`eco_lint`)**: computes the audit's clock,
//! mass-unit, metabolism, gut/N-limitation, growth, reproduction, flora, hydrology,
//! carrying-capacity, 1× movement time-budget, and preset-provenance tables directly from
//! the sim's own resolved [`Params`] and laws ([`crate::fauna::laws`]).
//!
//! This module is a **report**, not a pass/fail gate: it pins no defaults and changes no
//! simulation behavior. Mechanism tests check the formulas on hand-built configs.

use std::collections::BTreeMap;
use std::f64::consts::PI;
use std::fmt::Write as _;
use std::path::Path;

use cubarium_voxel::material::Material;
use cubarium_voxel::weather::{NATURE_DAY_S, evaporation_scale};
use cubarium_voxel::{Config as WorldConfig, World};
use cubarium_voxel_fauna::{
    BirthMode, DT, Fauna, FaunaConfig, Food, Founder, FounderPhysiology,
};
use cubarium_voxel_flora::{Flora, FloraConfig, Species, Trophic};
use cubarium_voxel_sim::params::Params;
use serde::Serialize;

use crate::fauna::{Body, config as fauna_config, laws};

/// Display name for a lineage. The pack predator is always shown as `"veilhound"`.
pub fn display_founder(f: Founder) -> &'static str {
    match f {
        Founder::Chorister => "veilhound",
        _ => f.name(),
    }
}

/// Lineages that represent individual free-living bodies (excludes the worker-pool colony).
pub fn body_founders() -> Vec<Founder> {
    [
        Founder::Bellwing,
        Founder::RippleSnail,
        Founder::Blind,
        Founder::Capgnawer,
        Founder::Seedporter,
        Founder::Lanternjaw,
        Founder::Browser,
        Founder::Chorister,
        Founder::Loftstrider,
        Founder::Colonist,
    ]
    .into_iter()
    .collect()
}

/// Read-only snapshot of a loaded save directory's living stocks and population counts.
#[derive(Clone, Debug, Default, Serialize)]
pub struct SaveSnapshot {
    pub minute: u64,
    pub dry_land_m2: f64,
    pub open_water_m2: f64,
    pub total_footprint_m2: f64,
    pub weather_rh: f64,
    pub weather_temp_c: f64,
    pub transpiring_ground_m2: f64,
    pub transpiration_air_scale: f64,
    pub transpiration_full_moist_m3_per_game_day: f64,
    pub living_stands: BTreeMap<String, usize>,
    pub groundcover_faces: BTreeMap<String, f64>,
    pub groundcover_cured_faces: BTreeMap<String, f64>,
    pub standing_foliage: BTreeMap<String, f64>,
    pub max_leaf_npp_per_day: BTreeMap<String, f64>,
    pub low_browse_npp_per_day: f64,
    pub all_browse_npp_per_day: f64,
    pub litterfall_per_day: f64,
    pub cap_npp_per_day: f64,
    pub fruit_per_day: f64,
    pub nectar_per_day: f64,
    pub film_npp_per_day: f64,
    pub vine_faces: usize,
    pub standing_litter: f64,
    pub standing_carrion: f64,
    pub standing_film: f64,
    pub animals_total: BTreeMap<String, usize>,
    pub animals_adult: BTreeMap<String, usize>,
    pub colony_count: usize,
}

/// Resolve `(world_file, flora_file, fauna_file)` in a save directory, supporting both
/// app/session saves (`world-<tick>.voxel` / `.bin`, `flora-<tick>.bin`, `fauna-<tick>.bin`,
/// picking the newest tick) and study saves (`world.bin` / `world.voxel`, `flora.bin`, `fauna.bin`).
pub fn resolve_save_files(dir: &Path) -> Result<(std::path::PathBuf, std::path::PathBuf, std::path::PathBuf), String> {
    if !dir.is_dir() {
        return Err(format!("{} is not a save directory", dir.display()));
    }
    // 1. Check app/session ticked layout: `world-<tick>.voxel` or `world-<tick>.bin`.
    let mut best: Option<(u64, std::path::PathBuf)> = None;
    let entries = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let tick = name
            .strip_prefix("world-")
            .and_then(|s| s.strip_suffix(".voxel").or_else(|| s.strip_suffix(".bin")))
            .and_then(|n| n.parse::<u64>().ok());
        if let Some(t) = tick
            && best.as_ref().is_none_or(|(bt, _)| t > *bt)
        {
            best = Some((t, path));
        }
    }
    if let Some((tick, world_path)) = best {
        let flora_path = dir.join(format!("flora-{tick}.bin"));
        let fauna_path = dir.join(format!("fauna-{tick}.bin"));
        if flora_path.is_file() && fauna_path.is_file() {
            return Ok((world_path, flora_path, fauna_path));
        }
        return Err(format!(
            "{}: found {} but missing flora-{tick}.bin or fauna-{tick}.bin",
            dir.display(),
            world_path.display()
        ));
    }
    // 2. Fallback to plain study layout (`world.bin` or `world.voxel`, `flora.bin`, `fauna.bin`).
    let world_path = if dir.join("world.bin").is_file() {
        dir.join("world.bin")
    } else if dir.join("world.voxel").is_file() {
        dir.join("world.voxel")
    } else {
        return Err(format!(
            "{}: no world-<tick>.voxel, world.bin, or world.voxel found",
            dir.display()
        ));
    };
    let flora_path = dir.join("flora.bin");
    let fauna_path = dir.join("fauna.bin");
    if !flora_path.is_file() || !fauna_path.is_file() {
        return Err(format!(
            "{}: missing flora.bin or fauna.bin beside {}",
            dir.display(),
            world_path.display()
        ));
    }
    Ok((world_path, flora_path, fauna_path))
}

/// Load a save directory read-only and extract its resolved configs and living snapshot.
pub fn load_save(dir: &Path) -> Result<(WorldConfig, FloraConfig, FaunaConfig, SaveSnapshot), String> {
    let (world_path, flora_path, fauna_path) = resolve_save_files(dir)?;
    let read = |p: &Path| std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()));
    let world = World::load(&read(&world_path)?).map_err(|e| format!("world: {e:#}"))?;
    let flora = cubarium_voxel_flora::snapshot::decode_in_world(&read(&flora_path)?, &world)
        .map_err(|e| format!("flora: {e:#}"))?;
    let fauna = cubarium_voxel_sim::saved::decode_fauna_in_world(&read(&fauna_path)?, &world)
        .map_err(|e| format!("fauna: {e:#}"))?;
    let minute = match std::fs::read_to_string(dir.join("minute")) {
        Ok(text) => text
            .trim()
            .parse()
            .map_err(|e| format!("{}/minute: {e}", dir.display()))?,
        Err(_) => world.tick() / (60 * u64::from(cubarium_voxel_fauna::TICK_HZ)),
    };
    let snap = snapshot_from_layers(&world, &flora, &fauna, minute);
    Ok((
        world.config().clone(),
        flora.config().clone(),
        fauna.config().clone(),
        snap,
    ))
}

/// Extract a [`SaveSnapshot`] from in-memory layers (used by both [`load_save`] and tests).
pub fn snapshot_from_layers(
    world: &World,
    flora: &Flora,
    fauna: &Fauna,
    minute: u64,
) -> SaveSnapshot {
    let wcfg = world.config();
    let fcfg = flora.config();
    let voxel_m = wcfg.voxel_m;
    let face_area = voxel_m * voxel_m;
    let day_s = wcfg.day.day_s();
    let sun_up_s = day_s * wcfg.day.daylight;
    let night_s = day_s * (1.0 - wcfg.day.daylight);
    let pnf = wcfg.day.plant_night_factor;
    let eff_day_s = sun_up_s + night_s * pnf;

    let total_footprint_m2 = f64::from(wcfg.width) * f64::from(wcfg.depth) * face_area;
    let wv = world.view();
    let mut dry_faces = 0usize;
    let mut open_water_cols = 0usize;
    for z in 0..wcfg.depth {
        for x in 0..wcfg.width {
            let mut col_wet = false;
            for y in wv.supports_in_column(i64::from(x), z) {
                if wv.water_depth_m(i64::from(x), y, z) <= 0.005 {
                    dry_faces += 1;
                } else {
                    col_wet = true;
                }
            }
            if col_wet {
                open_water_cols += 1;
            }
        }
    }

    let fv = flora.view();
    let (stand_areas, field_areas) = flora.transpiring_ground_m2(wcfg);
    let tr_air = fcfg.transpiration_scale_of(&wv);
    let mut tr_ground_m2 = 0.0;
    let mut tr_m3_per_s = 0.0;
    for (st, &area) in fv.stands.iter().zip(stand_areas.iter()) {
        let sc = fcfg.species(st.species);
        tr_ground_m2 += area;
        tr_m3_per_s += sc.transpiration_m_per_s * area * tr_air;
    }
    let mut fk = 0usize;
    for cell in fv.field.cells() {
        for stock in &cell.stocks {
            let area = field_areas.get(fk).copied().unwrap_or(0.0);
            let sc = fcfg.species(stock.species);
            tr_ground_m2 += area;
            tr_m3_per_s += sc.transpiration_m_per_s * area * tr_air;
            fk += 1;
        }
    }
    let mut snap = SaveSnapshot {
        minute,
        dry_land_m2: dry_faces as f64 * face_area,
        open_water_m2: open_water_cols as f64 * face_area,
        total_footprint_m2,
        weather_rh: f64::from(wv.weather.rh),
        weather_temp_c: f64::from(wv.weather.temperature_c),
        transpiring_ground_m2: tr_ground_m2,
        transpiration_air_scale: tr_air,
        transpiration_full_moist_m3_per_game_day: tr_m3_per_s * day_s,
        vine_faces: fv.cover.face_count(),
        ..SaveSnapshot::default()
    };

    let prod = fcfg.productivity_scale.max(0.0);
    // Living stands.
    for st in fv.stands {
        let sc = fcfg.species(st.species);
        let name = st.species.name().to_string();
        *snap.living_stands.entry(name.clone()).or_insert(0) += 1;
        *snap.standing_foliage.entry(name.clone()).or_insert(0.0) += st.foliage;

        if sc.trophic == Trophic::Saprotroph {
            let cap_npp = sc.foliage_rate * st.wood * day_s;
            snap.cap_npp_per_day += cap_npp;
            *snap.max_leaf_npp_per_day.entry(name).or_insert(0.0) += cap_npp;
        } else if !st.cured {
            let gpp = sc.assimilation * prod * st.foliage * sun_up_s;
            let resp = sc.maintenance * st.wood * eff_day_s;
            let net = ((gpp - resp).max(0.0) / (1.0 + sc.build))
                .min(sc.foliage_rate * prod * st.wood * sun_up_s);
            let sen = sc.senescence * st.foliage * eff_day_s;
            *snap.max_leaf_npp_per_day.entry(name).or_insert(0.0) += net;
            snap.all_browse_npp_per_day += net;
            if sc.crown_height_m[1] <= 1.2 {
                snap.low_browse_npp_per_day += net;
            } else if st.species == Species::Bloomcrown {
                snap.low_browse_npp_per_day += 0.25 * net;
            }
            snap.litterfall_per_day += sen;

            if sc.profile_index(st.wood) >= 1 {
                if sc.fruit_cap > 0.0 && sc.fruit_per_s > 0.0 {
                    let cycle = (sc.fruit_rest_s + sc.flower_s + sc.fruit_drop_s).max(1.0);
                    let per_crop = (sc.fruit_cap * prod).min(sc.fruit_per_s * prod * sc.fruit_drop_s * wcfg.day.daylight);
                    snap.fruit_per_day += per_crop * (day_s / cycle);
                }
                if sc.nectar_per_s > 0.0 && sc.nectar_cap > 0.0 {
                    let flower_share = if sc.flower_s > 0.0 {
                        sc.flower_s / (sc.fruit_rest_s + sc.flower_s + sc.fruit_drop_s).max(1.0)
                    } else {
                        1.0
                    };
                    snap.nectar_per_day += sc.nectar_per_s * prod * sun_up_s * flower_share;
                }
            }
        }
    }

    // Groundcover field.
    for cell in fv.field.cells() {
        let faces = f64::from(cell.faces);
        for s in &cell.stocks {
            let sc = fcfg.species(s.species);
            let name = s.species.name().to_string();
            *snap.groundcover_faces.entry(name.clone()).or_insert(0.0) += s.cover * faces;
            if s.cured {
                *snap.groundcover_cured_faces.entry(name.clone()).or_insert(0.0) += s.cover * faces;
            }
            *snap.standing_foliage.entry(name.clone()).or_insert(0.0) += s.foliage;
            if !s.cured {
                let gpp = sc.assimilation * prod * s.foliage * sun_up_s;
                let resp = sc.maintenance * s.wood * eff_day_s;
                let net = ((gpp - resp).max(0.0) / (1.0 + sc.build))
                    .min(sc.foliage_rate * prod * s.wood * sun_up_s);
                let sen = sc.senescence * s.foliage * eff_day_s;
                *snap.max_leaf_npp_per_day.entry(name).or_insert(0.0) += net;
                snap.all_browse_npp_per_day += net;
                snap.low_browse_npp_per_day += net;
                snap.litterfall_per_day += sen;
            }
        }
    }

    // Latticevine nectar and fruit.
    let lv = &fcfg.latticevine;
    let vine_faces = fv.cover.face_count() as f64;
    snap.nectar_per_day += vine_faces * lv.nectar_per_face_s * prod * day_s;
    snap.fruit_per_day += vine_faces * lv.fruit_per_face_s * prod * day_s;

    // Ground pools & glassfilm.
    let mut film_sites = 0usize;
    for g in fv.ground {
        snap.standing_litter += g.litter;
        snap.standing_carrion += g.carrion;
        snap.standing_film += g.film;
        if g.film > 0.0 {
            film_sites += 1;
        }
    }
    let film_area = film_sites as f64 * face_area;
    snap.film_npp_per_day =
        film_area * fcfg.film_capacity_per_m2 * fcfg.film_growth_per_s * prod * sun_up_s * 0.25;

    // Fauna counts.
    let av = fauna.view();
    for a in av.animals {
        let Some(f) = a.founder else { continue };
        if f == Founder::Colony {
            snap.colony_count += 1;
            continue;
        }
        let key = display_founder(f).to_string();
        *snap.animals_total.entry(key.clone()).or_insert(0) += 1;
        let birth_body = fauna.config().founder(f).core.birth_body;
        if a.body >= birth_body {
            *snap.animals_adult.entry(key).or_insert(0) += 1;
        }
    }

    snap
}

#[derive(Clone, Debug, Serialize)]
pub struct ClockSummary {
    pub day_s: f64,
    pub daylight: f64,
    pub sun_up_s: f64,
    pub night_s: f64,
    pub k_day: f64,
    pub year_days: f64,
    pub year_s: f64,
    pub dry_season_enabled: bool,
    pub dry_season_phase_days: f64,
    pub dry_season_cycle0_wet_days: f64,
    pub dry_season_days: f64,
    pub dry_season_len_step_days: f64,
    pub dry_season_len_max_days: f64,
    pub dry_season_wet_step_days: f64,
    pub dry_season_wet_min_days: f64,
    pub k_year: f64,
    pub k_year_over_k_day: f64,
    pub weather_speed: f64,
    pub plant_night_factor: f64,
    pub voxel_m: f64,
    pub width: u32,
    pub depth: u32,
    pub footprint_m2: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct FloraRow {
    pub species: String,
    pub kind: String, // "gc", "stand", "vine"
    pub foliage_kg_per_unit: Option<f64>,
    pub wood_max: f64,
    pub alpha: f64,
    pub p_max: f64,
    pub ass_per_day: f64,
    pub mnt_per_day: f64,
    pub leaf_life_days: Option<f64>,
    pub fg_rate_per_day: f64,
    pub wd_rate_per_day: Option<f64>,
    pub night_drain_pct: Option<f64>,
    pub night_drain_unscaled_pct: Option<f64>,
    pub area_m2: f64,
    pub p_max_per_m2: f64,
    pub gpp_per_m2_day: f64,
    pub max_npp_per_m2_day: f64,
    pub fg_cap_per_m2_day: f64,
    pub sen_litter_per_m2_day: f64,
    pub transpiration_mm_per_sim_h: f64,
    pub transpiration_mm_per_game_day: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct HydrologySummary {
    pub rain_r0_mm_per_sim_h: f64,
    pub downpour_mm_per_sim_h: f64,
    pub drizzle_mm_per_sim_h: f64,
    pub evap_ref_rh: f64,
    pub evap_ref_temp_c: f64,
    pub evap_nominal_mm_per_sim_h: f64,
    pub evap_nominal_mm_per_game_day: f64,
    pub evap_eval_label: String,
    pub evap_scaled_mm_per_sim_h: f64,
    pub evap_scaled_mm_per_game_day: f64,
    pub open_water_m2: Option<f64>,
    pub evap_scaled_m3_per_game_day: Option<f64>,
    pub transpiring_ground_m2: Option<f64>,
    pub transpiration_air_scale: Option<f64>,
    pub transpiration_full_moist_m3_per_game_day: Option<f64>,
    pub soil_avail_mm_per_m: f64,
    pub springturf_root_depth_m: f64,
    pub springturf_root_avail_mm: f64,
    pub springturf_drain_min: Option<f64>,
    pub litter_tau_h: f64,
    pub litter_tau_days: f64,
    pub wood_tau_h: f64,
    pub wood_tau_days: f64,
    pub carrion_tau_h: f64,
    pub carrion_tau_days: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct DietFoodRow {
    pub lineage: String,
    pub food: String,
    pub stomach_k: f64,
    pub mass_exponent: f64,
    pub tau_s: f64,
    pub yield_frac: f64,
    pub protein_digestibility: f64,
    pub scope_e_adult: f64,
    pub scope_n_adult: f64,
    pub scope_n_newborn: f64,
    pub bite_over_gut: f64,
    pub growth_cap_h: f64,
    pub hours_to_breed: Option<f64>,
    pub hours_to_adult: Option<f64>,
    pub breed_pct_of_lifespan: Option<f64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct FaunaRow {
    pub lineage: String,
    pub adult_length_m: f64,
    pub adult_width_m: f64,
    pub adult_height_m: f64,
    pub box_vol_m3: f64,
    pub mass_scale: f64,
    pub body_max: f64,
    pub birth_body: f64,
    pub body_min: f64,
    pub density_vs_frondgrazer: f64,
    pub upkeep_per_day: f64,
    pub motor_over_upkeep: f64,
    pub sleep_upkeep: f64,
    pub reserve_cap: f64,
    pub fuel_cap: f64,
    pub fasting_awake_days: f64,
    pub lifespan_h: f64,
    pub lifespan_days: f64,
    pub lifespan_years: f64,
    pub lifetime_turnovers: f64,
    pub primary_food: String,
    pub primary_yield: f64,
    pub typical_daily_raw_need: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct ReproRow {
    pub lineage: String,
    pub breeds: bool,
    pub mode: String,
    pub breed_over_max: f64,
    pub unit_cost: f64,
    pub unit_cost_pct_adult: f64,
    pub per_event: u32,
    pub gestation_h: f64,
    pub interval_h: f64,
    pub hold_min: f64,
    pub litters_per_year: u32,
    pub brood_share: f64,
    pub event_cost_over_reserve_cap: f64,
    pub potential_young_per_year: f64,
    pub potential_young_per_life: f64,
    pub gestation_share_of_surplus: f64,
    pub nursing_share_of_surplus: f64,
    pub provisioning_share_of_surplus: f64,
    pub healing_share_of_surplus: f64,
}

/// Stage A2 Gap 1: carrying capacity vs observed save counts.
#[derive(Clone, Debug, Serialize)]
pub struct CarryingRow {
    pub lineage: String,
    pub guild_resource: String,
    pub supply_per_day: f64,
    pub adult_raw_need_per_day: f64,
    pub adults_at_20pct_offtake: f64,
    pub adults_at_100pct_offtake: f64,
    pub save_adults: Option<usize>,
    pub save_total: Option<usize>,
}

/// Stage A2 Gap 2 + Stage B Note 6: 1× real-time feeding and search/travel time budget.
#[derive(Clone, Debug, Serialize)]
pub struct TimeBudgetRow {
    pub lineage: String,
    pub primary_food: String,
    pub cruise_m_per_s: f64,
    pub awake_min_per_day: f64,
    pub eat_min_full_stock: f64,
    pub eat_share_full_pct: f64,
    pub eat_share_half_pct: f64,
    pub search_min_per_day: f64,
    pub search_share_pct: f64,
    pub forage_total_pct: f64,
    pub bite_mult_for_20pct: f64,
    pub gut_duty_cycle_pct: f64,
    pub fast_awake_min: f64,
    pub fast_walk_min: f64,
    pub fast_walk_m: f64,
    pub fast_walk_over_half_world: f64,
    pub kills_per_day_note: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct AuditReport {
    pub source_label: String,
    pub clocks: ClockSummary,
    pub flora: Vec<FloraRow>,
    pub hydrology: HydrologySummary,
    pub fauna: Vec<FaunaRow>,
    pub diets: Vec<DietFoodRow>,
    pub repro: Vec<ReproRow>,
    pub carrying_source: String,
    pub carrying: Vec<CarryingRow>,
    pub time_budget: Vec<TimeBudgetRow>,
    pub flags: Vec<String>,
}

fn food_mineral(flora: &FloraConfig, fauna: &FaunaConfig, food: Food) -> f64 {
    match food {
        Food::Foliage => flora.vaulttree.n_tissue,
        Food::CapTissue => flora.glowcap.n_tissue,
        Food::Film => flora.film_n_tissue,
        Food::Carrion => fauna.founder(Founder::Browser).core.n_tissue,
        Food::Larva => fauna.founder(Founder::Bellwing).core.n_tissue,
        Food::Nectar => flora.bloomcrown.nectar_mineral_fraction,
        Food::Fruit => flora.lanternberry.fruit_mineral_fraction,
        Food::Litter => fauna.founding.starter_litter_mineral_fraction,
    }
}

fn primary_food_of(f: Founder, ph: &FounderPhysiology) -> Food {
    let pref: &[Food] = match f {
        Founder::Blind => &[Food::Litter, Food::Carrion],
        Founder::Capgnawer => &[Food::CapTissue, Food::Litter],
        Founder::Seedporter => &[Food::Fruit, Food::Larva, Food::Carrion],
        Founder::Colonist => &[Food::Carrion, Food::Fruit],
        _ => &[],
    };
    for &fd in pref {
        if ph.diet.eats(fd) {
            return fd;
        }
    }
    ph.diet.foods().next().unwrap_or(Food::Foliage)
}

fn full_stomach_rates(
    fauna: &FaunaConfig,
    f: Founder,
    body: f64,
    food: Food,
    mineral: f64,
) -> (f64, f64, f64) {
    let k = fauna.founder(f).gut.capacity(body);
    let mut b = Body {
        body,
        ..Body::default()
    };
    b.stomach[food.index()] = k;
    b.stomach_mineral[food.index()] = Some(mineral * k);
    let fl = laws::digest(fauna, f, &mut b, DT);
    (fl.digested / DT, b.reserve / DT, b.fuel / DT)
}

/// Simulate gut-limited structural growth from `body_min` to `target_body` (awake rest,
/// stomach continuously full of `food`, zero motor cost). Returns hours or `None` if stalled.
fn simulate_growth_hours(
    fauna: &FaunaConfig,
    flora: &FloraConfig,
    f: Founder,
    food: Food,
    target_body: f64,
) -> Option<f64> {
    let ph = fauna.founder(f);
    let sc = &ph.core;
    let mineral = food_mineral(flora, fauna, food);
    let mut b = sc.body_min;
    if !(b > 0.0) || b >= target_body {
        return Some(0.0);
    }
    let tau = ph.gut.digestion_s[food.index()];
    if !(tau > 0.0) {
        return None;
    }
    let y = ph.yield_for(food).clamp(0.0, 1.0);
    let pd = ph.digestibility_for(food).clamp(0.0, 1.0);
    let funded_y = if sc.n_tissue > 0.0 {
        y.min((pd * mineral) / sc.n_tissue).max(0.0)
    } else {
        y
    };
    let dt = 60.0;
    let max_s = 3600.0 * 300.0;
    let mut t = 0.0;
    while b < target_body && t < max_s {
        let rate_mult = ph.gut.throughput_factor(b, sc.body_max)
            * fauna.digestion_food_factor(f, b, food);
        let raw_s = ph.gut.capacity(b) * rate_mult / tau;
        let to_res = raw_s * funded_y;
        let to_fuel = raw_s * (y - funded_y).max(0.0);
        let upk = sc.maintenance_per_s * b;
        let net_res = to_res - (upk - to_fuel).max(0.0);
        if net_res <= 1e-12 {
            return None;
        }
        let built = sc.growth_max_per_s.min(net_res) * dt;
        b += built;
        t += dt;
    }
    if b >= target_body {
        Some(t / 3600.0)
    } else {
        None
    }
}

/// Build an [`AuditReport`] from a [`Params`] (applying any landform water cycle and
/// rescaling flora to `world.voxel_m`, matching [`World::new`]).
pub fn audit_params(params: &Params, label: impl Into<String>) -> AuditReport {
    let mut world = params.world.clone();
    if let Some(water) = world.landform.water().copied() {
        water.cycle_into(&mut world);
    }
    let flora = params.flora_for_world();
    audit_resolved(&world, &flora, &params.fauna, None, label)
}

/// Build an [`AuditReport`] from already-resolved configs (where `flora` is already at
/// `world.voxel_m`), plus an optional [`SaveSnapshot`].
pub fn audit_resolved(
    world: &WorldConfig,
    flora: &FloraConfig,
    fauna: &FaunaConfig,
    save: Option<&SaveSnapshot>,
    label: impl Into<String>,
) -> AuditReport {
    let voxel_m = world.voxel_m;
    let face_area = voxel_m * voxel_m;
    let day_s = world.day.day_s();
    let daylight = world.day.daylight;
    let sun_up_s = day_s * daylight;
    let night_s = day_s * (1.0 - daylight);
    let pnf = world.day.plant_night_factor;
    let eff_day_s = sun_up_s + night_s * pnf;
    let year_days = if world.climate.bio_year_days > 0.0 {
        world.climate.bio_year_days
    } else {
        40.0
    };
    let year_s = year_days * day_s;
    let k_day = NATURE_DAY_S / day_s;
    let k_year = (365.0 * NATURE_DAY_S) / year_s;
    let weather_speed = world
        .climate
        .weather_speed
        .factor(&world.day, world.climate.auto_speed_exponent);
    let footprint_m2 = f64::from(world.width) * f64::from(world.depth) * face_area;

    let clocks = ClockSummary {
        day_s,
        daylight,
        sun_up_s,
        night_s,
        k_day,
        year_days,
        year_s,
        dry_season_enabled: world.climate.dry_season,
        dry_season_phase_days: world.climate.dry_season_phase_days,
        dry_season_cycle0_wet_days: (world.climate.dry_season_every_days - world.climate.dry_season_len_days).max(0.0),
        dry_season_days: world.climate.dry_season_len_days,
        dry_season_len_step_days: world.climate.dry_season_len_step_days,
        dry_season_len_max_days: world.climate.dry_season_len_max_days,
        dry_season_wet_step_days: world.climate.dry_season_wet_step_days,
        dry_season_wet_min_days: world.climate.dry_season_wet_min_days,
        k_year,
        k_year_over_k_day: k_year / k_day,
        weather_speed,
        plant_night_factor: pnf,
        voxel_m,
        width: world.width,
        depth: world.depth,
        footprint_m2,
    };

    // §1.2a + §1.5 Flora rows.
    let mut flora_rows = Vec::new();
    let mut springturf_tr_m_per_s = 0.0;
    for sp in Species::ALL {
        let sc = flora.species(sp);
        let p_max = sc.alpha * sc.wood_max;
        let area_m2 = if sc.ground_cover {
            face_area
        } else {
            (PI * sc.crown_radius_m[1] * sc.crown_radius_m[1]).max(face_area)
        };
        let night_drain_pct = if sc.reserve_cap > 0.0 {
            Some((sc.maintenance * pnf * night_s) / sc.reserve_cap * 100.0)
        } else {
            None
        };
        let night_drain_unscaled_pct = if sc.reserve_cap > 0.0 {
            Some((sc.maintenance * night_s) / sc.reserve_cap * 100.0)
        } else {
            None
        };
        let leaf_area_m2 = p_max * sc.foliage_kg_per_unit * sc.specific_leaf_area_m2_per_kg;
        let cover_frac = if area_m2 > 0.0 {
            (leaf_area_m2 / area_m2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let tr_m_per_s = sc.transpiration_m_per_s * cover_frac;
        if sp == Species::Springturf {
            springturf_tr_m_per_s = tr_m_per_s;
        }
        let prod = if sc.trophic == Trophic::Photo { flora.productivity_scale.max(0.0) } else { 1.0 };
        let gpp_d = sc.assimilation * prod * p_max * sun_up_s;
        let resp_d = sc.maintenance * sc.wood_max * eff_day_s;
        let max_npp_d = (gpp_d - resp_d).max(0.0) / (1.0 + sc.build);
        let fg_cap_d = sc.foliage_rate * prod * sc.wood_max * sun_up_s;
        let sen_d = sc.senescence * p_max * eff_day_s;
        let leaf_life_days = (sc.senescence > 0.0).then(|| 1.0 / (sc.senescence * day_s));

        flora_rows.push(FloraRow {
            species: sp.name().to_string(),
            kind: if sc.ground_cover { "gc" } else { "stand" }.to_string(),
            foliage_kg_per_unit: Some(sc.foliage_kg_per_unit),
            wood_max: sc.wood_max,
            alpha: sc.alpha,
            p_max,
            ass_per_day: sc.assimilation * prod * day_s,
            mnt_per_day: sc.maintenance * day_s,
            leaf_life_days,
            fg_rate_per_day: sc.foliage_rate * prod * day_s,
            wd_rate_per_day: Some(sc.wood_rate * prod * day_s),
            night_drain_pct,
            night_drain_unscaled_pct,
            area_m2,
            p_max_per_m2: p_max / area_m2,
            gpp_per_m2_day: gpp_d / area_m2,
            max_npp_per_m2_day: max_npp_d / area_m2,
            fg_cap_per_m2_day: fg_cap_d / area_m2,
            sen_litter_per_m2_day: sen_d / area_m2,
            transpiration_mm_per_sim_h: tr_m_per_s * 3600.0 * 1000.0,
            transpiration_mm_per_game_day: tr_m_per_s * day_s * 1000.0,
        });
    }
    // Latticevine row (already rescaled to `flora.voxel_m`).
    let lv = &flora.latticevine;
    let lv_area = flora.voxel_m * flora.voxel_m;
    let lv_tr_m_per_s = lv.transpiration_m3_per_s / lv_area;
    let lv_alpha = if lv.runner_mass > 0.0 {
        lv.leaf_mass / lv.runner_mass
    } else {
        0.0
    };
    let lv_prod = flora.productivity_scale.max(0.0);
    flora_rows.push(FloraRow {
        species: "latticevine".to_string(),
        kind: "vine".to_string(),
        foliage_kg_per_unit: None,
        wood_max: lv.runner_mass,
        alpha: lv_alpha,
        p_max: lv.leaf_mass,
        ass_per_day: if lv.leaf_mass > 0.0 {
            lv.assimilation * lv_prod * day_s / lv.leaf_mass
        } else {
            0.0
        },
        mnt_per_day: if lv.leaf_mass > 0.0 {
            lv.leaf_upkeep * day_s / lv.leaf_mass
        } else {
            0.0
        },
        leaf_life_days: None,
        fg_rate_per_day: lv.regrow_rate * lv_prod * day_s,
        wd_rate_per_day: None,
        night_drain_pct: None,
        night_drain_unscaled_pct: None,
        area_m2: lv_area,
        p_max_per_m2: lv.leaf_mass / lv_area,
        gpp_per_m2_day: lv.assimilation * lv_prod * sun_up_s / lv_area,
        max_npp_per_m2_day: (lv.assimilation * lv_prod * sun_up_s - lv.leaf_upkeep * eff_day_s).max(0.0)
            / lv_area,
        fg_cap_per_m2_day: lv.regrow_rate * lv_prod * lv.leaf_mass * sun_up_s / lv_area,
        sen_litter_per_m2_day: 0.0,
        transpiration_mm_per_sim_h: lv_tr_m_per_s * 3600.0 * 1000.0,
        transpiration_mm_per_game_day: lv_tr_m_per_s * day_s * 1000.0,
    });

    // §1.2b Hydrology & decomposition.
    let r0 = world.rain_m_per_s;
    let evap = world.evaporation_m_per_s;
    let evap_ref_rh = (1.0 - world.climate.evaporation_rh_span).clamp(0.0, 1.0);
    let evap_ref_temp_c = world.climate.temperature_c;
    let (evap_eval_label, eval_rh, eval_t) = if let Some(s) = save {
        (
            format!("save instant RH={:.2}, T={:.1}C", s.weather_rh, s.weather_temp_c),
            s.weather_rh,
            s.weather_temp_c,
        )
    } else {
        (
            format!("illustrative RH=0.80, T={:.1}C", evap_ref_temp_c),
            0.80,
            evap_ref_temp_c,
        )
    };
    let evap_scale = if world.closed_water_budget {
        evaporation_scale(&world.climate, eval_rh, eval_t)
    } else {
        1.0
    };
    let evap_scaled = evap * evap_scale;
    let open_water_m2 = save.map(|s| s.open_water_m2);
    let evap_scaled_m3_per_game_day = open_water_m2.map(|a| evap_scaled * day_s * a);
    let mats = &world.materials;
    let avail_frac = mats.pore_capacity(Material::Soil)
        * (mats.field_capacity(Material::Soil) - mats.wilting_point(Material::Soil)).max(0.0);
    let st_root_depth_m = f64::from(flora.springturf.rooting_depth) * flora.voxel_m;
    let st_root_avail_m = avail_frac * st_root_depth_m;
    let springturf_drain_min = (springturf_tr_m_per_s > 0.0)
        .then(|| (st_root_avail_m / springturf_tr_m_per_s) / 60.0);
    let tau_h = |r: f64| if r > 0.0 { (1.0 / r) / 3600.0 } else { f64::INFINITY };
    let tau_d = |r: f64| if r > 0.0 { (1.0 / r) / day_s } else { f64::INFINITY };

    let hydrology = HydrologySummary {
        rain_r0_mm_per_sim_h: r0 * 3600.0 * 1000.0,
        downpour_mm_per_sim_h: r0 * world.climate.downpour.rate_r0 * 3600.0 * 1000.0,
        drizzle_mm_per_sim_h: r0 * world.climate.drizzle.rate_r0 * 3600.0 * 1000.0,
        evap_ref_rh,
        evap_ref_temp_c,
        evap_nominal_mm_per_sim_h: evap * 3600.0 * 1000.0,
        evap_nominal_mm_per_game_day: evap * day_s * 1000.0,
        evap_eval_label,
        evap_scaled_mm_per_sim_h: evap_scaled * 3600.0 * 1000.0,
        evap_scaled_mm_per_game_day: evap_scaled * day_s * 1000.0,
        open_water_m2,
        evap_scaled_m3_per_game_day,
        transpiring_ground_m2: save.map(|s| s.transpiring_ground_m2),
        transpiration_air_scale: save.map(|s| s.transpiration_air_scale),
        transpiration_full_moist_m3_per_game_day: save
            .map(|s| s.transpiration_full_moist_m3_per_game_day),
        soil_avail_mm_per_m: avail_frac * 1000.0,
        springturf_root_depth_m: st_root_depth_m,
        springturf_root_avail_mm: st_root_avail_m * 1000.0,
        springturf_drain_min,
        litter_tau_h: tau_h(flora.decomposition),
        litter_tau_days: tau_d(flora.decomposition),
        wood_tau_h: tau_h(flora.wood_decomposition),
        wood_tau_days: tau_d(flora.wood_decomposition),
        carrion_tau_h: tau_h(flora.carrion_decomposition),
        carrion_tau_days: tau_d(flora.carrion_decomposition),
    };

    // §1.3 & §1.4 Fauna metabolism, diets, growth, reproduction & care.
    let fg = fauna.founder(Founder::Browser);
    let fg_vol = fg.adult_length_m * fg.adult_width_m * fg.adult_height_m;
    let fg_dens = if fg_vol > 0.0 {
        fg.core.body_max / fg_vol
    } else {
        1.0
    };

    let mut fauna_rows = Vec::new();
    let mut diet_rows = Vec::new();
    let mut repro_rows = Vec::new();
    let mut time_budget_rows = Vec::new();
    let mut daily_need_by_founder = [0.0_f64; Founder::COUNT];

    let typical_awake = daylight;
    let typical_motor_effort = 0.3;

    for f in body_founders() {
        let ph = fauna.founder(f);
        let sc = &ph.core;
        let name = display_founder(f).to_string();
        let vol = ph.adult_length_m * ph.adult_width_m * ph.adult_height_m;
        let dens = if vol > 0.0 && fg_dens > 0.0 {
            (sc.body_max / vol) / fg_dens
        } else {
            0.0
        };
        let upk_d = sc.maintenance_per_s * day_s;
        let mot_over_upk = if sc.maintenance_per_s > 0.0 {
            ph.motor_respiration_per_s / sc.maintenance_per_s
        } else {
            0.0
        };
        let fast_awake_days = if upk_d > 0.0 {
            (sc.reserve_cap + sc.fuel_cap) / upk_d
        } else {
            f64::INFINITY
        };
        let life_h = sc.lifespan_median_s / 3600.0;
        let life_d = sc.lifespan_median_s / day_s;
        let life_y = sc.lifespan_median_s / year_s;
        let turnovers = sc.maintenance_per_s * sc.lifespan_median_s;

        let p_food = primary_food_of(f, ph);
        let p_yield = ph.yield_for(p_food).clamp(1e-9, 1.0);
        let upk_typ_s = laws::upkeep_per_s(ph, sc.body_max, typical_awake);
        let mot_typ_s = laws::motor_per_s(ph, sc.body_max, typical_awake, typical_motor_effort);
        let typical_cost_s = upk_typ_s + mot_typ_s;
        let typical_daily_raw_need = (typical_cost_s * day_s) / p_yield;
        daily_need_by_founder[f.index()] = typical_daily_raw_need;

        fauna_rows.push(FaunaRow {
            lineage: name.clone(),
            adult_length_m: ph.adult_length_m,
            adult_width_m: ph.adult_width_m,
            adult_height_m: ph.adult_height_m,
            box_vol_m3: vol,
            mass_scale: ph.mass_scale,
            body_max: sc.body_max,
            birth_body: sc.birth_body,
            body_min: sc.body_min,
            density_vs_frondgrazer: dens,
            upkeep_per_day: upk_d,
            motor_over_upkeep: mot_over_upk,
            sleep_upkeep: ph.sleep_upkeep,
            reserve_cap: sc.reserve_cap,
            fuel_cap: sc.fuel_cap,
            fasting_awake_days: fast_awake_days,
            lifespan_h: life_h,
            lifespan_days: life_d,
            lifespan_years: life_y,
            lifetime_turnovers: turnovers,
            primary_food: p_food.name().to_string(),
            primary_yield: p_yield,
            typical_daily_raw_need,
        });

        // Per-food diet & growth rows.
        let mut best_reserve_gain_s = 0.0_f64;
        let empty_adult = Body {
            body: sc.body_max,
            ..Body::default()
        };
        let bite_adult_s = laws::bite_want(ph, &empty_adult, DT) / DT;

        for fd in ph.diet.foods() {
            let mineral = food_mineral(flora, fauna, fd);
            let tau = ph.gut.digestion_s[fd.index()];
            let y = ph.yield_for(fd).clamp(0.0, 1.0);
            let pd = ph.digestibility_for(fd).clamp(0.0, 1.0);
            let upk_a = laws::upkeep_per_s(ph, sc.body_max, 1.0);
            let ceil_e = laws::gut_ceiling_per_s(fauna, f, sc.body_max, fd);
            let (raw_a, to_res_a, to_fuel_a) =
                full_stomach_rates(fauna, f, sc.body_max, fd, mineral);
            let scope_e_adult = if upk_a > 0.0 { ceil_e / upk_a } else { 0.0 };
            let scope_n_adult = if upk_a > 0.0 { to_res_a / upk_a } else { 0.0 };
            let res_gain_s = to_res_a - (typical_cost_s - to_fuel_a).max(0.0);
            best_reserve_gain_s = best_reserve_gain_s.max(res_gain_s);

            let upk_j = laws::upkeep_per_s(ph, sc.body_min, 1.0);
            let (_, to_res_j, _) = full_stomach_rates(fauna, f, sc.body_min, fd, mineral);
            let scope_n_newborn = if upk_j > 0.0 { to_res_j / upk_j } else { 0.0 };

            let bite_fd = if fd == Food::Foliage {
                bite_adult_s * ph.foliage_handling
            } else {
                bite_adult_s
            };
            let bite_over_gut = if raw_a > 0.0 { bite_fd / raw_a } else { 0.0 };
            let growth_cap_h = if sc.growth_max_per_s > 0.0 {
                (sc.body_max - sc.body_min).max(0.0) / (sc.growth_max_per_s * 3600.0)
            } else {
                f64::INFINITY
            };
            let hours_to_breed = simulate_growth_hours(fauna, flora, f, fd, sc.birth_body);
            let hours_to_adult = simulate_growth_hours(fauna, flora, f, fd, sc.body_max * 0.99);
            let breed_pct = hours_to_breed.map(|h| if life_h > 0.0 { h / life_h * 100.0 } else { 0.0 });

            diet_rows.push(DietFoodRow {
                lineage: name.clone(),
                food: fd.name().to_string(),
                stomach_k: ph.gut.stomach_k,
                mass_exponent: ph.gut.mass_exponent,
                tau_s: tau,
                yield_frac: y,
                protein_digestibility: pd,
                scope_e_adult,
                scope_n_adult,
                scope_n_newborn,
                bite_over_gut,
                growth_cap_h,
                hours_to_breed,
                hours_to_adult,
                breed_pct_of_lifespan: breed_pct,
            });
        }

        // Reproduction & care ledger.
        let r = sc.reproduction;
        let mode_str = if !r.breeds {
            "Colony"
        } else {
            match (f, r.mode) {
                (Founder::Bellwing, _) => "Larva",
                (Founder::Lanternjaw, BirthMode::Eggs) => "DormantEgg",
                (_, BirthMode::Eggs) => "Eggs",
                (_, BirthMode::Gestation) => "Gestation",
            }
        };
        let is_egg = matches!(r.mode, BirthMode::Eggs) || f == Founder::Bellwing;
        let unit_cost = if is_egg { r.egg_organic } else { sc.birth_cost };
        let per_event = if f == Founder::Chorister {
            4
        } else if is_egg {
            r.clutch_max.max(r.clutch_size).max(1)
        } else {
            r.young_per_birth.max(1)
        };
        let cyc_s = (if r.mode == BirthMode::Gestation {
            r.gestation_s
        } else {
            0.0
        }) + r.birth_interval_s
            + r.surplus_hold_s;
        let pot_yr = if !r.breeds {
            0.0
        } else if r.litters_per_year > 0 {
            f64::from(r.litters_per_year) * f64::from(per_event)
        } else if cyc_s > 0.0 {
            (year_s / cyc_s) * f64::from(per_event)
        } else {
            0.0
        };
        let pot_life = pot_yr * (0.7 * life_y);
        let res_cap_ad = sc.reserve_of(sc.body_max);
        let ev_over_res = if r.breeds && res_cap_ad > 0.0 {
            (unit_cost * f64::from(per_event)) / res_cap_ad
        } else {
            0.0
        };

        let gest_draw_s = if r.breeds && r.mode == BirthMode::Gestation && r.gestation_s > 0.0 {
            (sc.birth_cost * f64::from(r.young_per_birth.max(1))) / r.gestation_s
        } else {
            0.0
        };
        let nurse_s = if ph.nursing.on() {
            ph.nursing.nurse_rate_per_s * sc.body_max
        } else {
            0.0
        };
        let prov_s = ph
            .pack
            .map_or(0.0, |k| k.provision_rate_per_s * sc.body_max);
        let heal_cost = ph.heal_cost.unwrap_or(fauna.predation.heal_cost);
        let heal_s = heal_cost * sc.body_max * fauna.predation.wound_heal_per_s;
        let share = |c: f64| {
            if c > 0.0 && best_reserve_gain_s > 0.0 {
                c / best_reserve_gain_s
            } else {
                0.0
            }
        };

        repro_rows.push(ReproRow {
            lineage: name.clone(),
            breeds: r.breeds,
            mode: mode_str.to_string(),
            breed_over_max: if sc.body_max > 0.0 {
                sc.birth_body / sc.body_max
            } else {
                0.0
            },
            unit_cost,
            unit_cost_pct_adult: if sc.body_max > 0.0 {
                unit_cost / sc.body_max * 100.0
            } else {
                0.0
            },
            per_event,
            gestation_h: r.gestation_s / 3600.0,
            interval_h: r.birth_interval_s / 3600.0,
            hold_min: r.surplus_hold_s / 60.0,
            litters_per_year: r.litters_per_year,
            brood_share: r.brood_share,
            event_cost_over_reserve_cap: ev_over_res,
            potential_young_per_year: pot_yr,
            potential_young_per_life: pot_life,
            gestation_share_of_surplus: share(gest_draw_s),
            nursing_share_of_surplus: share(nurse_s),
            provisioning_share_of_surplus: share(prov_s),
            healing_share_of_surplus: share(heal_s),
        });

        // Stage A2 Gap 2: 1× real-time feeding & travel time budget.
        let cruise_m_per_s = ph.cruise_body_lengths_per_s * ph.adult_length_m;
        let awake_s = day_s * typical_awake;
        let bite_primary_s = if p_food == Food::Foliage {
            bite_adult_s * ph.foliage_handling
        } else {
            bite_adult_s
        };
        let eat_s_full = if bite_primary_s > 0.0 {
            typical_daily_raw_need / bite_primary_s
        } else {
            f64::INFINITY
        };
        let eat_share_full_pct = if awake_s > 0.0 {
            eat_s_full / awake_s * 100.0
        } else {
            0.0
        };
        let (raw_gut_s, _, _) = full_stomach_rates(
            fauna,
            f,
            sc.body_max,
            p_food,
            food_mineral(flora, fauna, p_food),
        );
        let gut_duty_cycle_pct = if raw_gut_s > 0.0 {
            typical_daily_raw_need / (raw_gut_s * day_s) * 100.0
        } else {
            f64::INFINITY
        };
        let fast_awake_s = if sc.maintenance_per_s > 0.0 {
            (sc.reserve_cap + sc.fuel_cap) / sc.maintenance_per_s
        } else {
            f64::INFINITY
        };
        let walk_burn_per_s = sc.maintenance_per_s + ph.motor_respiration_per_s;
        let fast_walk_s = if walk_burn_per_s > 0.0 {
            (sc.reserve_cap + sc.fuel_cap) / walk_burn_per_s
        } else {
            f64::INFINITY
        };
        let fast_walk_m = fast_walk_s * cruise_m_per_s;
        let half_world_m = 0.5 * f64::from(world.width) * voxel_m;
        // Stage B Note 6: explicit 1x search/travel time to reach food patches or prey.
        // Derived in the config's own organic units from standing patch parcel Q_patch and
        // nominal patch spacing d_patch (with a 2.5x search/failed-hunt overhead for hunters).
        let (q_patch, d_patch_m) = patch_parcel_and_spacing(f, p_food, flora, fauna, voxel_m, half_world_m);
        let patches_per_day = if q_patch > 0.0 {
            typical_daily_raw_need / q_patch
        } else {
            0.0
        };
        let search_s = if cruise_m_per_s > 0.0 {
            (patches_per_day * d_patch_m) / cruise_m_per_s
        } else {
            0.0
        };
        let search_share_pct = if awake_s > 0.0 {
            search_s / awake_s * 100.0
        } else {
            0.0
        };
        let forage_total_pct = eat_share_full_pct + search_share_pct;
        let bite_mult_for_20pct = eat_share_full_pct / 20.0;
        let kills_note = match f {
            Founder::Chorister => {
                let fg_carcass = fauna.founder(Founder::Browser).core.body_max * 1.25;
                let lj_carcass = fauna.founder(Founder::Lanternjaw).core.body_max * 1.2;
                let pack_need = 4.0 * typical_daily_raw_need;
                format!(
                    "4-pack: {:.2} FG/d ({:.1} d/FG) or {:.0} LJ/d",
                    if fg_carcass > 0.0 { pack_need / fg_carcass } else { 0.0 },
                    if pack_need > 0.0 { fg_carcass / pack_need } else { 0.0 },
                    if lj_carcass > 0.0 { pack_need / lj_carcass } else { 0.0 }
                )
            }
            Founder::Lanternjaw => {
                let bw_carcass = fauna.founder(Founder::Bellwing).core.body_max * 1.3;
                let calf_carcass = fauna.founder(Founder::Browser).core.body_min * 1.2;
                format!(
                    "{:.1} BW/d or 1 FG-calf = {:.0} d",
                    if bw_carcass > 0.0 { typical_daily_raw_need / bw_carcass } else { 0.0 },
                    if typical_daily_raw_need > 0.0 { calf_carcass / typical_daily_raw_need } else { 0.0 }
                )
            }
            _ => "-".to_string(),
        };

        time_budget_rows.push(TimeBudgetRow {
            lineage: name,
            primary_food: p_food.name().to_string(),
            cruise_m_per_s,
            awake_min_per_day: awake_s / 60.0,
            eat_min_full_stock: eat_s_full / 60.0,
            eat_share_full_pct,
            eat_share_half_pct: eat_share_full_pct * 2.0,
            search_min_per_day: search_s / 60.0,
            search_share_pct,
            forage_total_pct,
            bite_mult_for_20pct,
            gut_duty_cycle_pct,
            fast_awake_min: fast_awake_s / 60.0,
            fast_walk_min: fast_walk_s / 60.0,
            fast_walk_m,
            fast_walk_over_half_world: if half_world_m > 0.0 {
                fast_walk_m / half_world_m
            } else {
                0.0
            },
            kills_per_day_note: kills_note,
        });
    }

    // Stage A2 Gap 1: Carrying capacity vs save counts (with predator TE derived from laws::digest).
    let (carrying_source, carrying) =
        compute_carrying(&flora_rows, world, flora, fauna, &daily_need_by_founder, save);

    // Non-gating observational flags.
    let mut flags = Vec::new();
    for r in &fauna_rows {
        if r.lifetime_turnovers < 15.0 {
            flags.push(format!(
                "low lifetime turnovers: {} = {:.2}x (real biology ~20-200x)",
                r.lineage, r.lifetime_turnovers
            ));
        }
        if r.fasting_awake_days >= r.lifespan_days * 0.5 {
            flags.push(format!(
                "fasting >= 50% of life: {} fasts {:.1} d vs {:.1} d lifespan",
                r.lineage, r.fasting_awake_days, r.lifespan_days
            ));
        }
    }
    for d in &diet_rows {
        if d.scope_n_adult < 2.0 {
            flags.push(format!(
                "N-limited adult diet: {} on {} has scope_N = {:.2}x (scope_E = {:.2}x)",
                d.lineage, d.food, d.scope_n_adult, d.scope_e_adult
            ));
        }
        if let Some(pct) = d.breed_pct_of_lifespan
            && pct > 35.0
        {
            flags.push(format!(
                "slow juvenile growth: {} on {} takes {:.1}% of median lifespan to reach breeding size (full gut, 0 walk)",
                d.lineage, d.food, pct
            ));
        }
    }
    for r in &repro_rows {
        if r.breeds && r.gestation_share_of_surplus > 1.0 {
            flags.push(format!(
                "gestation exceeds surplus: {} draws {:.2}x adult full-stomach reserve gain",
                r.lineage, r.gestation_share_of_surplus
            ));
        }
    }
    for fl in &flora_rows {
        if hydrology.rain_r0_mm_per_sim_h > 0.0
            && fl.transpiration_mm_per_sim_h > hydrology.rain_r0_mm_per_sim_h
        {
            flags.push(format!(
                "transpiration exceeds shower R0: {} drinks {:.1} mm/sim-h vs R0 {:.1} mm/sim-h",
                fl.species, fl.transpiration_mm_per_sim_h, hydrology.rain_r0_mm_per_sim_h
            ));
        }
    }

    AuditReport {
        source_label: label.into(),
        clocks,
        flora: flora_rows,
        hydrology,
        fauna: fauna_rows,
        diets: diet_rows,
        repro: repro_rows,
        carrying_source,
        carrying,
        time_budget: time_budget_rows,
        flags,
    }
}

/// Harvestable organic parcel per food patch (`Q_patch`, in the config's own organic units)
/// and nominal patch-to-patch travel distance (`d_patch_m`, including 2.5x hunt/attempt
/// overhead for active predators).
fn patch_parcel_and_spacing(
    f: Founder,
    food: Food,
    flora: &FloraConfig,
    fauna: &FaunaConfig,
    voxel_m: f64,
    half_world_m: f64,
) -> (f64, f64) {
    let face_area = voxel_m * voxel_m;
    match (f, food) {
        (Founder::Loftstrider, Food::Foliage) => {
            let vt = &flora.vaulttree;
            let q = 0.15 * vt.alpha * vt.wood_max;
            let d = (2.0 * vt.crown_radius_m[1]).max(2.0);
            (q, d)
        }
        (_, Food::Foliage) => {
            let st = &flora.springturf;
            let q = 0.50 * st.alpha * st.wood_max;
            (q, 2.0 * voxel_m)
        }
        (_, Food::Nectar) => (0.80 * flora.bloomcrown.nectar_cap, 1.5),
        (_, Food::Fruit) => (0.80 * flora.lanternberry.fruit_cap, 3.0),
        (_, Food::Film) => (0.50 * flora.film_capacity_per_m2 * face_area, voxel_m),
        (_, Food::Litter) => {
            let st_leaf = flora.springturf.alpha * flora.springturf.wood_max;
            let q = 0.50 * fauna.founding.starter_litter_organic.max(0.10 * st_leaf);
            (q, voxel_m)
        }
        (_, Food::CapTissue) => {
            let gc = &flora.glowcap;
            (0.80 * gc.alpha * gc.wood_max, 0.5)
        }
        (Founder::Chorister, Food::Carrion) => {
            let fg = fauna.founder(Founder::Browser).core.body_max;
            // 1/4 share of a Frondgrazer carcass per pack member; ~60 m search+chase x 2.5 attempts/kill.
            let q = 0.25 * 1.25 * fg;
            let d = 60.0_f64.min(2.0 * half_world_m).max(1.0) * 2.5;
            (q, d)
        }
        (Founder::Lanternjaw, Food::Carrion) => {
            let bw = fauna.founder(Founder::Bellwing).core.body_max * 1.3;
            let ls = fauna.founder(Founder::Blind).core.body_max * 0.5;
            let q = bw.max(ls);
            let d = 10.0_f64.min(half_world_m).max(1.0) * 2.5;
            (q, d)
        }
        (Founder::Colonist, Food::Carrion) => {
            let fg = fauna.founder(Founder::Browser).core.body_max;
            (0.50 * fg, 20.0_f64.min(half_world_m).max(1.0))
        }
        (_, Food::Carrion) | (_, Food::Larva) => {
            let bw = fauna.founder(Founder::Bellwing).core.body_max;
            (bw.max(1e-6), 5.0_f64.min(half_world_m).max(1.0))
        }
    }
}

/// Derive realized secondary-production trophic transfer efficiency (`body_max / raw_food_life`)
/// directly from [`laws::digest`], [`laws::upkeep_per_s`], [`laws::motor_per_s`], parental
/// package cost, and median lifespan (assuming mean harvest age `0.55 × lifespan_median_s`).
pub fn derived_trophic_efficiency(
    world: &WorldConfig,
    flora: &FloraConfig,
    fauna: &FaunaConfig,
    f: Founder,
) -> f64 {
    let ph = fauna.founder(f);
    let sc = &ph.core;
    if !(sc.body_max > 0.0) {
        return 0.0;
    }
    let fd = primary_food_of(f, ph);
    let mineral = food_mineral(flora, fauna, fd);
    let (raw_s, to_res_s, to_fuel_s) = full_stomach_rates(fauna, f, sc.body_max, fd, mineral);
    if !(raw_s > 0.0) {
        return 0.0;
    }
    let y_eff = ((to_res_s + to_fuel_s) / raw_s).clamp(1e-6, 1.0);
    let y_tissue = (to_res_s / raw_s).clamp(1e-6, 1.0);

    let awake = world.day.daylight;
    let typ_cost_s = laws::upkeep_per_s(ph, sc.body_max, awake)
        + laws::motor_per_s(ph, sc.body_max, awake, 0.3);
    let typ_per_body_s = typ_cost_s / sc.body_max;
    let u_harvest = typ_per_body_s * (0.55 * sc.lifespan_median_s);

    let is_egg = matches!(sc.reproduction.mode, BirthMode::Eggs) || f == Founder::Bellwing;
    let pkg_frac = if is_egg {
        sc.reproduction.egg_organic / sc.body_max
    } else {
        sc.birth_cost / sc.body_max
    };
    let growth_frac = ((sc.body_max - sc.body_min).max(0.0) / sc.body_max) + pkg_frac;
    let raw_per_body = (growth_frac / y_tissue) + (u_harvest / y_eff);
    if raw_per_body > 0.0 {
        (1.0 / raw_per_body).clamp(0.0, 0.85)
    } else {
        0.0
    }
}

fn compute_carrying(
    flora_rows: &[FloraRow],
    world: &WorldConfig,
    flora: &FloraConfig,
    fauna: &FaunaConfig,
    daily_need: &[f64; Founder::COUNT],
    save: Option<&SaveSnapshot>,
) -> (String, Vec<CarryingRow>) {
    let day_s = world.day.day_s();
    let sun_up_s = day_s * world.day.daylight;
    let footprint_m2 = f64::from(world.width) * f64::from(world.depth) * world.voxel_m * world.voxel_m;

    let (source, low_browse, all_browse, litter, caps, fruit, nectar, film) = if let Some(s) = save {
        let turf_tot = s.groundcover_faces.get("springturf").copied().unwrap_or(0.0);
        let turf_cured = s
            .groundcover_cured_faces
            .get("springturf")
            .copied()
            .unwrap_or(0.0);
        let cured_pct = if turf_tot > 0.0 {
            turf_cured / turf_tot * 100.0
        } else {
            0.0
        };
        (
            format!(
                "UPPER BOUND (full sun, no shade/water limit, cured turf=0) on save @ min {} | dry {:.1} m2, water {:.1} m2, footprint {:.1} m2 | cured springturf {:.1}%",
                s.minute, s.dry_land_m2, s.open_water_m2, s.total_footprint_m2, cured_pct
            ),
            s.low_browse_npp_per_day,
            s.all_browse_npp_per_day,
            s.litterfall_per_day,
            s.cap_npp_per_day,
            s.fruit_per_day,
            s.nectar_per_day,
            s.film_npp_per_day,
        )
    } else {
        // Transparent nominal cover estimate when inspecting a config without a save:
        // 70% dry land -> 35% turf, 15% velvetpad, 15% shrubs, 25% vaulttree canopy;
        // 5% shallow film water; 2% fungal sites; 10% wall vine area.
        let land = 0.70 * footprint_m2;
        let row = |name: &str| flora_rows.iter().find(|r| r.species == name);
        let npp_cap = |r: &FloraRow| r.max_npp_per_m2_day.min(r.fg_cap_per_m2_day);
        let turf_npp = row("springturf").map_or(0.0, npp_cap) * (0.35 * land);
        let vp_npp = row("velvetpad").map_or(0.0, npp_cap) * (0.15 * land);
        let bc_npp = row("bloomcrown").map_or(0.0, npp_cap) * (0.08 * land);
        let lb_npp = row("lanternberry").map_or(0.0, npp_cap) * (0.07 * land);
        let vt_npp = row("vaulttree").map_or(0.0, npp_cap) * (0.25 * land);

        let lit = row("springturf").map_or(0.0, |r| r.sen_litter_per_m2_day) * (0.35 * land)
            + row("velvetpad").map_or(0.0, |r| r.sen_litter_per_m2_day) * (0.15 * land)
            + row("bloomcrown").map_or(0.0, |r| r.sen_litter_per_m2_day) * (0.08 * land)
            + row("lanternberry").map_or(0.0, |r| r.sen_litter_per_m2_day) * (0.07 * land)
            + row("vaulttree").map_or(0.0, |r| r.sen_litter_per_m2_day) * (0.25 * land);

        let gc_stands = (0.02 * land) / (world.voxel_m * world.voxel_m).max(1e-6);
        let cap_npp = gc_stands * flora.glowcap.foliage_rate * flora.glowcap.wood_max * day_s;

        // Shrub fruit/nectar estimate.
        let bc_stands = (0.08 * land) / row("bloomcrown").map_or(1.0, |r| r.area_m2);
        let lb_stands = (0.07 * land) / row("lanternberry").map_or(1.0, |r| r.area_m2);
        let prod = flora.productivity_scale.max(0.0);
        let crop_per_day = |sc: &cubarium_voxel_flora::SpeciesConfig| {
            if sc.fruit_cap > 0.0 && sc.fruit_per_s > 0.0 {
                let cyc = (sc.fruit_rest_s + sc.flower_s + sc.fruit_drop_s).max(1.0);
                (sc.fruit_cap * prod).min(sc.fruit_per_s * prod * sc.fruit_drop_s * world.day.daylight) * (day_s / cyc)
            } else {
                0.0
            }
        };
        let nec_per_day = |sc: &cubarium_voxel_flora::SpeciesConfig| {
            if sc.nectar_per_s > 0.0 && sc.nectar_cap > 0.0 {
                let sh = if sc.flower_s > 0.0 {
                    sc.flower_s / (sc.fruit_rest_s + sc.flower_s + sc.fruit_drop_s).max(1.0)
                } else {
                    1.0
                };
                sc.nectar_per_s * prod * sun_up_s * sh
            } else {
                0.0
            }
        };
        let vine_faces = (0.10 * footprint_m2) / (world.voxel_m * world.voxel_m);
        let fruit_d = bc_stands * crop_per_day(&flora.bloomcrown)
            + lb_stands * crop_per_day(&flora.lanternberry)
            + vine_faces * flora.latticevine.fruit_per_face_s * prod * day_s;
        let nectar_d = bc_stands * nec_per_day(&flora.bloomcrown)
            + lb_stands * nec_per_day(&flora.lanternberry)
            + vine_faces * flora.latticevine.nectar_per_face_s * prod * day_s;
        let film_d = (0.05 * footprint_m2)
            * flora.film_capacity_per_m2
            * flora.film_growth_per_s
            * prod
            * sun_up_s
            * 0.25;

        (
            format!(
                "config nominal-cover estimate ({:.1} m2 footprint: 70% land = 35% turf, 15% moss, 15% shrubs, 25% trees; 5% film)",
                footprint_m2
            ),
            turf_npp + vp_npp + 0.25 * bc_npp,
            turf_npp + vp_npp + bc_npp + lb_npp + vt_npp,
            lit,
            cap_npp,
            fruit_d,
            nectar_d,
            film_d,
        )
    };

    // Derive herbivore and small-prey secondary production from laws::digest + life history
    // (Stage B review caution #2: never assume a fixed 10% transfer efficiency).
    let fg_te = derived_trophic_efficiency(world, flora, fauna, Founder::Browser);
    let bw_te = derived_trophic_efficiency(world, flora, fauna, Founder::Bellwing);
    let rs_te = derived_trophic_efficiency(world, flora, fauna, Founder::RippleSnail);
    let cg_te = derived_trophic_efficiency(world, flora, fauna, Founder::Capgnawer);
    let sp_te = derived_trophic_efficiency(world, flora, fauna, Founder::Seedporter);

    let prey_prod_per_day = all_browse * 0.20 * fg_te;
    let small_food = nectar + fruit + film + caps;
    let small_prod_only = nectar * 0.20 * bw_te
        + fruit * 0.20 * sp_te
        + film * 0.20 * rs_te
        + caps * 0.20 * cg_te;
    let small_eff_te = if small_food > 0.0 {
        small_prod_only / (small_food * 0.20)
    } else {
        bw_te
    };
    let small_prey_prod_per_day = small_prod_only + prey_prod_per_day * 0.15;

    let vh_guild = format!("herbivore prey (TE {:.1}%)", fg_te * 100.0);
    let lj_guild = format!("small+calf (TE {:.1}%)", small_eff_te * 100.0);
    let guilds: &[(Founder, &str, f64)] = &[
        (Founder::Bellwing, "nectar/d", nectar),
        (Founder::RippleSnail, "glassfilm NPP/d", film),
        (Founder::Blind, "litterfall/d", litter),
        (Founder::Capgnawer, "glowcap cap NPP/d", caps),
        (Founder::Seedporter, "fruit/d", fruit),
        (Founder::Lanternjaw, &lj_guild, small_prey_prod_per_day),
        (Founder::Browser, "low browse NPP/d", low_browse),
        (Founder::Chorister, &vh_guild, prey_prod_per_day),
        (Founder::Loftstrider, "all browse NPP/d", all_browse),
        (Founder::Colonist, "prey+fruit/d", prey_prod_per_day + fruit),
    ];

    let rows = guilds
        .iter()
        .map(|&(f, guild, supply)| {
            let need = daily_need[f.index()];
            let name = display_founder(f).to_string();
            let cap100 = if need > 0.0 { supply / need } else { 0.0 };
            let cap20 = cap100 * 0.20;
            CarryingRow {
                lineage: name.clone(),
                guild_resource: guild.to_string(),
                supply_per_day: supply,
                adult_raw_need_per_day: need,
                adults_at_20pct_offtake: cap20,
                adults_at_100pct_offtake: cap100,
                save_adults: save.map(|s| s.animals_adult.get(&name).copied().unwrap_or(0)),
                save_total: save.map(|s| s.animals_total.get(&name).copied().unwrap_or(0)),
            }
        })
        .collect();

    (source, rows)
}

/// Format an [`AuditReport`] as plain readable text tables matching the audit handoff.
pub fn format_text(r: &AuditReport) -> String {
    let mut out = String::new();
    let c = &r.clocks;
    let _ = writeln!(out, "=== ECO_LINT REPORT: {} ===", r.source_label);
    let _ = writeln!(out, "\n## 1.1 World Clocks");
    let _ = writeln!(
        out,
        "  Day length        : {:.1} min ({:.0} s) -> K_day = {:.1}x nature",
        c.day_s / 60.0,
        c.day_s,
        c.k_day
    );
    let _ = writeln!(
        out,
        "  Sun up / Night    : {:.1} min ({:.0} s) / {:.1} min ({:.0} s)",
        c.sun_up_s / 60.0,
        c.sun_up_s,
        c.night_s / 60.0,
        c.night_s
    );
    let _ = writeln!(
        out,
        "  Biological year   : {:.1} world days = {:.1} h ({:.0} s) -> K_year = {:.1}x nature (K_year/K_day = {:.1}x)",
        c.year_days,
        c.year_s / 3600.0,
        c.year_s,
        c.k_year,
        c.k_year_over_k_day
    );
    let dry_state = if c.dry_season_enabled { "on" } else { "off" };
    let prog = if c.dry_season_len_step_days > 0.0 || c.dry_season_wet_step_days > 0.0 {
        format!(
            "progressive: +{:.1}d dry (cap {:.1}d), -{:.1}d wet (floor {:.1}d)",
            c.dry_season_len_step_days,
            c.dry_season_len_max_days,
            c.dry_season_wet_step_days,
            c.dry_season_wet_min_days,
        )
    } else {
        format!("flat every {:.1}d", c.dry_season_cycle0_wet_days + c.dry_season_days)
    };
    let _ = writeln!(
        out,
        "  Core dry cycle    : {} | 1st dry @ day {:.1} ({:.0} min), len {:.1} d ({:.0} min) | {}",
        dry_state,
        c.dry_season_phase_days,
        c.dry_season_phase_days * c.day_s / 60.0,
        c.dry_season_days,
        c.dry_season_days * c.day_s / 60.0,
        prog
    );
    let _ = writeln!(
        out,
        "  Weather / night   : Weather speed: {:.2}x | Plant night factor: {:.3}",
        c.weather_speed,
        c.plant_night_factor
    );
    let _ = writeln!(
        out,
        "  Grid              : {}x{} @ {:.3} m voxels ({:.1} m2 footprint)",
        c.width, c.depth, c.voxel_m, c.footprint_m2
    );

    let _ = writeln!(out, "\n## 1.2a Flora Units, Biomass, NPP, Night Drain & Transpiration");
    let _ = writeln!(
        out,
        "  {:<14} {:<5} {:>6} {:>5} {:>5} {:>5} {:>6} {:>7} {:>7} {:>6} {:>6} {:>7} {:>7}",
        "Species", "kind", "kg/u", "W_max", "alpha", "P_max", "P/m2", "NPP/m2d", "sen/m2d", "nt%", "nt100%", "tr_mm/h", "tr_mm/d"
    );
    for f in &r.flora {
        let kg = f
            .foliage_kg_per_unit
            .map_or_else(|| "-".into(), |v| format!("{v:.4}"));
        let nt = f
            .night_drain_pct
            .map_or_else(|| "-".into(), |v| format!("{v:.1}"));
        let nt100 = f
            .night_drain_unscaled_pct
            .map_or_else(|| "-".into(), |v| format!("{v:.1}"));
        let _ = writeln!(
            out,
            "  {:<14} {:<5} {:>6} {:5.2} {:5.2} {:5.2} {:6.1} {:7.1} {:7.2} {:>6} {:>6} {:7.1} {:7.1}",
            f.species,
            f.kind,
            kg,
            f.wood_max,
            f.alpha,
            f.p_max,
            f.p_max_per_m2,
            f.max_npp_per_m2_day,
            f.sen_litter_per_m2_day,
            nt,
            nt100,
            f.transpiration_mm_per_sim_h,
            f.transpiration_mm_per_game_day
        );
    }

    let h = &r.hydrology;
    let _ = writeln!(out, "\n## 1.2b Hydrology & Decomposition");
    let _ = writeln!(
        out,
        "  Rain R0 / Downpour / Drizzle : {:.1} / {:.1} / {:.1} mm/sim-h",
        h.rain_r0_mm_per_sim_h, h.downpour_mm_per_sim_h, h.drizzle_mm_per_sim_h
    );
    let _ = writeln!(
        out,
        "  Open-water evap (raw @ RH={:.2}, T={:.1}C): {:.1} mm/sim-h ({:.1} mm/game-day)",
        h.evap_ref_rh,
        h.evap_ref_temp_c,
        h.evap_nominal_mm_per_sim_h,
        h.evap_nominal_mm_per_game_day
    );
    if let (Some(water_m2), Some(m3_d)) = (h.open_water_m2, h.evap_scaled_m3_per_game_day) {
        let _ = writeln!(
            out,
            "  Open-water evap ({}): {:.1} mm/sim-h ({:.1} mm/game-day -> {:.1} m3/game-day over {:.1} m2 water)",
            h.evap_eval_label,
            h.evap_scaled_mm_per_sim_h,
            h.evap_scaled_mm_per_game_day,
            m3_d,
            water_m2
        );
    } else {
        let _ = writeln!(
            out,
            "  Open-water evap ({}): {:.1} mm/sim-h ({:.1} mm/game-day)",
            h.evap_eval_label,
            h.evap_scaled_mm_per_sim_h,
            h.evap_scaled_mm_per_game_day
        );
    }
    if let (Some(tr_m2), Some(air), Some(tr_m3_d)) = (
        h.transpiring_ground_m2,
        h.transpiration_air_scale,
        h.transpiration_full_moist_m3_per_game_day,
    ) {
        let _ = writeln!(
            out,
            "  Canopy transpiration (save @ mu=1, air={:.2}): {:.1} m3/game-day over {:.1} m2 covered ground",
            air, tr_m3_d, tr_m2
        );
    }
    let _ = writeln!(
        out,
        "  Soil avail water             : {:.1} mm/m | Springturf root {:.2} m = {:.1} mm (drains in {} sim-min @ air=1)",
        h.soil_avail_mm_per_m,
        h.springturf_root_depth_m,
        h.springturf_root_avail_mm,
        h.springturf_drain_min
            .map_or_else(|| "inf".into(), |m| format!("{m:.1}"))
    );
    let _ = writeln!(
        out,
        "  Decomposition tau            : litter {:.2} h ({:.2} d) | carrion {:.2} h ({:.2} d) | wood {:.2} h ({:.2} d)",
        h.litter_tau_h,
        h.litter_tau_days,
        h.carrion_tau_h,
        h.carrion_tau_days,
        h.wood_tau_h,
        h.wood_tau_days
    );

    let _ = writeln!(out, "\n## 1.3a Fauna Mass, Metabolism, Reserves, Fasting & Lifespan");
    let _ = writeln!(
        out,
        "  {:<15} {:>5} {:>5} {:>9} {:>6} {:>6} {:>5} {:>6} {:>6} {:>6} {:>6} {:>6} {:>8}",
        "Lineage", "len_m", "m_scl", "body_max", "densFG", "upk/d", "slp_u", "res+fl", "fast_d", "life_h", "life_d", "turnov", "raw/d"
    );
    for a in &r.fauna {
        let _ = writeln!(
            out,
            "  {:<15} {:5.2} {:5.0} {:9.4} {:6.3} {:6.3} {:5.2} {:6.2} {:6.1} {:6.1} {:6.1} {:6.2} {:8.3}",
            a.lineage,
            a.adult_length_m,
            a.mass_scale,
            a.body_max,
            a.density_vs_frondgrazer,
            a.upkeep_per_day,
            a.sleep_upkeep,
            a.reserve_cap + a.fuel_cap,
            a.fasting_awake_days,
            a.lifespan_h,
            a.lifespan_days,
            a.lifetime_turnovers,
            a.typical_daily_raw_need
        );
    }

    let _ = writeln!(out, "\n## 1.3b Fauna Gut Ceilings, N-Limitation & Growth (full gut, 0 walk)");
    let _ = writeln!(
        out,
        "  {:<15} {:<10} {:>5} {:>4} {:>6} {:>4} {:>4} {:>6} {:>6} {:>6} {:>5} {:>6} {:>6} {:>6}",
        "Lineage", "food", "st_k", "m_ex", "tau_s", "yld", "p_dg", "scpE_A", "scpN_A", "scpN_J", "bt/gt", "toBr_h", "toAd_h", "Br/Lf%"
    );
    for d in &r.diets {
        let fmt_opt = |o: Option<f64>| o.map_or_else(|| "inf".into(), |v| format!("{v:.1}"));
        let _ = writeln!(
            out,
            "  {:<15} {:<10} {:5.3} {:4.2} {:6.0} {:4.2} {:4.2} {:6.2} {:6.2} {:6.2} {:5.1} {:>6} {:>6} {:>6}",
            d.lineage,
            d.food,
            d.stomach_k,
            d.mass_exponent,
            d.tau_s,
            d.yield_frac,
            d.protein_digestibility,
            d.scope_e_adult,
            d.scope_n_adult,
            d.scope_n_newborn,
            d.bite_over_gut,
            fmt_opt(d.hours_to_breed),
            fmt_opt(d.hours_to_adult),
            fmt_opt(d.breed_pct_of_lifespan)
        );
    }

    let _ = writeln!(out, "\n## 1.4 Fauna Reproduction & Care Ledger");
    let _ = writeln!(
        out,
        "  {:<15} {:<10} {:>5} {:>6} {:>4} {:>6} {:>6} {:>5} {:>4} {:>6} {:>6} {:>6} {:>6} {:>6} {:>6}",
        "Lineage", "mode", "br/mx", "c/ad%", "n_ev", "gest_h", "int_h", "hld_m", "l/yr", "yng/yr", "yng/lf", "ev/Res", "gest/S", "nurs/S", "prov/S"
    );
    for p in &r.repro {
        let _ = writeln!(
            out,
            "  {:<15} {:<10} {:5.2} {:6.2} {:4} {:6.2} {:6.2} {:5.1} {:4} {:6.1} {:6.1} {:6.2} {:6.2} {:6.2} {:6.2}",
            p.lineage,
            p.mode,
            p.breed_over_max,
            p.unit_cost_pct_adult,
            p.per_event,
            p.gestation_h,
            p.interval_h,
            p.hold_min,
            p.litters_per_year,
            p.potential_young_per_year,
            p.potential_young_per_life,
            p.event_cost_over_reserve_cap,
            p.gestation_share_of_surplus,
            p.nursing_share_of_surplus,
            p.provisioning_share_of_surplus
        );
    }

    let _ = writeln!(out, "\n## 1.6 Carrying Capacity vs Save Counts [{}]", r.carrying_source);
    let _ = writeln!(
        out,
        "  {:<15} {:<25} {:>10} {:>8} {:>9} {:>9} {:>8} {:>8}",
        "Lineage", "guild_resource", "supply/d", "need/d", "cap@20%", "cap@100%", "save_ad", "save_tot"
    );
    for k in &r.carrying {
        let sa = k.save_adults.map_or_else(|| "-".into(), |v| v.to_string());
        let st = k.save_total.map_or_else(|| "-".into(), |v| v.to_string());
        let _ = writeln!(
            out,
            "  {:<15} {:<25} {:10.1} {:8.3} {:9.1} {:9.1} {:>8} {:>8}",
            k.lineage,
            k.guild_resource,
            k.supply_per_day,
            k.adult_raw_need_per_day,
            k.adults_at_20pct_offtake,
            k.adults_at_100pct_offtake,
            sa,
            st
        );
    }

    let _ = writeln!(out, "\n## 1.7 Feeding & Search/Travel Time Budget at 1x Movement");
    let _ = writeln!(
        out,
        "  {:<15} {:<10} {:>5} {:>6} {:>6} {:>6} {:>6} {:>6} {:>6} {:>7} {:>7} {:>6} {}",
        "Lineage", "food", "m/s", "eat_m", "eat%f", "srch_m", "srch%", "tot%", "gut%d", "f_wlk_m", "walk_m", "w/0.5W", "kills_note"
    );
    for t in &r.time_budget {
        let _ = writeln!(
            out,
            "  {:<15} {:<10} {:5.2} {:6.2} {:6.1} {:6.2} {:6.1} {:6.1} {:6.1} {:7.1} {:7.0} {:6.1} {}",
            t.lineage,
            t.primary_food,
            t.cruise_m_per_s,
            t.eat_min_full_stock,
            t.eat_share_full_pct,
            t.search_min_per_day,
            t.search_share_pct,
            t.forage_total_pct,
            t.gut_duty_cycle_pct,
            t.fast_walk_min,
            t.fast_walk_m,
            t.fast_walk_over_half_world,
            t.kills_per_day_note
        );
    }

    let _ = writeln!(out, "\n## Notable Ratios / Observations ({} items; report only, not a gate)", r.flags.len());
    for fl in &r.flags {
        let _ = writeln!(out, "  - {fl}");
    }
    out
}

/// Stage A3: classification of every key in a preset TOML against code defaults.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum OverrideKind {
    EqualToDefault,
    MapClockOrPresentation,
    EsDumpFossil,
    DeliberateOverride,
}

#[derive(Clone, Debug, Serialize)]
pub struct ProvenanceRow {
    pub path: String,
    pub kind: OverrideKind,
    pub preset_value: String,
    pub default_value: String,
    pub ratio: Option<f64>,
    pub origin_hint: String,
}

/// Inspect every assignment in `preset_path` against `Params::defaults().dump()` and classify it.
pub fn preset_provenance(preset_path: &Path) -> Result<Vec<ProvenanceRow>, String> {
    let raw = std::fs::read_to_string(preset_path)
        .map_err(|e| format!("reading {}: {e}", preset_path.display()))?;
    let table = fauna_config::config_table(preset_path)?;

    // Build default lookup from registry dump.
    let defaults = Params::defaults();
    let dump = defaults.dump()?;
    let mut def_map: BTreeMap<String, String> = BTreeMap::new();
    for line in dump {
        def_map.insert(line.path, line.value);
    }

    // Extract nearest comment tag above each section/key from the raw TOML file.
    let comments = extract_toml_comments(&raw);

    let mut flat = BTreeMap::new();
    flatten_toml(&table, "", &mut flat);

    let mut rows = Vec::new();
    for (path, val) in flat {
        let preset_str = toml_scalar(&val);
        let is_pres = !path.starts_with("world.")
            && !path.starts_with("flora.")
            && !path.starts_with("fauna.");
        let is_map_or_clock = is_pres
            || path.starts_with("world.width")
            || path.starts_with("world.height")
            || path.starts_with("world.depth")
            || path.starts_with("world.voxel_m")
            || path.starts_with("world.topology")
            || path.starts_with("world.landform")
            || path.starts_with("world.day.")
            || path.starts_with("world.climate.");

        // Resolve default value (supporting indexed food keys like yield_by_food.litter).
        let def_str = lookup_default(&def_map, &path);
        let (equal, ratio) = compare_values(&preset_str, &def_str);

        let origin_hint = comments
            .get(&path)
            .cloned()
            .unwrap_or_else(|| infer_origin(&path, &preset_str));

        let is_es_fossil = is_es_dump_fossil(&path, &preset_str, &origin_hint);
        let kind = if equal && !is_map_or_clock {
            OverrideKind::EqualToDefault
        } else if is_map_or_clock {
            OverrideKind::MapClockOrPresentation
        } else if is_es_fossil {
            OverrideKind::EsDumpFossil
        } else {
            OverrideKind::DeliberateOverride
        };

        rows.push(ProvenanceRow {
            path,
            kind,
            preset_value: preset_str,
            default_value: def_str,
            ratio,
            origin_hint,
        });
    }
    Ok(rows)
}

fn flatten_toml(table: &toml::Table, prefix: &str, out: &mut BTreeMap<String, toml::Value>) {
    for (k, v) in table {
        let key = if prefix.is_empty() {
            k.clone()
        } else {
            format!("{prefix}.{k}")
        };
        if let toml::Value::Table(sub) = v {
            flatten_toml(sub, &key, out);
        } else {
            out.insert(key, v.clone());
        }
    }
}

fn toml_scalar(v: &toml::Value) -> String {
    match v {
        toml::Value::String(s) => format!("\"{s}\""),
        toml::Value::Integer(i) => i.to_string(),
        toml::Value::Float(f) => format!("{f}"),
        toml::Value::Boolean(b) => b.to_string(),
        toml::Value::Array(arr) => arr.iter().map(toml_scalar).collect::<Vec<_>>().join(", "),
        other => other.to_string(),
    }
}

fn lookup_default(def_map: &BTreeMap<String, String>, path: &str) -> String {
    if let Some(v) = def_map.get(path) {
        return v.clone();
    }
    // Check food-indexed wildcard like `*.yield_by_food.litter` -> `*.yield_by_food.*`
    if let Some((head, tail)) = path.rsplit_once('.')
        && let Some(food) = Food::ALL.into_iter().find(|f| f.name() == tail)
        && let Some(arr) = def_map.get(&format!("{head}.*"))
    {
        let parts: Vec<&str> = arr.split(", ").collect();
        if let Some(el) = parts.get(food.index()) {
            return (*el).to_string();
        }
    }
    // Check array wildcard like `*.hunter.prey` -> `*.hunter.prey.*`
    if let Some(v) = def_map.get(&format!("{path}.*")) {
        return v.clone();
    }
    "(not in registry)".to_string()
}

fn compare_values(preset: &str, def: &str) -> (bool, Option<f64>) {
    if preset == def {
        return (true, Some(1.0));
    }
    if let (Ok(p), Ok(d)) = (preset.parse::<f64>(), def.parse::<f64>()) {
        let eq = (p - d).abs() <= 1e-12 * p.abs().max(d.abs()).max(1.0);
        let ratio = if d != 0.0 { Some(p / d) } else { None };
        return (eq, ratio);
    }
    (false, None)
}

fn extract_toml_comments(raw: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let mut section = String::new();
    let mut pending_comment = String::new();
    let mut active_block_comment = String::new();

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            pending_comment.clear();
            active_block_comment.clear();
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix('#') {
            let txt = rest.trim();
            if !txt.is_empty() && !txt.starts_with("---") {
                if pending_comment.is_empty() {
                    pending_comment = txt.to_string();
                } else {
                    pending_comment.push(' ');
                    pending_comment.push_str(txt);
                }
            }
            continue;
        }
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            let hdr = trimmed.trim_start_matches('[').trim_end_matches(']').trim();
            section = hdr.replace('"', "");
            // A comment directly above a `[section]` header applies only until a key-level
            // comment replaces it; clear `pending_comment` so it does not leak past key blocks.
            active_block_comment = std::mem::take(&mut pending_comment);
            continue;
        }
        if let Some((lhs, rhs)) = trimmed.split_once('=') {
            let k = lhs.trim().replace('"', "");
            let full = if section.is_empty() {
                k
            } else {
                format!("{section}.{k}")
            };
            if !pending_comment.is_empty() {
                active_block_comment = std::mem::take(&mut pending_comment);
            }
            let inline = rhs.split_once('#').map(|(_, c)| c.trim().to_string());
            let hint = inline
                .filter(|s| !s.is_empty())
                .or_else(|| (!active_block_comment.is_empty()).then(|| active_block_comment.clone()))
                .unwrap_or_default();
            if !hint.is_empty() {
                let cleaned = sanitize_comment(&hint);
                // Keep concise tag/summary (~110 chars, char-boundary safe for UTF-8).
                let short = if cleaned.chars().count() > 110 {
                    let prefix: String = cleaned.chars().take(107).collect();
                    format!("{prefix}...")
                } else {
                    cleaned
                };
                map.insert(full, short);
            }
        }
    }
    map
}

fn is_es_dump_fossil(path: &str, preset_val: &str, origin_hint: &str) -> bool {
    let h = origin_hint.to_ascii_lowercase();
    if h.contains("curiosity gate") || h.contains("c2-mean") || h.contains("es dump") {
        return true;
    }
    // Deliberate exact formulas (e.g., LEAF-LIFE 1/(days*36000/365), CARE-COSTS wound_heal_per_s)
    // carry many digits too; never classify those as ES fossils.
    if h.contains("leaf-life")
        || h.contains("care-costs")
        || h.contains("wrysk")
        || h.contains("dry-season")
        || h.contains("dormancy")
        || h.contains("glowcap")
        || h.contains("role call")
        || h.contains("ls-nurse")
        || h.contains("ls-browse")
        || h.contains("life-history")
        || h.contains("detritus web")
        || h.contains("generation time")
        || h.contains("lj-grow")
        || h.contains("lj-quest")
        || h.contains("sp-")
        || h.contains("shredder-nest")
        || h.contains("bw-cycle")
        || h.contains("larva")
    {
        return false;
    }
    // Otherwise, 13+ decimal digits on a flora/fauna rate or yield is the Oct-2 C2-mean ES dump.
    (path.starts_with("flora.") || path.starts_with("fauna."))
        && preset_val.contains('.')
        && preset_val.len() >= 13
}

fn sanitize_comment(s: &str) -> String {
    let legacy = Founder::Chorister.name();
    let mut cap = String::new();
    let mut chars = legacy.chars();
    if let Some(first) = chars.next() {
        cap.extend(first.to_uppercase());
        cap.push_str(chars.as_str());
    }
    s.replace(&cap, "Veilhound").replace(legacy, "veilhound")
}

fn infer_origin(path: &str, preset_val: &str) -> String {
    if preset_val.len() > 12 && preset_val.contains('.') {
        return "C2-mean ES dump (2026-10-02)".to_string();
    }
    if path.starts_with("world.") {
        "world/clock preset".to_string()
    } else {
        "preset override".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cubarium_voxel_fauna::{FaunaConfig, Food, Founder};
    use cubarium_voxel_flora::{FloraConfig, Species};

    /// Mechanism test: doubling a species' maintenance_per_s halves its fasting endurance
    /// and doubles its lifetime metabolic turnovers (checked on a hand-built config, zero
    /// defaults pinned).
    #[test]
    fn maintenance_scaling_moves_fasting_and_turnovers_inversely() {
        let mut a = Params::defaults();
        a.world.day.length_min = 100.0;
        a.world.day.daylight = 0.5;
        let ph_a = &mut a.fauna.founders[Founder::Browser.index()];
        ph_a.core.body_max = 10.0;
        ph_a.core.birth_body = 5.0;
        ph_a.core.body_min = 1.0;
        ph_a.core.maintenance_per_s = 1e-4;
        ph_a.core.reserve_cap = 0.4;
        ph_a.core.fuel_cap = 0.1;
        ph_a.core.lifespan_median_s = 10_000.0;

        let mut b = a.clone();
        b.fauna.founders[Founder::Browser.index()]
            .core
            .maintenance_per_s = 2e-4;

        let ra = audit_params(&a, "a");
        let rb = audit_params(&b, "b");
        let fa = ra.fauna.iter().find(|r| r.lineage == "frondgrazer").unwrap();
        let fb = rb.fauna.iter().find(|r| r.lineage == "frondgrazer").unwrap();

        assert!((fa.lifetime_turnovers - 1.0).abs() < 1e-9);
        assert!((fb.lifetime_turnovers - 2.0).abs() < 1e-9);
        assert!((fa.fasting_awake_days / fb.fasting_awake_days - 2.0).abs() < 1e-9);
    }

    /// Mechanism test: under TURF-FIX's per-ground transpiration_m_per_s law, halving
    /// voxel_m keeps BOTH closed-canopy groundcover and latticevine transpiration per m2
    /// invariant, while sparse foliage (leaf_area < ground area) scales linearly with cover.
    #[test]
    fn voxel_halving_preserves_closed_canopy_and_vine_transpiration_per_m2() {
        let mut coarse = Params::defaults();
        coarse.world.voxel_m = 0.25;
        coarse.flora = FloraConfig::default();
        coarse.flora.springturf.wood_max = 0.2;
        coarse.flora.springturf.alpha = 5.0;
        coarse.flora.springturf.foliage_kg_per_unit = 0.01;
        coarse.flora.springturf.specific_leaf_area_m2_per_kg = 20.0; // leaf_area = 0.20 m2 > 0.0625 m2 face
        coarse.flora.springturf.transpiration_m_per_s = 1e-5;
        coarse.flora.latticevine.transpiration_m3_per_s = 1e-7;

        let mut fine = coarse.clone();
        fine.world.voxel_m = 0.125;

        let mut sparse = coarse.clone();
        // leaf_area = 0.03125 m2 = half of 0.25^2 face -> half the closed-canopy rate.
        sparse.flora.springturf.foliage_kg_per_unit = 0.03125 / 20.0;

        let rc = audit_params(&coarse, "0.25");
        let rf = audit_params(&fine, "0.125");
        let rs = audit_params(&sparse, "sparse");
        let turf_c = rc.flora.iter().find(|r| r.species == Species::Springturf.name()).unwrap();
        let turf_f = rf.flora.iter().find(|r| r.species == Species::Springturf.name()).unwrap();
        let turf_s = rs.flora.iter().find(|r| r.species == Species::Springturf.name()).unwrap();
        let vine_c = rc.flora.iter().find(|r| r.species == "latticevine").unwrap();
        let vine_f = rf.flora.iter().find(|r| r.species == "latticevine").unwrap();

        assert!((turf_f.transpiration_mm_per_sim_h / turf_c.transpiration_mm_per_sim_h - 1.0).abs() < 1e-9);
        assert!((turf_s.transpiration_mm_per_sim_h / turf_c.transpiration_mm_per_sim_h - 0.5).abs() < 1e-9);
        assert!((vine_f.transpiration_mm_per_sim_h / vine_c.transpiration_mm_per_sim_h - 1.0).abs() < 1e-9);
    }

    /// Mechanism test: N-limitation reduces scope_N proportionally when food mineral drops
    /// below what yield_by_food would absorb.
    #[test]
    fn nitrogen_limitation_caps_scope_n_below_scope_e() {
        let mut p = Params::defaults();
        p.flora.lanternberry.fruit_mineral_fraction = 0.01;
        let ph = &mut p.fauna.founders[Founder::Seedporter.index()];
        ph.core.body_max = 1.0;
        ph.core.body_min = 0.1;
        ph.core.birth_body = 0.6;
        ph.core.n_tissue = 0.05;
        ph.core.maintenance_per_s = 1e-5;
        ph.gut.stomach_k = 0.05;
        ph.gut.digestion_s[Food::Fruit.index()] = 500.0;
        ph.yield_by_food[Food::Fruit.index()] = 0.60;
        ph.protein_digestibility[Food::Fruit.index()] = 0.50;

        let rep = audit_params(&p, "n-limit");
        let row = rep
            .diets
            .iter()
            .find(|d| d.lineage == "seedporter" && d.food == "fruit")
            .unwrap();
        // Raw rate = 0.05/500 = 1e-4 /s. Energy absorbed = 0.6e-4 -> scope_E = 6.0.
        // N-funded share = 0.5 * 0.01 / 0.05 = 0.10 -> 0.1e-4 -> scope_N = 1.0.
        assert!((row.scope_e_adult - 6.0).abs() < 1e-6);
        assert!((row.scope_n_adult - 1.0).abs() < 1e-6);
    }

    /// Mechanism test: time-budget fasting walk distance scales linearly with cruise speed
    /// and inversely with upkeep + motor burn.
    #[test]
    fn time_budget_walk_reach_follows_speed_and_burn() {
        let mut p = Params::defaults();
        p.world.width = 100;
        p.world.voxel_m = 1.0;
        let ph = &mut p.fauna.founders[Founder::Browser.index()];
        ph.adult_length_m = 1.0;
        ph.cruise_body_lengths_per_s = 2.0;
        ph.core.reserve_cap = 0.2;
        ph.core.fuel_cap = 0.0;
        ph.core.maintenance_per_s = 1e-3;
        ph.motor_respiration_per_s = 1e-3;

        let rep = audit_params(&p, "walk");
        let row = rep.time_budget.iter().find(|r| r.lineage == "frondgrazer").unwrap();
        // Burn = 2e-3 /s, store = 0.2 -> 100 s walking @ 2 m/s = 200 m (4x half-world of 50 m).
        assert!((row.fast_walk_min - (100.0 / 60.0)).abs() < 1e-9);
        assert!((row.fast_walk_m - 200.0).abs() < 1e-9);
        assert!((row.fast_walk_over_half_world - 4.0).abs() < 1e-9);
    }

    /// Mechanism test: the pack predator display name is always "veilhound".
    #[test]
    fn pack_predator_display_name_is_veilhound() {
        assert_eq!(display_founder(Founder::Chorister), "veilhound");
        let rep = audit_params(&Params::defaults(), "names");
        let txt = format_text(&rep);
        assert!(txt.contains("veilhound"));
    }

    /// Mechanism test: FaunaConfig default helper compiles and carries all body founders.
    #[test]
    fn audit_covers_every_body_founder() {
        let p = Params {
            fauna: FaunaConfig::default(),
            ..Params::defaults()
        };
        let rep = audit_params(&p, "all");
        assert_eq!(rep.fauna.len(), body_founders().len());
        assert_eq!(rep.repro.len(), body_founders().len());
        assert_eq!(rep.carrying.len(), body_founders().len());
        assert_eq!(rep.time_budget.len(), body_founders().len());
    }

    /// Mechanism test: UTF-8 comments longer than 110 chars truncate cleanly on char boundaries.
    #[test]
    fn toml_comment_truncation_handles_multibyte_utf8() {
        let raw = format!(
            "[flora.springturf]\n# {}§—× extra comment text\nalpha = 2.0\n",
            "a".repeat(104)
        );
        let comments = extract_toml_comments(&raw);
        let hint = comments.get("flora.springturf.alpha").unwrap();
        assert!(hint.ends_with("..."));
        assert!(hint.chars().count() <= 110);
    }

    /// Mechanism test: `resolve_save_files` resolves newest ticked app-layout saves
    /// (`world-<tick>.voxel`, `flora-<tick>.bin`, `fauna-<tick>.bin`) and plain study saves.
    #[test]
    fn resolve_save_files_handles_app_ticked_and_study_layouts() {
        let base = std::env::temp_dir().join(format!("eco_lint_save_test_{}", std::process::id()));
        let app_dir = base.join("app");
        let study_dir = base.join("study");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&app_dir).unwrap();
        std::fs::create_dir_all(&study_dir).unwrap();

        for name in [
            "world-100.voxel",
            "flora-100.bin",
            "fauna-100.bin",
            "world-250.voxel",
            "flora-250.bin",
            "fauna-250.bin",
            "meta.json",
        ] {
            std::fs::write(app_dir.join(name), b"").unwrap();
        }
        let (w, fl, fa) = resolve_save_files(&app_dir).unwrap();
        assert_eq!(w.file_name().unwrap(), "world-250.voxel");
        assert_eq!(fl.file_name().unwrap(), "flora-250.bin");
        assert_eq!(fa.file_name().unwrap(), "fauna-250.bin");

        for name in ["world.bin", "flora.bin", "fauna.bin"] {
            std::fs::write(study_dir.join(name), b"").unwrap();
        }
        let (w2, fl2, fa2) = resolve_save_files(&study_dir).unwrap();
        assert_eq!(w2.file_name().unwrap(), "world.bin");
        assert_eq!(fl2.file_name().unwrap(), "flora.bin");
        assert_eq!(fa2.file_name().unwrap(), "fauna.bin");

        let _ = std::fs::remove_dir_all(&base);
    }

    /// Mechanism test: open-water evaporation scaling follows `weather::evaporation_scale`.
    #[test]
    fn open_water_evap_applies_humidity_law() {
        let mut p = Params::defaults();
        p.world.closed_water_budget = true;
        p.world.evaporation_m_per_s = 2e-5;
        p.world.climate.evaporation_rh_span = 0.4;
        // At RH = 0.80 (half of span 0.4 from saturation) and T = mean, scale is exactly 0.5.
        let rep = audit_params(&p, "evap");
        assert!((rep.hydrology.evap_ref_rh - 0.6).abs() < 1e-9);
        assert!(
            (rep.hydrology.evap_scaled_mm_per_sim_h / rep.hydrology.evap_nominal_mm_per_sim_h - 0.5)
                .abs()
                < 1e-9
        );
    }

    /// Mechanism test: key-block comments override section comments and distinguish
    /// curiosity-gate ES fossils from deliberate owner packages.
    #[test]
    fn provenance_comments_keep_block_scope_and_split_fossils() {
        let raw = "\
# Roster R2b: glassfilm\n\
[flora]\n\
seed_film_at_founding = true\n\
# The curiosity gate's ecology.\n\
decomposition = 0.0006885983393755254\n\
wood_decomposition = 0.00006885983393755254\n";
        let c = extract_toml_comments(raw);
        let wd = c.get("flora.wood_decomposition").unwrap();
        assert!(wd.contains("curiosity gate"));
        assert!(!wd.contains("glassfilm"));
        assert!(is_es_dump_fossil(
            "flora.wood_decomposition",
            "0.00006885983393755254",
            wd
        ));
        assert!(!is_es_dump_fossil(
            "flora.seed_film_at_founding",
            "true",
            c.get("flora.seed_film_at_founding").unwrap()
        ));
    }

    /// Mechanism test: 1x search/travel time scales inversely with cruise speed and
    /// linearly with daily metabolic intake when patch parcel is held fixed.
    #[test]
    fn search_travel_time_scales_with_need_and_inversely_with_speed() {
        let mut base = Params::defaults();
        base.world.width = 256;
        base.world.voxel_m = 0.25;
        let ph = &mut base.fauna.founders[Founder::Browser.index()];
        ph.adult_length_m = 1.0;
        ph.cruise_body_lengths_per_s = 1.0;
        ph.core.body_max = 10.0;
        ph.core.maintenance_per_s = 1e-5;
        ph.motor_respiration_per_s = 0.0;

        let mut fast = base.clone();
        fast.fauna.founders[Founder::Browser.index()].cruise_body_lengths_per_s = 2.0;

        let mut hungry = base.clone();
        hungry.fauna.founders[Founder::Browser.index()].core.maintenance_per_s = 2e-5;

        let rb = audit_params(&base, "base");
        let rf = audit_params(&fast, "fast");
        let rh = audit_params(&hungry, "hungry");
        let tb = rb.time_budget.iter().find(|r| r.lineage == "frondgrazer").unwrap();
        let tf = rf.time_budget.iter().find(|r| r.lineage == "frondgrazer").unwrap();
        let th = rh.time_budget.iter().find(|r| r.lineage == "frondgrazer").unwrap();

        assert!(tb.search_min_per_day > 0.0);
        assert!((tb.search_min_per_day / tf.search_min_per_day - 2.0).abs() < 1e-9);
        assert!((th.search_min_per_day / tb.search_min_per_day - 2.0).abs() < 1e-9);
    }

    /// Mechanism test: derived trophic transfer efficiency drops as lifetime respiration
    /// turnovers increase (matching real endotherm ~1-3% at high turnovers) and drops when
    /// N-limitation cuts tissue assimilation in `laws::digest`.
    #[test]
    fn derived_trophic_efficiency_follows_turnovers_and_digest_n_limit() {
        let mut low_turn = Params::defaults();
        low_turn.flora.vaulttree.n_tissue = 0.05;
        let ph = &mut low_turn.fauna.founders[Founder::Browser.index()];
        ph.core.body_max = 10.0;
        ph.core.body_min = 1.0;
        ph.core.birth_cost = 1.5;
        ph.core.n_tissue = 0.035;
        ph.core.maintenance_per_s = 1e-5;
        ph.motor_respiration_per_s = 0.0;
        ph.sleep_upkeep = 1.0;
        ph.core.lifespan_median_s = 100_000.0; // ~1 turnover
        ph.yield_by_food[Food::Foliage.index()] = 0.50;
        ph.protein_digestibility[Food::Foliage.index()] = 0.80;

        let mut high_turn = low_turn.clone();
        high_turn.fauna.founders[Founder::Browser.index()].core.lifespan_median_s = 4_000_000.0; // ~40 turnovers

        let mut n_limited = low_turn.clone();
        n_limited.flora.vaulttree.n_tissue = 0.005; // severe N shortage

        let te_low = derived_trophic_efficiency(&low_turn.world, &low_turn.flora, &low_turn.fauna, Founder::Browser);
        let te_high = derived_trophic_efficiency(&high_turn.world, &high_turn.flora, &high_turn.fauna, Founder::Browser);
        let te_nlim = derived_trophic_efficiency(&n_limited.world, &n_limited.flora, &n_limited.fauna, Founder::Browser);

        assert!(te_low > 0.15 && te_low < 0.35, "low-turnover TE={te_low}");
        assert!(te_high > 0.01 && te_high < 0.03, "high-turnover endotherm TE={te_high}");
        assert!(te_nlim < te_low * 0.5, "N-limited TE={te_nlim} vs {te_low}");
    }

    /// ECO-C2 mechanism test: `eco_lint` reports the biological year from `bio_year_days`
    /// independently of the Core progressive dry-season schedule.
    #[test]
    fn lint_decouples_biological_year_from_progressive_core_dry_cycle() {
        let mut a = Params::defaults();
        a.world.day.length_min = 12.0;
        a.world.climate.bio_year_days = 40.0;
        a.world.climate.dry_season = true;
        a.world.climate.dry_season_phase_days = 7.0;
        a.world.climate.dry_season_every_days = 9.5;
        a.world.climate.dry_season_len_days = 2.5;
        a.world.climate.dry_season_len_step_days = 0.5;
        a.world.climate.dry_season_len_max_days = 6.0;
        a.world.climate.dry_season_wet_step_days = 0.5;
        a.world.climate.dry_season_wet_min_days = 3.0;

        let mut b = a.clone();
        b.world.climate.dry_season_phase_days = 5.0;
        b.world.climate.dry_season_every_days = 6.5;
        b.world.climate.dry_season_len_days = 1.5;

        let ra = audit_params(&a, "a");
        let rb = audit_params(&b, "b");
        assert!((ra.clocks.year_days - 40.0).abs() < 1e-12);
        assert!((ra.clocks.year_s - 28_800.0).abs() < 1e-9);
        assert!((rb.clocks.year_days - ra.clocks.year_days).abs() < 1e-12);
        assert!((rb.clocks.k_year - ra.clocks.k_year).abs() < 1e-9);
        assert!((ra.clocks.dry_season_phase_days - 7.0).abs() < 1e-12);
        assert!((rb.clocks.dry_season_phase_days - 5.0).abs() < 1e-12);
        let text = format_text(&ra);
        assert!(text.contains("Biological year"));
        assert!(text.contains("Core dry cycle"));
        assert!(text.contains("progressive:"));
    }

    /// ECO-C3 mechanism test: on both code defaults and the shipped wide terrarium preset,
    /// Stage B P4 metabolism/growth/reproduction/flora calibration clears every confirmed
    /// audit outlier (N-limitation, slow juvenile maturation, unaffordable litters/gestation,
    /// night-dying plants) while keeping TURF-FIX transpiration and nut-vs-fruit N contrast intact.
    #[test]
    fn c3_metabolism_clears_audit_outliers_on_defaults_and_wide_preset() {
        let wide_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../config/desktop/terrarium-wide.toml");
        let wide_params = crate::fauna::config::load(&wide_path, &[])
            .expect("wide preset resolves");

        for (label, params) in [("defaults", Params::defaults()), ("terrarium-wide", wide_params)] {
            let r = audit_params(&params, label);

            // 1. Flora: every photosynthetic species survives night drain and preserves TURF-FIX.
            for fr in &r.flora {
                if let Some(nt) = fr.night_drain_pct {
                    assert!(nt < 20.0, "{label} {}: night drain {nt:.2}% >= 20%", fr.species);
                }
                if let Some(nt100) = fr.night_drain_unscaled_pct {
                    assert!(nt100 < 100.0, "{label} {}: unscaled night drain {nt100:.2}% >= 100%", fr.species);
                }
                if fr.species != "glowcap" && fr.species != "latticevine" {
                    assert!(
                        (fr.transpiration_mm_per_sim_h - 24.0).abs() < 0.25,
                        "{label} {}: TURF-FIX transpiration drifted to {:.2} mm/sim-h",
                        fr.species,
                        fr.transpiration_mm_per_sim_h
                    );
                }
            }
            // Protein-rich nuts stay strictly richer in mineral than fruit pulp.
            assert!(
                params.flora.vaulttree.fruit_mineral_fraction > params.flora.lanternberry.fruit_mineral_fraction,
                "{label}: vaulttree nuts must exceed lanternberry fruit in mineral fraction"
            );
            assert!(
                params.flora.vaulttree.fruit_mineral_fraction > params.flora.bloomcrown.fruit_mineral_fraction,
                "{label}: vaulttree nuts must exceed bloomcrown fruit in mineral fraction"
            );

            // 2. Fauna diets: zero N-limitation and fast juvenile maturation on every primary diet.
            for d in &r.diets {
                // Role call 5A deliberately makes litter near-worthless for capgnawer (yield 0.025).
                if d.lineage == "capgnawer" && d.food == "litter" {
                    continue;
                }
                assert!(
                    d.scope_n_adult >= 2.0 && d.scope_n_newborn >= 2.0,
                    "{label} {} on {}: N-limited (adult {:.2}, juv {:.2})",
                    d.lineage, d.food, d.scope_n_adult, d.scope_n_newborn
                );
                let pct = d.breed_pct_of_lifespan.expect("matures to breeding size");
                assert!(
                    pct <= 35.0,
                    "{label} {} on {}: slow juvenile maturation ({pct:.1}% of lifespan)",
                    d.lineage, d.food
                );
            }

            // 3. Reproduction: full litter/clutch fits inside reserve cap and gestation draw is small.
            for rep in &r.repro {
                if rep.lineage == "colonist" {
                    continue;
                }
                assert!(
                    rep.event_cost_over_reserve_cap <= 1.0,
                    "{label} {}: reproduction event ({:.2}x reserve) exceeds reserve cap",
                    rep.lineage, rep.event_cost_over_reserve_cap
                );
                assert!(
                    rep.gestation_share_of_surplus <= 0.5,
                    "{label} {}: gestation draw ({:.2}x surplus) exceeds bound",
                    rep.lineage, rep.gestation_share_of_surplus
                );
            }

            // 4. Endotherms fast in a bounded, play-relevant window (not immortal multi-hour tanks).
            for tb in &r.time_budget {
                if matches!(
                    tb.lineage.as_str(),
                    "seedporter" | "frondgrazer" | "veilhound" | "loftstrider" | "colonist"
                ) {
                    assert!(
                        tb.fast_walk_min >= 10.0 && tb.fast_walk_min <= 120.0,
                        "{label} {}: endotherm fast_walk_min {:.1} out of [10, 120] min",
                        tb.lineage, tb.fast_walk_min
                    );
                }
            }
        }
    }

    /// ECO-C3 flora mechanism test: every photosynthetic species' newborn (P/W = 1) and mature
    /// stand (P/W = alpha) clear carbon break-even in full open sky on nominal soil.
    #[test]
    fn c3_flora_newborns_pass_open_sky_break_even_cover() {
        let flora = FloraConfig::default();
        let monod = flora.initial_mineral / (flora.initial_mineral + 0.5);
        for sp in Species::ALL {
            let sc = flora.species(sp);
            if sc.trophic != Trophic::Photo {
                continue;
            }
            let cov_new = cubarium_voxel_flora::break_even_cover(sc, 1.0, 1.0, 1.0, 1.0, monod);
            let cov_mat = cubarium_voxel_flora::break_even_cover(sc, 1.0, sc.alpha, 1.0, 1.0, monod);
            assert!(
                cov_new > 1.2,
                "{}: newborn break_even_cover {:.3} too low to germinate in open sun",
                sp.name(), cov_new
            );
            assert!(
                (1.0 - sc.reserve_share) * cov_mat > 1.2,
                "{}: mature post-reserve cover {:.3} too tight for water_short",
                sp.name(), (1.0 - sc.reserve_share) * cov_mat
            );
        }
    }
}
