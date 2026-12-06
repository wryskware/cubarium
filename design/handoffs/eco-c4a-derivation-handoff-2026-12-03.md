---
design_status: exploration
date: 2026-12-03
branch: eco-c4a-build
---

# ECO-C4a Follow-Up Handoff — Main Merge, Schema 48 & Derivation Layer

**Guiding principles (restated):** *Balance through roles* and *Shape the situation, don't script the behaviour.*

## 1. Main Merge & Flora Schema 48

- Merged today's `main` (dead-body `remains` + `SIGHT-PUSH`) into `eco-c4a-build` at commit `da148fea0`.
- Resolved all five conflicts cleanly with zero dual-version loader code:
  - `crates/cubarium-voxel-flora/src/snapshot.rs`: kept `main`'s `47: REMAINS` note and bumped `ECO-C1` to `SCHEMA = 48` (updated `crates/cubarium-voxel-flora/tests/it/eco_c1_units.rs` to assert clean refusal of schema `47`).
  - `crates/cubarium-voxel-fauna/src/load_equal_indep_tests.rs` & `crates/cubarium-voxel-sim/tests/it/load_maps_indep.rs`: kept clean refusal assertions for pre-C1 schema `46/47` flora and `98` fauna saves.
  - `crates/cubarium-voxel-sim/params/defaults.txt` & `design/parameters.md`: regenerated from the post-merge + derivation-layer code (`params --write design/parameters.md`).
- Fixed two test-fixture-only assumptions in `main`'s new `remains` tests under ECO-C1's kg-dry body masses:
  - `crates/cubarium-voxel-fauna/src/remains_contract_tests.rs` (`stepped_rot_lands_at_the_inclusive_spent_threshold`): scaled the test's local `Browser` `body_max` to `512.0` so its dyadic `8.0`-unit test carcass stays on the single `CENTRE` face as intended (`// This site is alone`), preserving every exact dyadic assertion.
  - `crates/cubarium-voxel-sim/tests/it/remains_world_contract.rs` (`the_same_tick_cuts_and_bites_and_overlapping_deaths_survive_a_checkpoint`): relaxed `cut.organic == 0.25` to `1e-13` (matching lines 183–185 below it) to absorb 1-ULP IEEE-754 rounding (`(0.25 / 3.575) * 3.575 = 0.24999999999999997`).
- Left the post-dry breeding rule's tests untouched (independent pass at merge).
- Did not tune any numbers; waiting on Fable's `runs/eco-c4a-first-dry-2026-12-03/reading.txt`.

## 2. Derivation Layer Architecture

A single clock/production input struct now drives both plant and animal per-second rates:

- **`cubarium_voxel::weather::EcologyClocks`** (`crates/cubarium-voxel/src/weather.rs`):
  - `day_s` (`720.0`), `daylight` (`0.67`), `plant_night_factor` (`0.11`), `bio_year_s` (`28_800.0`), `k_metab_over_day` (`1.5`), `p_world` (`6.0`), plus `EcologyClocks::from_world(...)` and helpers (`photo_year_s`, `active_year_s`, `eff_day_frac`).
- **Flora (`crates/cubarium-voxel-flora/src/derive.rs`):**
  - `FloraConfig::derived(clocks)` (with `Default` delegating to `EcologyClocks::DEFAULT`), `VineConfig::derived(clocks)`, and `SpeciesConfig::*()` presets all compute rates from `PhotoSpec` (Earth tropical/subtropical NPP, leaf lifespan in bio-days, basal respiration share, Earth fruit/nectar benchmarks) and `EcologyClocks`:
    - Photosynthetic stands: `assimilation`, `maintenance`, `senescence`, `foliage_rate`, `wood_rate`, `propagule_rate`, `seed_max_age_s` / `seed_attrition_per_s`, `flower_s` / `fruit_drop_s` / `fruit_rest_s`, `fruit_cap` / `fruit_per_s`, `nectar_cap` / `nectar_per_s`.
    - Glowcap: `foliage_rate`, `maintenance`, `senescence`, `wood_rate`, `substrate_uptake_per_s`, `propagule_rate`, `seed_max_age_s` / `seed_attrition_per_s`.
    - Latticevine: `assimilation`, `leaf_upkeep`, `regrow_rate`, `nectar_per_face_s`, `fruit_per_face_s`.
    - Glassfilm & decay: `film_capacity_per_m2`, `film_growth_per_s`, `film_maintenance_per_s`, `film_land_growth_per_s`, `film_land_capacity_*`, `film_seed_per_m2`, `decomposition`, `wood_decomposition`.
