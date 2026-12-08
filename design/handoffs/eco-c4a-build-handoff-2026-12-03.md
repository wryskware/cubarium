---
design_status: exploration
date: 2026-12-03
branch: eco-c4a-build
base_commit: 677accb52
merged_main: 4b81187b0
---

# Stage C Package 4a (`eco-c4a-build`) Handoff

## Scope
Implements **Stage C Package 4a (Building Phase)** on top of Package C3 (`677accb52`, `eco-c3-metabolism`), merged cleanly with current `main` (`4b81187b0`), closing every buildable review point from Fable's C3 review (`design/handoffs/ecology-tuning-audit-review-2026-12-02.md`) and fixing the four concrete clock/rate defects uncovered by Fable's 2-hour C2-vs-C3 first-dry-season run (`runs/eco-c3-first-dry-2026-12-03/reading.txt`).

Design principles carried forward: *Balance through roles* and *Shape the situation, don't script the behaviour*.

`eco-c4a-build` is committed and **unmerged** (ready for review and the **C4b** 2-hour+ first-dry-season validation run). `eco-c1-units`, `eco-c2-clocks`, and `eco-c3-metabolism` remain untouched.

## What Changed

### 1. Merged Current `main` (`4b81187b0`) & Fixed Post-Merge Scent Test
- Merged 205+ commits from `main` (including `PAR-START`, `PAR-FINISH`, `GC-FAUNA`, and `smell_scan_indep_tests.rs`); regenerated `crates/cubarium-voxel-sim/params/defaults.txt` and `design/parameters.md`.
- Fixed `senses::source_scan_tests::indep::two_fungal_stands_on_one_face_hold_their_summed_emission` (`crates/cubarium-voxel-fauna/src/smell_scan_indep_tests.rs`): sized `cue.emit_reference` from the smaller stand's edible stock so the test verifies summed emission independently of unit scale (`kg dry` glowcap caps are ~`0.0008 kg`).

### 2. Wrysk's Post-Dry-Season Breeding Rule (Fable C3 Point 5 & `design/veilhound.md`, "Breeding and the dry season")
- Added `DrySeasonClock { Off, BeforeFirst, Cycle(DrySeasonCycle) }`, `Climate::dry_season_clock`, `World::dry_season_clock`, and `VoxelView::dry_season_clock` (`crates/cubarium-voxel/src/{weather,world}.rs`).
- Added `#[serde(default)] pub breeding_after_dry_days: f64` to `Reproduction` (`crates/cubarium-voxel-fauna/src/lib.rs`, registered in `registry.rs`) and `Reproduction::season_allows_in(year, dry, season)` wired into `step/births.rs` (live births & egg-laying) and `crates/cubarium-webmodel/src/fauna/model.rs`:
  - When `breeding_after_dry_days > 0` and dry seasons are active, conception stays closed before the first dry season (`BeforeFirst`) and during drought (`in_dry`), opens for `breeding_after_dry_days` world days immediately after a dry season ends, and stays capped at `litters_per_year` per biological year (`40` world days = `8 h`).
  - When dry seasons are disabled (`Off`), falls back cleanly to `breeding_phase` + `breeding_window` on the biological year.
- Set Veilhound `breeding_after_dry_days = 2.0` (`24` min post-dry window, `litters_per_year = 1`) in `crates/cubarium-voxel-fauna/src/body.rs` and all 10 shipped presets (`config/{desktop,tachyon,voidrunner}/*.toml`), and updated stale Loftstrider/Veilhound preset comments honestly.
- Added independent mechanism test `post_dry_season_breeding_follows_dry_end_and_caps_per_bio_year` in `crates/cubarium-voxel-fauna/src/testpass2_life_tests.rs`.

### 3. Removed Default-Pinning Tests & Aligned Colony Day-Counted Knobs (Fable C3 Points 3 & 6)
- Removed `c3_metabolism_clears_audit_outliers_on_defaults_and_wide_preset` and `c3_flora_newborns_pass_open_sky_break_even_cover` from `crates/cubarium-webmodel/src/lint.rs` (`eco_lint` CLI owns default audits; tests verify mechanisms only).
- Updated day-counted colony working defaults in `crates/cubarium-voxel-fauna/src/settlement.rs` for the 12-minute world day (noted as ECO-C4a working defaults for the colony thread to tune):
  - `LandingKnobs::provisions_days`: `1.5` → **`5.0`** (`60` real min, ~1 colonist fasting window)
  - `StationKnobs::rack_keep_days`: `1.0` → **`3.0`** (`36` real min of meat per colonist)
  - `ReadyKnobs::days`: `3.0` → **`5.0`** (`60` real min of huntable food in reach)

### 4. Fixed Four Concrete Clock/Rate Defects from Fable's 2-Hour C3 Run & C3 Points 1–2
1. **Bellwing larval clock (`crates/cubarium-voxel-fauna/src/{larva,body}.rs`):**
   - In the 2h C3 run, `bellwings` collapsed `89 → 1` with `larvae_emerged = 0` of `410` larvae because `Larva::BELLWING.period_s` remained at `4.0 h` while adult lifespan dropped to `2.0 h`.
   - Scaled `Larva::BELLWING` to `period_s = 1.0 h` (`3,600 s`), `starve_s = 450 s`, `death_per_s = 2.0e-4` (`~49%` 1-h background survival), `crowd_death_per_s = 1.6 / 3600`, `founding_emerge_per_h = 30.0`, and raised Bellwing adult median lifespan `2.0 h → 4.0 h` (`0.5` bio-year = `4×` larval period).
