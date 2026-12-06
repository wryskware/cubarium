---
design_status: exploration
date: 2026-12-02
branch: eco-c3-metabolism
base_commit: 6bbe291a1
---

# Stage C Package 3 (`eco-c3-metabolism`) Handoff

## Scope
Implements **Stage C Package 3 (Animal & Plant Metabolism, Reserves, Gut, Growth, Reproduction, Decomposition, and Preset Cleanup)** on top of Package C2 (`6bbe291a1`, `eco-c2-clocks`), aligned to Stage B `P4` (`12 min` world day = `720 s`, `8 h` biological year = `28,800 s` = `40` world days, `180×` metabolic / `1,095×` life-history clocks, `1 org = 1 kg dry`, `P_world = 3.0×`).

Design principles carried forward: *Balance through roles* and *Shape the situation, don't script the behaviour*.

`eco-c3-metabolism` is committed and **unmerged** (ready for review alongside `eco-c1-units` and `eco-c2-clocks`).

## What Changed

### 1. Fable C1 + C2 Review Cleanup
- `crates/cubarium/src/voxel/stand_marks_indep_tests.rs`: updated `litter` fixture value to `0.001` kg dry (`994 / 994` `cubarium` CPU tests pass).
- `crates/cubarium-voxel/src/weather.rs` & `crates/cubarium-voxel/src/world_rows.rs`: refreshed comments and marked `dry_season_*` / `bio_year_days` provenance as `"tuned (ECO-C2 working default)"`.

### 2. Fauna Metabolism, Reserves, Gut, Growth, Reproduction & Care (`crates/cubarium-voxel-fauna/src/`)
- **`body.rs`, `knobs.rs`, `lib.rs`, `nurse.rs`, `registry.rs`:**
  - Recalibrated all 10 lineages (`Bellwing`, `RippleSnail`, `Littershredder`, `Capgnawer`, `Seedporter`, `Lanternjaw`, `Frondgrazer`, `Veilhound`, `Loftstrider`, `Colonist`) to Stage B `P4` (`12m` day, `8h` bio-year):
    - Adult upkeep, tightened `reserve_cap` / fasting windows (`fast_walk_min`: endotherms `27–82 min`, ectotherms `110–245 min`), and `LifeConfig::ecological_day_s = 720.0`.
    - Gut throughput, `bite_per_body_s`, `stomach_k`, and `n_tissue` / `n_target` / `assimilation_efficiency` so every primary diet clears N-limitation (`scope_E = 7.0–21.2`, `scope_N = 4.05–21.2`; `Capgnawer` on `litter` remains intentionally `0.70×` per Role Call 5A).
    - Juvenile growth (`Br/Lf% = 7.4–26.7%`), gestation/incubation/nursing/provisioning windows (`gest/S = 0.02–0.05`, `nurs/S = 0.20`, `prov/S = 0.19`), and `FoundingConfig::accept_founder_hours` (`0.05 → 0.005`, preserving the `0.025` world-day founding gate).
    - Sized multi-young `body_min` / `birth_cost` / `egg_organic` so every full litter/clutch fits inside tightened C3 reserves (`ev/Res = 0.60–0.84 <= 1.0`).
    - Fixed `gut_mass_gut` to evaluate each lineage against its primary food.
    - Kept `Bellwing` `brood_share = 0.0`, and kept `DORMANT_EGGS_PLACEHOLDER` and `lanternjaw_juvenile_factor` untouched so `eco-lj-grow` stays merge-clean.
- **`manifest.rs`:** updated `Manifest::{blind,browser,lanternjaw}` to derive `adult_energy_reference` and `adult_reserve_reference` via `SelfReferences::of(...)` instead of pre-C3 hardcoded `reserve_cap` values.

### 3. Flora NPP, Upkeep, Senescence, Crops, Glassfilm, Latticevine & Decomposition (`crates/cubarium-voxel-flora/src/`)
- **`lib.rs`, `cover.rs`:**
  - Calibrated all 8 photosynthetic species to exact Stage B `P4` actual `NPP / m² / bio-yr` (`3.60, 3.00, 4.50, 1.05, 1.50, 4.80, 3.60, 6.00`) accounting for nominal soil `nutrient_monod = 2/3` and basal stem/root respiration (`8–15%` GPP), so every newborn clears `canopy_pays` in open sky (`cov_new = 1.69–6.49`) and per-night drain sits at `0.17–3.82%` (unscaled `1.5–34.8%`).
  - Preserved **`TURF-FIX` `24.0 mm/sim-h` transpiration untouched**, kept `FloraConfig::productivity_scale = 1.0`, and preserved C1 `wood_max` and `foliage_kg_per_unit = 1.0`.
  - Preserved protein-nut vs energy-fruit contrast (`vaulttree.fruit_mineral_fraction = 0.040` vs `lanternberry` / `bloomcrown` `0.025`, giving Seedporter `scope_N = 6.15` on fruit and `7.00` on nuts).
  - Updated `glowcap`, `latticevine`, glassfilm (`FILM_LAND_*` & `film_seed_per_m2`), and decomposition (`litter 0.66 h`, `carrion 0.15 h`, `wood 8.00 h`).