- **Fauna (`crates/cubarium-voxel-fauna/src/derive.rs`):**
  - `FaunaConfig::derived(clocks)` (with `Default` delegating to `EcologyClocks::DEFAULT`) computes from `AnimalSpec` (Earth BMR, endotherm/ectotherm flag, cruise-to-basal ratio, lifespan in bio-years, growth fraction of life) and `EcologyClocks`:
    - Per-lineage: `sleep_upkeep`, `maintenance_per_s`, `motor_respiration_per_s`, `lifespan_median_s`, `growth_max_per_s`, `heal_cost`, gut `digestion_s` & `bite_per_body_s` (via `gut_mass_gut`, preserving `scope_E`), reproduction clocks (`gestation_s`, `birth_interval_s`, `surplus_hold_s`, `incubation_s`, `clutch_hold_max_s`).
    - Subsystems: `Larva::bellwing_derived` (`period_s`, `starve_s`, `death_per_s`, `crowd_death_per_s`, `founding_emerge_per_h`), Veilhound `Pack` derivation (`litter_interval_s`, `independence_age_s`, `provision_rate_per_s`), `nurse::nursing_derived` (`weaning_age_s`, `nurse_rate_per_s`), `predation_derived` (`egg_viability_median_s`, `wound_heal_per_s`, `heal_cost`, `egg_upkeep_per_s`), `colony_derived` (`attack_m2_per_h`, `handling_s`, `worker_death_per_s`, `brood_s`, `swarm_per_h`, `colony_lifespan_s`), `life.ecological_day_s`, and `settlement.latrine.{urgent_after_s, hold_s}`.

## 3. What Stays Hand-Set and Why

- **Hydrological transpiration (`SpeciesConfig::transpiration_m_per_s`, `TURF-FIX` 24 mm/sim-h):** Coupled to rainfall and soil hydrology closure, not the biological year or `p_world`; scaling it with `p_world` would desiccate upland soil.
- **Carrion scavenging decay (`FloraConfig::carrion_decomposition = 1 / 5400 s`):** Real-time 1.5-hour persistence window so a single Frondgrazer kill feeds a Veilhound pack across multiple meals rather than rotting on the accelerated bio-year clock.
- **Standing physical masses & geometry:** `wood_max`, `alpha`, `specific_leaf_area_m2_per_kg`, `foliage_kg_per_unit = 1.0`, crown/hull dimensions (`crown_*_m`, `adult_*_m`), `gut_mass_factor`, `body_min` / `birth_body` fractions, `reserve_cap`, `fuel_cap`, `stomach_k`, `scope_e`, `mass_exponent`, and yields/digestibilities. These are physical quantities (kg dry, m, dimensionless shares), not clock rates.
- **Real-time movement, perception, combat, and behaviour timers:** `cruise_body_lengths_per_s`, `yaw_cap_rad_per_s`, strike `windup_s` / `lunge_s` / `recovery_s`, `Flight` flush timings, `Amphibious` desiccation/rehydration clocks, `SenseTable` ranges, and `TeacherConfig` / `HuntConfig` / `CueConfig` / `RemainsConfig` real-time cadences — these govern watchable on-screen motion and tactile interaction at 1× real time.
- **Species roles, habitat gates, and founding counts:** Moisture/light/saturation thresholds, dispersal modes, `breeding_after_dry_days`, prey lists, and founding counts encode ecological roles rather than clock conversions.
- **Lanternjaw egg-bank / first-instar parasite knobs (`DORMANT_EGGS_PLACEHOLDER`, `parasite_*`, `lanternjaw_juvenile_factor`):** Left intact to stay merge-clean with `eco-lj-grow` (`parasite_take_body_per_day` / `parasite_host_bear_per_day` are already day-counted against `life.ecological_day_s`).
- **Pre-kg pile-height weights newly merged from `main` (`SIGHT-PUSH`):** `flora.litter_kg_per_unit = 0.0021`, `flora.dead_wood_kg_per_unit = 0.42`, and `flora.carrion_kg_per_unit = 0.0578` were left untouched per "do not tune yet"; once tuning resumes after Fable's reading, these three should likely align to `1.0` (dry kg) / `~3.33` (wet/dry for carrion) under ECO-C1's `1 org = 1 kg dry`.

## 4. Verification

- **Zero-drift check (`defaults.txt` vs pre-merge `038108f74`):** Across all 8,459 shared parameters, 8,386 are bit-for-bit identical, 62 derived rates match within `<= 0.0103%` (restoring full `f64` precision over 5-sig-fig literals), and Seedporter `nurse_rate_per_s` moves `+0.16%` (`1.44e-4` -> exact `1.2 * maint_per_s = 1.4423e-4`). The 9 added and 3 removed keys are exclusively from `main`'s `remains` / `SIGHT-PUSH` merge.
- **Mechanism scaling-law tests:** 5 new unit tests (`cubarium-voxel-flora::derive::tests` + `cubarium-voxel-fauna::derive::tests`) verifying `p_world`, `day_s`, `bio_year_s`, and `k_metab_over_day` scaling laws and `scope_E` invariance.
- **`eco_lint` (`config/desktop/terrarium-wide.toml`):** Clean pass.
- **Full CPU `nextest` suite (lab job `1203-060108-c4a-cpu-suite-final-28ed`, zero warnings):**
  - 9 ecosystem/sim crates: **6,147 / 6,147 passed** (45 skipped).
  - `cubarium` CPU (`not test(hosted_frame) & not test(gpu)`): **1,021 / 1,021 passed** (723 GPU/hosted skipped).
  - Total: **7,168 / 7,168 passed**.
