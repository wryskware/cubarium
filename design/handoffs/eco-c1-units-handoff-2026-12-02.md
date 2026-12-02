---
design_status: exploration
---

# Stage C Package 1 (`eco-c1-units`) — Handoff & Verification Report (2026-12-02)

- **Branch / Worktree:** `eco-c1-units` at `.claude/worktrees/eco-c1-units` (branched from Stage A+B `eco-audit-a` at `40349e359`; not merged).
- **Schema bump:** `no conversion: flora schema 47 refuses 46 saves; fauna schema 99 refuses 98 saves` (zero dual-version loader code, per Wrysk 2026-12-02 Decision 4).
- **Guiding ecology principles:** *Balance through roles* and *Shape the situation, don't script the behaviour.* Package C1 fixes the physical unit basis (`1 org = 1 kg dry`) without touching clocks (Package C2), reserves/fasting (Package C3), `TURF-FIX` transpiration rates, or colonist gameplay rules.

## 1. What Changed (Units Only — Today's 2 h Day / 10 h Year Clocks)

1. **Unified `1 org = 1 kg dry` across all flora, vines, and glassfilm:**
   - Set `foliage_kg_per_unit = 1.0` across `v1_base` and all 9 plant/fungal species in `crates/cubarium-voxel-flora/src/lib.rs`, scaling each species' mass-carrying fields (`wood_max`, `alive_min`, `donor_min`, `propagule_rate`, `nectar_*`, `fruit_*`, glowcap `wood_max_ceiling` / `establish_substrate_min`) so standing LAI, optical depth, and `TURF-FIX` canopy area/transpiration (`24.0 mm/h` vascular, `3.5 mm/h` latticevine) are preserved exactly.
   - Scaled `VineConfig::default()` mass-carrying fields ×`0.125` (`crates/cubarium-voxel-flora/src/cover.rs`), keeping `transpiration_m3_per_s` untouched.
   - Scaled `founder_log_organic = 0.168 kg` and glassfilm capacities (`film_capacity_per_m2 = 0.08`, `film_seed_per_m2 = 0.04`, land capacities `0.04` / `0.08` kg dry/m²).
2. **Ground-cover per-m² scaling (`Scale::Area`):**
   - Ground-cover species (`springturf`, `stonecushion`, `velvetpad`) are authored on `0.25 m` reference faces with `wood_max`, `alive_min`, `donor_min`, and `propagule_rate` tagged `Scale::Area` in `crates/cubarium-voxel-flora/src/registry.rs`, preserving standing `kg/m²`, LAI, and NPP/m²/day when `voxel_m` is halved.
3. **Explicit `flora.productivity_scale` (`P_world`, default `1.0`):**
   - Added `FloraConfig::productivity_scale` wired into photosynthetic stands (`step.rs`), ground cover (`groundcover.rs`), latticevine (`cover.rs`), glassfilm (`film.rs`), and `eco_lint` (`crates/cubarium-webmodel/src/lint.rs`), leaving Beer–Lambert canopy light attenuation and `TURF-FIX` transpiration untouched.
4. **Unified `1 org = 1 kg dry` across all fauna, colony, food-stock, scent, and ES interfaces:**
   - Set `COMMON_MASS_SCALE = 1.0` and mapped `gut_mass_factor(founder)` in `crates/cubarium-voxel-fauna/src/lib.rs` directly into real `kg dry` while preserving `body / mass_scale` for neural observations and `SIZE-NOT-MASS` hunt windows:
     - `bellwing 0.003 kg`, `ripple-snail 0.0466 kg`, `littershredder 0.12 kg`, `capgnawer 0.2043 kg`, `lanternjaw 0.42 kg`, `seedporter 0.45 kg`, `colonist 3.575 kg`, `frondgrazer 5.5 kg`, `veilhound 7.5 kg`, `loftstrider 36.0 kg`, `colony` built from `worker_organic = 6.5e-6 kg` (`leaf_m2_per_foliage = 13.0`).
   - Updated all 10 shipped presets (`config/{desktop,tachyon,voidrunner}/*.toml`), `crates/cubarium-voxel-sim/params/defaults.txt`, and `design/parameters.md`.