2. **Carrion persistence (`crates/cubarium-voxel-flora/src/lib.rs`):**
   - In the 2h C3 run, 4 Veilhounds killed `11` prey (`7` Frondgrazers, `~45 kg`) while eating only `7.04 kg` because C3's `carrion_decomposition = 1.81e-3 /s` (`tau = 9.2 min`) rotted `~85%` of each kill before the next meal.
   - Set `carrion_decomposition = 1.8519e-4 /s` (`tau = 1.5 h = 7.5` world days, matching C2's proven `1.4 h` carcass persistence).
3. **Fresh-world starting plant cover & honest founding gate (`crates/cubarium-voxel-flora/src/{lib,registry}.rs`, `crates/cubarium-voxel-fauna/src/knobs.rs`):**
   - Raised legacy 0.25m-era ~1% bare-dirt flora founding densities (`springturf` `0.6/160 → 6.4/2200` ~10% meadow cover; scaled `velvetpad`, `stonecushion`, `bloomcrown`, `umbrellafrond`, `lanternberry`, `siphonreed`, and `glowcap` `0.15/40 → 1.5/200`), widened `founder_colony`/`founder_cap` search bounds in `registry.rs`, and restored `FoundingConfig::accept_founder_hours` from `0.005` back to **`0.05`**.
4. **Plant productivity `P_world: 3.0× → 6.0×` & glowcap survival (`crates/cubarium-voxel-flora/src/{lib,cover}.rs`):**
   - In the 2h C3 run, plants fixed `14.5×` less than C2 (`139` vs `2,022 kg`), `standing_foliage` fell `41.1 → 22.1 kg` from minute 10, Frondgrazer reserves sat at `0.00` from hour 1, and all `8` founding glowcaps were grazed below `alive_min` by minute 10.
   - Doubled photosynthetic `assimilation`, `foliage_rate`, `wood_rate`, `fruit_per_s`, `nectar_per_s`, glassfilm growth/upkeep (preserving `15:1` = `2.2 m` light floor), latticevine growth/crops, and glowcap uptake/regrowth/spore rates (`P_world = 6.0×`, well within Wrysk's *"10–20× nature"* leaning), leaving basal plant `maintenance`, leaf lifespans, `1 kg dry` masses, `productivity_scale = 1.0`, and **`TURF-FIX` `24.0 mm/sim-h` transpiration untouched**.

## Verification
- **Full CPU test suite** (lab job `1203-013432-eco-c4a-final-cpu-7723`, zero compiler warnings):
  - 9-crate CPU `nextest` (`cubarium-voxel`, `cubarium-voxel-flora`, `cubarium-voxel-fauna`, `cubarium-voxel-sim`, `cubarium-webmodel`, `cubarium-voxel-colony`, `cubarium-search`, `cubarium-session`, `cubarium-observatory`): **6,070 / 6,070 passed (100%)**.
  - `cubarium` crate CPU `nextest` (`not test(hosted_frame) & not test(gpu)`): **1,021 / 1,021 passed (100%)** (`7,091 / 7,091` total).
- **`eco_lint config=config/desktop/terrarium-wide.toml`** (same job):
  - `TURF-FIX` `24.0 mm/sim-h` intact, `carrion tau = 1.50 h` (`7.50 d`), Bellwing `life_h = 4.0 h`.
  - Nominal carrying capacities comfortably cover `terrarium-wide` founders: `frondgrazer cap@20% = 33.9`, `veilhound cap@100% = 9.6`, `loftstrider cap@20% = 15.5`, `seedporter cap@20% = 14.2`, `capgnawer cap@20% = 51.7`, `bellwing cap@20% = 345.8`.
- **30-sim-min fresh-world release check** (`eco_c1_units::staged_fresh_world_flux_check`, `terrarium-d72`, seed 1, `36,000` ticks = 2.5 day/night cycles, lab job `1203-014401-eco-c4a-fresh-world-30m-a1fc`, founding time `1.626 s`):
  - `stands: 910 → 3,599` (C3: `261 → 466`), `flora_org: 35.90 → 52.48 kg dry` (`+46%`, C3: `21.84 → 24.68 kg`).
  - `fixed_in: 28.44 kg` (`3.1×` C3's `9.28 kg`), `eaten: 13.86 kg` (`48.7%` of `fixed_in`, down from C3's `81.0%`), `transpired: 0.5010 m³`.
  - `animals: 48 → 115` (`126` births, `11` deaths, `172,010` bites, `mean_reserve_frac = 0.490`) across all 10 lineages: `littershredder 30`, `ripple-snail 29`, `capgnawer 23` (up from `15`), `bellwing 9` (up from `4` founders — larvae already emerging inside 30 min!), `frondgrazer 8`, `lanternjaw 5`, `seedporter 4`, `veilhound 3`, `loftstrider 2`, `colony 2`.
  - Conservation residuals: flora `(-3.87e-11, 3.09e-10, -7.09e-11)`, fauna `(-2.56e-11, -2.07e-12, -7.89e-11)` — all `< 1e-9`, zero NaNs.

## Next
- Ready for review and **Stage C Package 4b** (the 2-hour+ first-dry-season multi-seed validation run on `terrarium-wide` to verify Frondgrazer reserves/births, Veilhound kill cadence & post-dry breeding, Glowcap/Capgnawer dry-season persistence, and Bellwing multi-generation turnover).