### 4. Shipped Preset Cleanup & Parameter Dump
- Stripped ~250 lines per file of stale 2-hour-day / curiosity-gate ES-dump overrides from all 10 live presets (`config/desktop/{terrarium-512,terrarium-d72,terrarium-d96,terrarium-wide,terrarium,voxel}.toml`, `config/tachyon/voxel.toml`, `config/voidrunner/{terrarium-d72,terrarium-d96,terrarium}.toml`), preserving deliberate role/habitat/look overrides and updating `loftstrider.nursing.{weaning_age_s = 2880.0, nurse_rate_per_s = 5.45e-5}`.
- Regenerated `design/parameters.md` and `crates/cubarium-voxel-sim/params/defaults.txt` via `params --write design/parameters.md`.

### 5. Real Ecological & Code Bugs Caught During Verification
1. **Flora `nutrient_monod = 2/3` & newborn `P/W = 1` break-even:** initial C3 flora rates failed `canopy_pays` in open sky for `springturf` and `stonecushion`; adjusting `assimilation` for nominal `monod = 2/3` and basal respiration resolved newborn establishment across all 8 photo species.
2. **Protein-nut vs energy-fruit contrast:** equal `0.030` mineral fractions erased Seedporter's nut craving contrast; restored `vaulttree = 0.040` vs `lanternberry` / `bloomcrown = 0.025`.
3. **Multi-young affordability & stale Manifest references:** tightened C3 `reserve_cap` caused `ev/Res > 1.0` for multi-young litters/clutches and broke `Manifest::{blind,browser,lanternjaw}` hardcoded references; fixed both cleanly.
4. **Founding gate on 12-min day:** `FoundingConfig::accept_founder_hours` was still `0.05` real hours (10× stricter on a 12-min day), rejecting valid small training terrains; scaled to `0.005`.

## Verification
- **New independent C3 mechanism tests** (`crates/cubarium-webmodel/src/lint.rs`, zero pinned defaults):
  - `c3_metabolism_clears_audit_outliers_on_defaults_and_wide_preset`
  - `c3_flora_newborns_pass_open_sky_break_even_cover`
- **`eco_lint config=config/desktop/terrarium-wide.toml`** (lab job `1202-231734-eco-c3-final-verify-40e9`):
  - Flora night drain `0.17–3.82%` (unscaled `1.5–34.8%`), `TURF-FIX` `24.0 mm/sim-h` intact, `kg/u = 1.0000`, decomposition `0.66 / 0.15 / 8.00 h`.
  - Fauna primary diets: `scope_E = 7.0–21.2`, `scope_N = 4.05–21.2`, `Br/Lf% = 7.4–26.7%`, `ev/Res = 0.60–0.84`, endotherm `fast_walk_min = 27–82 min`, feeding/search budget `4.2–13.4%` (`Frondgrazer` `51.6%`).
  - All Stage B audit outliers cleared (only the expected decoupled-clock lifetime turnover notes, Lanternjaw ambush fasting `40.9 d / 80 d`, and Capgnawer's intentional `0.70×` fallback on `litter`).
- **Full CPU test suite** (lab job `1202-231734-eco-c3-final-verify-40e9`, zero compiler warnings):
  - 8-crate CPU `nextest` (`cubarium-voxel`, `cubarium-voxel-flora`, `cubarium-voxel-fauna`, `cubarium-voxel-sim`, `cubarium-webmodel`, `cubarium-voxel-colony`, `cubarium-search`, `cubarium-session`): **5,929 / 5,929 passed (100%)**.
  - `cubarium` crate CPU `nextest` (`not test(hosted_frame) & not test(gpu)`): **994 / 994 passed (100%)**.
- **30-sim-min fresh-world release check** (`eco_c1_units::staged_fresh_world_flux_check`, `terrarium-d72`, seed 1, `36,000` ticks = **2.5 full 12-min day/night cycles**, release, lab job `1202-232039-eco-c3-fresh-world-30m-6260`):
  - `stands: 261 → 466`, `animals: 48 → 104` across all 10 lineages (`littershredder 32`, `ripple-snail 29`, `capgnawer 15`, `frondgrazer 8`, `lanternjaw 5`, `bellwing 4`, `seedporter 4`, `veilhound 3`, `loftstrider 2`, `colony 2`).
  - `births: 107`, `deaths: 3`, `bites: 127,172`, `mean_reserve_frac: 0.512`.
  - `flora_org: 21.84 → 24.68 kg dry`, `fauna_org: 208.05 → 179.87 kg dry`, `fixed_in: 9.28 kg`, `eaten: 7.52 kg` (`81.0%` of `fixed_in`), `transpired: 0.1950 m³`.
  - Conservation residuals: flora `(-4.135e-12, 1.774e-10, -8.811e-12)`, fauna `(-2.311e-11, -3.507e-12, -5.110e-11)` — all `< 1e-9`, zero NaNs.

## Next
- Ready for review on `eco-c3-metabolism` (stacked on unmerged `eco-c1-units` → `eco-c2-clocks`).
- Multi-day/multi-year stability studies and any fine balance passes belong to **Stage C Package 4 (`eco-c4-balance`)** after review.