5. **Real unit couplings caught by the workspace test suite and fixed in production:**
   - `ScentConfig::nectar_full`: `0.02 → 0.0002 kg`, `ScentConfig::carrion_per_s`: `1.0 → 30.0`, `CueConfig::emit_reference`: `0.005 kg`.
   - `FoundingConfig::starter_litter_organic`: `0.06 kg` default (`0.0423 kg` in presets, preserving ~`0.5×` adult littershredder body) and `accept_founder_hours`: `0.05` (preserving the pre-kg plant-count-per-founder founding gate).
   - `SettlementConfig`: `store_organic = 210.0 kg` (`500 × 0.42`), `VAULTTREE_WOOD_PER_M3` numerator `5.0 → 2.1`, `ItemUnits`, `GatherKnobs`, and haul loads converted into `kg dry`.
   - `cubarium-session/src/view_state.rs`: `detritus_visible` threshold `0.05 → 0.005 kg dry` (`80 g/m²` on `0.25 m` faces) so ground litter/wood/carrion marks stay visible in the 3D voxel renderer.
   - `cubarium-voxel-sim/src/arena.rs`: ES arena patch sizes (`LITTER_PER_TILE = 0.02`, `REACQUISITION_LITTER_PER_PATCH = 0.0015`, `BROWSER_FOLIAGE_PER_STAND = 0.004`).

## 2. Verification Summary

- **Automated CPU tests (100% green):**
  - `4,993 / 4,993` passing across `cubarium-voxel-flora`, `cubarium-voxel-fauna`, `cubarium-voxel-sim`, `cubarium-webmodel`, `cubarium-voxel-colony`, `cubarium-search`, and `cubarium-session` (jobs `1202-115920-eco-c1-final-verify-18a4` + `1202-120241-eco-c1-lint-and-final-te-9abf`).
  - Targeted `cubarium` CPU tests (`foliage_states`, `a_list_past_the_cap_arrives_whole`, `a_capped_list_and_a_whole_mark_list_resync`): **100% passing**.
  - Dedicated C1 independent mechanism tests (`crates/cubarium-voxel-flora/tests/it/eco_c1_units.rs`, `crates/cubarium-voxel-sim/tests/it/eco_c1_units.rs`):
    - Unified `foliage_kg_per_unit == 1.0` on all 9 species.
    - Ground-cover `0.25 m` vs `0.125 m` voxel-halving invariance of standing `kg/m²`, LAI, and `NPP/m²`.
    - `productivity_scale` (`0.5× / 1.0× / 2.0×`) linear scaling on stands, vines, and glassfilm gross growth with bit-for-bit invariant Beer–Lambert canopy light attenuation and `TURF-FIX` transpiration.
    - End-to-end plant–herbivore–predator–decomposer conservation (`< 1e-9`) under `1 kg dry`.
    - Clean schema refusal of pre-kg saves (`flora 46 → 47`, `fauna 98 → 99`).

- **`eco_lint` on `config/desktop/terrarium-wide.toml` (`960 m²`, today's 2 h day / 10 h year clocks):**
  - All 9 flora species show `kg/u = 1.0000`; vascular transpiration unchanged at `24.0 mm/h` (`48.0 mm/d`), latticevine `3.5 mm/h` (`6.9 mm/d`).
  - Carrying capacity `@20%` dropped from the pre-C1 unit-inflated `~6,088` frondgrazers to **`263.8` frondgrazers**, **`109.4` loftstriders**, **`15.6` veilhounds** (~4 packs; 4-pack consumes `0.45 FG/d`), **`55.9` lanternjaws**, **`22.5` seedporters**, **`40.6` capgnawers**, **`32.3` colonists** (still under today's fast 2 h day NPP, ready for Package C2 clocks).

- **Staged fresh-world flux check (`terrarium-d72`, seed 1, 30 sim-min / 36,000 ticks, release build, job `1202-120628-eco-c1-staged-flux-check-5fca`):**
  - Founded cleanly (`accepted = true`), `262 → 5,467` stands, `48 → 87` living animals across all active lineages (`littershredder 30, capgnawer 20, ripple-snail 11, frondgrazer 8, bellwing 7, seedporter 4, veilhound 3, loftstrider 2, colony 2`, plus dormant lanternjaw clutches).
  - `97` births, `10` deaths, `137,397` bites, mean reserve fullness `0.523`.
  - Flora biomass `20.42 → 64.18 kg dry`, fauna biomass `253.23 → 234.20 kg dry`, `fixed_in = 46.70 kg`, `eaten = 4.12 kg` (**`8.8%` of `fixed_in`**), `transpired = 0.5067 m³`.
  - Conservation residuals over 36,000 ticks:
    - Flora `(O, N, E)` = `(4.65e-11, 1.42e-10, 8.72e-11)`
    - Fauna `(O, N, E)` = `(-3.87e-11, 1.46e-11, 2.96e-10)`
  - Zero NaNs, zero panics.

## 3. Next Step (Pending Review)

Ready for Wrysk & Fable review on branch `eco-c1-units`. Next package is **Stage C Package 2 (`eco-c2-clocks`)**: 12-minute world day (`K_day = 120×`), 8-hour biological year (40 world days, `K_year = 1,095×`), Core hydrology/evaporation + progressive dry-season cycle, and updated `eco_lint` pacing checks.
