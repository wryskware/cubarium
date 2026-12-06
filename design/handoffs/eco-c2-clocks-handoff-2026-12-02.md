---
design_status: exploration
date: 2026-12-02
branch: eco-c2-clocks
base_commit: 6ae60c036
---

# Stage C Package 2 (`eco-c2-clocks`) Handoff

## Scope
Implements **Stage C Package 2 (Clocks & Core Hydrological Cycle)** on top of Package C1 (`6ae60c036`), keeping animal metabolism/fasting/reserve recalibration isolated for Package C3 and fine balance/preset cleanup isolated for Package C4.

Design principles carried forward: *Balance through roles* and *Shape the situation, don't script the behaviour*.

## What Changed

### 1. 12-Minute World Day (`crates/cubarium-voxel/src/weather.rs`)
- `DayClock::default()`:
  - `length_min`: `120.0` → **`12.0`** (`720 s`, `K_day = 120×` nature).
  - `daylight`: unchanged at `0.67` (~`8.0 min` sun up, ~`4.0 min` watchable night).
  - `plant_night_factor`: `0.05` → **`0.11`** (`K_day / K_year = 120 / 1,095`, matching Stage B `P4`; with nights 10× shorter, per-night maintenance drain is ~4.5× gentler than before).
- Closed hydrology per real second (`Water::DEFAULT` rain/evaporation and `TURF-FIX` `24 mm/sim-h` plant transpiration) is **untouched**; `WeatherSpeed::Auto` scales automatically from `5.03×` → `22.46×`.
- Non-`weather_speed`-scaled climate time constants scaled for the 12-min day / 30-min Cycle-1 dry season:
  - `dry_gap_min_s` / `dry_gap_max_s`: `300.0 / 900.0` → **`60.0 / 180.0` s** (1–3 min so storms do not wait longer than a full day).
  - `dry_season_warm_min`: `30.0` → **`6.0` min** (20% of a 30-min Cycle-1 dry season).

### 2. Decoupled 8-Hour Biological Year (`crates/cubarium-voxel/src/weather.rs`, `crates/cubarium-voxel-fauna/src/edit.rs`)
- Added `Climate::bio_year_days` (default **`40.0` world days** = `40 × 12 min = 8.0 h = 28,800 s`, `K_year = 1,095×` nature; `0` disables the year clock).
- `Climate::year`, `Climate::year_s`, and `edit::conception_year` now read `bio_year_days` from tick 0 (`year 0, phase 0` at tick 0), completely decoupled from the Core's wet/dry maintenance schedule. Changing `dry_season_*` knobs or toggling `dry_season` never alters annual breeding (`litters_per_year`) or biological year length.
- `LifeConfig::ecological_day_s` stays at `7200.0` in Package C2 so rider parasitism (`parasite_take_body_per_day / ecological_day_s`) does not jump 10× ahead of Package C3's animal metabolism pass.

### 3. Progressive Core Dry-Season Schedule (`crates/cubarium-voxel/src/weather.rs`, `world_rows.rs`)
- Added additive `#[serde(default)]` progression knobs to `Climate` / `ClimateSpec` (zero schema bump, zero dual-version code):
  - `dry_season_phase_days`: `7.0` world days (`84 min` at 1× / `28 min` at 3× — inside Wrysk's 5–10 day first-dry window).
  - `dry_season_every_days`: `9.5` world days (Cycle 0 = `7.0 d` wet + `2.5 d` dry).
  - `dry_season_len_days`: `2.5` world days (`30 min` at 1× / `10 min` at 3×).
  - `dry_season_len_step_days`: `0.5` world days added per cycle up to `dry_season_len_max_days = 6.0` (`72 min`).
  - `dry_season_wet_step_days`: `0.5` world days removed per cycle down to `dry_season_wet_min_days = 3.0` (`36 min`).
- Setting both step knobs to `0.0` recovers exact flat-period behavior; setting `dry_season_len_days = 0.0` disables all dry seasons even with positive steps.
- Implemented `Climate::dry_season_cycle` / `Climate::dry_season_cycle_lengths` and `World::dry_season_cycle` as a pure O(1) closed-form function of tick (no extra mutable weather state; `LOAD-EQUAL` preserved byte-for-byte across dry-season boundaries).

### 4. Real 12-Minute-Day Issues Caught & Fixed During Verification
- **Colony latrine daily grace (`crates/cubarium-voxel-fauna/src/settlement.rs`):** `urgent_after_s (600 s) + hold_s (300 s) = 900 s` exceeded the 12-min (`720 s`) daily latrine deadline (`max_hold_days = 1.0`), making `due` fire on the first tick of any bowel content. Scaled `urgent_after_s` to `60.0 s` and `hold_s` to `30.0 s` (preserving the same 87.5% / 8.3% / 4.2% daily shares).
- **Webmodel stochastic twin hatching at dusk (`crates/cubarium-webmodel/src/fauna/model.rs`):** 12-minute days crossed dusk inside `the_twin_keeps_whole_bodies`, exposing fractional host splitting (`hatch * n / total`) under `Draws::Twin`. Fixed to categorical whole-body assignment under `Draws::Twin`.

### 5. Presets, Audit Tooling & Docs
- Updated all 17 shipped presets under `config/{desktop,tachyon,voidrunner}/` (`length_min = 12`, `bio_year_days = 40.0`, progressive Core dry-season defaults; desktop terrarium presets keep `dry_season = true`, voidrunner/tachyon/voxel keep `dry_season = false`).
- Updated `eco_lint` (`crates/cubarium-webmodel/src/lint.rs`) and `blueprint.rs` to report World Day, Biological Year, and Progressive Core Dry Cycle separately.
- Regenerated `design/parameters.md` and `crates/cubarium-voxel-sim/params/defaults.txt` via `params --write design/parameters.md`.

## Verification
- **8-crate CPU test suite** (`cubarium-voxel`, `cubarium-voxel-flora`, `cubarium-voxel-fauna`, `cubarium-voxel-sim`, `cubarium-webmodel`, `cubarium-voxel-colony`, `cubarium-search`, `cubarium-session`, lab job `1202-125906-eco-c2-final-verify-3f4b`): **5,927 / 5,927 passed (100%)**, including new independent C2 mechanism tests (`the_biological_year_follows_bio_year_days_independently_of_dry_season`, `progressive_core_dry_season_escalates_monotonically_and_matches_cycle_sum`, `progressive_schedule_and_bio_year_roundtrip_and_preserve_load_equal`, `lint_decouples_biological_year_from_progressive_core_dry_cycle`).
- **Targeted `cubarium` CPU tests** (same job): **12 / 12 passed**.
- **`eco_lint config=config/desktop/terrarium-wide.toml`** (lab job `1202-130512-eco-c2-lint-and-staged-c-55f6`): confirms `12.0 min` day (`K_day = 120.0x`), `40.0 d = 8.0 h` bio-year (`K_year = 1095.0x`), progressive Core dry cycle (`1st dry @ day 7.0 = 84 min`, `len 2.5 d = 30 min`, `+0.5d dry cap 6.0d`, `-0.5d wet floor 3.0d`), and intact `TURF-FIX` `24.0 mm/sim-h` (`4.8 mm/12-min-day`, `161.9 sim-min` root drain @ `air = 1`).
- **30-sim-min fresh-world conservation check** (`terrarium-d72`, seed 1, `36,000` ticks = **2.5 full 12-min day/night cycles**, release, lab job `1202-130512-eco-c2-lint-and-staged-c-55f6`):
  - `stands: 262 → 3,367`, `animals: 48 → 110` across all lineages (including Veilhound `3`, Frondgrazer `8`, Loftstrider `2`, Seedporter `4`, Lanternjaw `5`), `206,097` bites, `117` births, `7` deaths, `mean_reserve_frac = 0.433`.
  - `fixed_in = 30.99 kg`, `eaten = 2.98 kg` (`9.6%` of `fixed_in`), `transpired = 0.4049 m³`.
  - Conservation residuals: flora `(7.09e-12, 2.02e-10, 1.44e-11)`, fauna `(-7.97e-11, 1.47e-11, 1.04e-10)` — all `< 1e-9`, zero NaNs.

## Next
- Ready for review or proceeding to **Stage C Package 3 (`eco-c3-metabolism`)** (recalibrating animal upkeep, reserves/fasting, gut throughput, N-limitation, juvenile growth, and reproduction/care to the 12-min day & 8-h biological year).
