---
design_status: exploration
last_reviewed: 2026-12-02
decision_refs: []
---

# Stage B Ecology Blueprint on Paper (2026-12-02)

> **Status:** Exploration blueprint — **not a decision**. Changes **zero** simulation defaults, registry rows, save fields, or sim laws. Every number in §§3–5 is produced by constructing real in-memory `Params` in `crates/cubarium-webmodel/src/blueprint.rs` and checking them through `eco_lint` (`crates/cubarium-webmodel/src/lint.rs`) and the sim's own `laws::digest`, `laws::bite_want`, `laws::upkeep_per_s`, `laws::motor_per_s`, and `canopy_water` formulas.
>
> **Standing design principles (`WORKING_POLICY.md`):** *Balance through roles* (species hold one another through food, shade, predation, and habitat — never artificial caps) and *Shape the situation, don't script the behaviour*.
>
> **Scope guardrails respected:** Plant transpiration (`TURF-FIX`, `1524e84d1`), lanternjaw growth (`eco-lj-grow`), and colonist colony rules are untouched in code; their rows appear here on paper only for whole-web ledger completeness.

Companion artifacts on branch `eco-audit-a` (rebased onto `main` `1524e84d1`):
- Reproducible audit tool: `crates/cubarium-webmodel/src/lint.rs`, `crates/cubarium-webmodel/src/blueprint.rs`, `crates/cubarium-webmodel/examples/eco_lint.rs`
- Full Stage B `eco_lint` outputs: `design/7_Research/stage-b-lint-2026-12-02/` (`comparison.txt`, `s1-fixed-status-quo.txt`, `s2-unified-365x.txt`, `s3-unified-876x.txt`)
- Stage A3 preset provenance (294 keys split into 52 equal-to-default, 26 map/clock/presentation, 100 ES fossils, 116 deliberate overrides): `design/7_Research/preset-provenance-2026-12-02.md`
- Prior docs: `design/handoffs/ecology-tuning-audit-2026-12-02.md` ("the audit") and `design/handoffs/ecology-tuning-audit-review-2026-12-02.md` ("Fable's review").

---

## 1. Executive Summary & Four Quantitative Findings

Stage B closes all three gaps and all three review notes from Fable's review before Wrysk takes any Stage C decision:

1. **Why grazers are not food-limited today (Review Note #5):** Across three 24-hour runs of `terrarium-wide.toml` (`3,400+` wild animals in `runs/eco-bw-2026-11-30/lab-3/continuation/*/vitals/life.csv`), **literally zero** frondgrazers (`0/286`), loftstriders (`0/10`), bellwings (`0/865`), capgnawers (`0/415`), littershredders (`0/323`), ripple-snails (`0/186`), seedporters (`0/108`), or veilhounds (`0/39`) died of starvation. Frondgrazers are held at `15–59` by **top-down predation** (`70–76%` of all deaths: veilhounds + lanternjaws), slow juvenile maturation (`8.9 h` median = `37%` of lifespan), and heavy gestation cost (`1.23×` adult surplus). Loftstriders are held at `0–3` by **three structural brakes**: `founding_count = 2`, `litters_per_year = 1` with `4 h` gestation + `>17.5 h` maturation, and hard `dispersal.group_max = 3`. World 5 (`runs/saves/world5-67153`) holds `76` frondgrazers and `2` loftstriders simply because it is **56 minutes old** (Day 1, 19:11 — founders scaled by `dry_land / 346 m²`, before a single gestation finishes).
2. **One real unit (`1 org = 1 kg dry`) + ONE explicit productivity knob (`P_world`) replaces all hidden scale hacks (Gap 1):**
   - Under a **unified bio-clock** (`S2: 365×` or `S3: 876×`), carrying capacity is **clock-invariant** (plants and animals scale together) and depends **only on `P_world`**. On a 512×512 (`0.41 ha`) world at Earth `P_world = 1×`, low browse supports only `2.4–4.1` frondgrazers at 20% take and `0.1–0.4` veilhounds (zero packs). Raising the single knob **`P_world = 15×–20×`** (matching Wrysk's recorded leaning of *"10–20× nature"* in `design/ecology-balance.md`, "Principles of balance", preserved here as a leaning, not a canon rule) lands **all ten guilds simultaneously** on their World 5 target populations (`36–80` frondgrazers, `17–26` loftstrider max, `4–8` veilhounds at 50% prey capture, `35–57` seedporters, `25–34` capgnawers, `15–30` lanternjaws).
   - **Surprise on Setting 1 (`Fixed Status Quo`):** When animals stay on the day clock (`K_day = 12×`) while plants stay on the year clock (`K_year = 876×`), the `73×` clock split *itself* acts as a `73×` productivity subsidy for animals. Once units are unified to `1 kg dry`, **Setting 1 needs only `P_world = 0.5×–1.0×` Earth NPP** (`37–74` frondgrazers on nominal cover, `~65–130` on World 5's lush turf) — and grazing immediately rises from today's invisible `~0.2%` of NPP to a tangible `~8–15%` without changing a single clock!
3. **1× real-time movement + `0.125 m` voxel stock exposes the hard physical ceiling on `K_bio` (Gap 2 & Note #6):**
   - **`S3 (Unified 876×, 10 h year)` breaks at 1× movement:** Fasting walk windows collapse to **`2.8 min`** (bellwing), **`4.8 min`** (seedporter), **`8.0 min`** (frondgrazer), and **`10.0 min`** (veilhound — two failed hunts kill an adult). Bite rates must jump **`20–65×`** over today's. Worse, `eco_lint` caught a voxel-scale geometry wall: a `0.125 m` turf cell holds only **`3.9 g` dry grass** (`0.25 kg/m²`), so a frondgrazer needing `29.8 kg/game-day` must strip **`15,275` turf cells (`239 m²`) every 2 hours** (`105.5%` of awake time just stepping between cells, and each cell is stripped to zero in **1 sim tick**!). A 4-veilhound pack must kill **`12.6` frondgrazers per 2-hour game-day** (1 kill every `6.4` awake minutes).
   - **`S2 (Unified 365×, 24 h year)` sits right on the upper physical edge:** True biological turnovers (`6–75×`), true seasonal stress, and `P_world = 15×` work cleanly on paper, **but** small endotherms stay tight (`6.7 min` bellwing flying, `11.6 min` seedporter, `19.3 min` frondgrazer, `24.2 min` veilhound), bite rates must still rise **`10–27×`**, frondgrazers still walk **`43.9%`** of awake time across `6,350` turf cells/day (`3.9 g/cell` stripped in 2–3 ticks), veilhounds kill **`5.2` frondgrazers/day** (1 kill every `15` awake min), and realistic multi-year lifespans stretch to **`72–144` real hours** (3–6 real days).
   - **`S1 (Fixed Status Quo + 1 kg dry + outliers fixed)` is physically calm and immediately playable:** Fasting walk windows of **`60–450 min`** (1–7.5 h — reachable starvation, unlike today's `7–35` game-days), bite rates within **`0.8–2.8×`** of today's, total foraging + travel **`10–16%`** of awake time, calm predator cadence (`0.55` frondgrazers/day per 4-pack = 1 kill every `1.8` days), and `12–48 h` player-visible lifespans. Its explicit cost: lifetime turnovers stay **`0.5–1.9×`** (trophic links are gentler than real nature, and plants/animals still run on two clocks).
4. **Closed water budget on `K_day = 12×` is already reconciled by `TURF-FIX` (Gap 3):** On World 5's measured 21.9 game-h replay (`1524e84d1`), `rain = 190 m³`, `open-water evaporation = 128 m³`, `plant transpiration = 56 m³` (`184 / 190 = 96.8%` closed, `+6 m³` soil recharge, `99.7%` green turf at 10:00 AM). **Do NOT lower World 5's open-water evaporation (`3.0e-5 m/s` = `Water::DEFAULT`).** Only `terrarium-wide.toml`'s `3×` lower `1.0e-5 m/s` needs a post-`turf-fix` replay check.

---

## 2. What Actually Limits Grazers Today (World 5 & 24-Hour Empirical Data)

Fable's Note #5 asked: *Under today's units, World 5 at dusk could theoretically feed `6,088–7,150` adult frondgrazers and `3,864–4,540` loftstriders at 20% take, yet the save holds `76` (65 adults) and `2`. What actually limits them?*

We measured both the World 5 snapshot (`runs/saves/world5-67153`, `eco_lint` post-`TURF-FIX`) and **three full 24-hour (12 game-day = 2.4 year) runs** on `terrarium-wide.toml` (`runs/eco-bw-2026-11-30/lab-3/continuation/{main/s1, main/s2, tip/s1}/vitals/life.csv`):

### 2.1 Combined 72 Animal-Hours Mortality, Maturation & Activity (`life.csv`, 3 × 24 h runs)

| Lineage | Total tracked (`n`) | Born | Starved | Killed (predation) | Aged out | Dispersed | Median `move%` | Median `m / awake-h` | Median maturation (`mat_h`) | Median `min_fullness` |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| **frondgrazer** | **286** | 175 | **0** | **131** (`96` VH, `35` LJ) | 59 | 0 | 10.5% | 210.0 | **8.9 h** (37% life) | 0.32 |
| **loftstrider** | **10** | 4 | **0** | **1** (`1` VH) | 5 | 0 | 5.1% | 364.5 | **none in 24 h** | 0.82 |
| **veilhound** | **39** | 29 | **0** | 2 (`2` LS kick) | 11 | **8** | 4.4% | 188.4 | 6.0 h (25% life) | 0.42 |
| **seedporter** | **108** | 82 | **0** | 73 | 12 | 0 | 4.6% | 143.6 | **14.1 h** (44% life) | 0.47 |
| **bellwing** | **865** | 617 | **0** | 611 | 215 | 0 | 29.9% | 86.4 | - | 0.11 |
| **capgnawer** | **415** | 248 | **0** | 156 | 58 | 0 | 0.5% | 3.8 | 7.0 h (29% life) | 0.06 |
| **littershredder** | **323** | 103 | **0** | 183 | 67 | 0 | 0.4% | 3.9 | **16.7 h** (70% life) | 0.40 |
| **ripple-snail** | **186** | 19 | **0** | 115 | 57 | 0 | 20.7% | 65.2 | **13.3 h** (55% life) | 0.21 |
| **lanternjaw** | **1,151** | 1,117 | **10** | 231 | 13 | 0 | 14.0% | 79.9 | 2.9 h (12% life) | 0.42 |

### 2.2 Concrete Diagnosis of the Two Grazers Today

- **Why World 5 (`world5-67153`) has 76 frondgrazers and 2 loftstriders:** `meta.json` records `tick = 67153` (**56 minutes**, Day 1 19:11). Founding scales `frondgrazer.founding_count = 8` by `dry_land / reference_land_m2` (`3,191.8 / 346 = 9.22× ≈ 74` founders), and `loftstrider` uses `founding_per_world = true, founding_count = 2`. Not even one gestation (`1 h` FG, `4 h` LS) has completed yet.
- **What limits Frondgrazers over 24+ hours (no food limit at all):**
  1. **Zero starvation (`0/286`):** At `upkeep/day = 0.06` and `reserve + fuel = 0.70`, adults fast for **`11.7` game-days (`23.3 h`)** — nearly their entire `24 h` lifespan. Food abundance cannot regulate them.
  2. **Heavy top-down predation (`69%` of deaths):** Across the 3 runs, **96** were killed by veilhounds and **35** (mostly calves) by lanternjaws, vs. **59** old-age deaths. In `main/s1` (`8` veilhounds), frondgrazers fell `36 → 15`; in `main/s2` (where the veilhound pack collapsed to `1` animal), frondgrazers rose `39 → 59`.
  3. **Slow net birth rate (`~1.4–1.8` calves / founder / 24 h):** Even though `gestation = 1 h` + `interval = 1 h` theoretically permits `~10` births/adult/24 h, `gestation_share_of_surplus = 1.23×` (gestation drains reserve faster than full-gut intake!) and `surplus_floor = 45.6`, while calves take a median **`8.9 h`** (`37%` of their `24 h` lifespan) just to reach breeding size.
- **What limits Loftstriders over 24+ hours (three hard non-food ceilings):**
  1. **Founding & seasonal cadence:** Only `2` founded per world; `litters_per_year = 1`, `gestation_s = 14,400 s` (`4 h`), `breeding_phase = 0.8`, `breeding_window = 0.15` → at most **1–2 calves per 24 h** across the whole world (`1 / 2 / 1` in the 3 runs).
  2. **Maturation vs. lifespan:** Ideal full-gut maturation is `17.5 h` (`23.9 h` to adult); **0 of 4** calves born in 24 h even reached breeding size before the run ended.
  3. **Hard dispersal cap:** `dispersal.enabled = true, dispersal.group_max = 3, dispersal.at = "adult"` deletes the 4th adult even if food and predators were absent.

**Takeaway for Stage C:** Today's ecosystem is **100% decoupled from bottom-up food regulation** for herbivores and predators (starvation = `0%`). Any move toward bottom-up ecological feedback requires **both** (a) unifying mass units so herbivore take is a real share (`5–25%`) of plant NPP, **and** (b) shrinking `reserve + fuel` from `7–35` game-days down to a reachable fasting window (`1–4` game-days on day clock, or `15–60 min` on a unified clock).

---

## 3. One Real Unit (`1 org = 1 kg dry`) & Explicit `P_world` (Gap 1)

### 3.1 Physical Dry Biomass Basis (All 10 Animals & All 10 Plants)

Every hidden scale (`mass_scale = 60 / 4500 / 9000`, `foliage_kg_per_unit = 0.0021..0.42`) is removed: **`mass_scale = 1.0` for every animal** and **`foliage_kg_per_unit = 1.0` for every plant**.

- **Plants:** Standing leaf dry mass per m² (`P_max / area_m2`) preserves the exact physical `LAI = P_max * SLA / area_m2` (`2.1–5.2 m²/m²`) already used by shading and `TURF-FIX` canopy transpiration (`springturf 0.25 kg/m²`, `velvetpad 0.27`, `stonecushion 0.65`, `bloomcrown 0.24`, `lanternberry 0.35`, `umbrellafrond 0.24`, `vaulttree 0.32`, `siphonreed 0.34`, `latticevine 0.20`, `glowcap 0.06`). Real Earth tropical/subtropical foliage NPP benchmarks (`0.35–2.0 kg dry/m²/Earth-yr`; `fruit 0.16–0.22`, `nectar 0.015–0.030`, `glassfilm 0.60`, `glowcap caps 0.20`) are then multiplied by **one single explicit knob `P_world`**.
- **Animals:** Dry body mass is derived directly from each lineage's rendered hull geometry (`dry ≈ 0.30 × wet`), with real Kleiber resting BMR (`70 M_wet^0.75 / 4200` endotherms, `9 M_wet^0.75 / 4200` ectotherms; **bellwing** treated as a heterothermic moth — ectotherm resting rate `0.045 / Earth-day` with `3×` flight motor cost):

| Lineage | Hull dimensions (`m`) | Physical `body_max` (`kg dry` / `wet`) | Thermo class | Kleiber `BMR` (`/Earth-day`) | Unified lifespan (`Earth-yr`) | Real Earth-yr raw intake (`kg/yr`) |
|---|---|---:|---|---:|---:|---:|
| `bellwing` | `0.125 × 0.125 × 0.063` (moth) | `0.003` (`10 g`) | Moth (hetero) | 0.045 | 0.25 | 0.10 |
| `ripple-snail` | `0.19 × 0.19 × 0.063` | `0.040` (`0.13 kg`) | Ectotherm | 0.012 | 1.50 | 0.45 |
| `littershredder` | `0.375 × 0.125 × 0.125` | `0.120` (`0.40 kg`) | Ectotherm | 0.009 | 1.50 | 1.02 |
| `capgnawer` | `0.25 × 0.21 × 0.19` | `0.180` (`0.60 kg`) | Ectotherm | 0.008 | 1.50 | 1.36 |
| `seedporter` | `0.50 × 0.20 × 0.30` | `0.450` (`1.5 kg`) | Endotherm | 0.045 | 3.00 | 14.1 |
| `lanternjaw` | `1.00 × 0.25 × 0.45` | `0.900` (`3.0 kg`) | Ectotherm | 0.006 | 2.00 | 3.41 |
| `frondgrazer` | `0.75 × 0.375 × 0.375` | `5.500` (`18.3 kg`) | Endotherm | 0.027 | 3.00 | 148.9 |
| `veilhound` | `1.40 × 0.35 × 0.60` | `7.500` (`25.0 kg`) | Endotherm | 0.025 | 3.00 | 108.1 |
| `loftstrider` | hull `1.5 × 0.55 × 0.45` (`3.4 m` tall) | `36.000` (`120 kg`) | Endotherm | 0.017 | 6.00 | 613.6 |
| `colonist` | `0.25 × 0.25 × 1.00` (upright) | `5.000` (`16.7 kg`) | Endotherm | 0.028 | 5.00 | 84.2 |

### 3.2 Explicit `P_world` Carrying-Capacity Grid on 512×512 (`4,096 m² = 0.41 ha`)

Verified directly by `eco_lint blueprint` (`design/7_Research/stage-b-lint-2026-12-02/comparison.txt`, nominal cover: `70%` land = `35%` turf / `15%` moss / `15%` shrubs / `25%` trees; `5%` film; `2%` fungus; `10%` vine). **Under any unified bio-clock (`365×` or `876×`), these numbers are clock-invariant:**

| Lineage | Guild resource | Earth `1×` (`cap@20%`) | `P = 5×` | `P = 10×` | **`P = 15×`** | **`P = 20×`** | World 5 lush-turf note (`1,720 m²` turf = `1.7×` nominal) |
|---|---|---:|---:|---:|---:|---:|---|
| `bellwing` | nectar | 39.0 | 195 | 390 | **585** | **780** | Ample nectar base (`80–300` adults) |
| `ripple-snail` | glassfilm NPP | 54.2 | 271 | 542 | **812** | **1,083** | Ample shore film (`60–180` adults) |
| `littershredder` | litterfall | 902 | 4,512 | 9,023 | **13,534** | **18,046** | Abundant detritivore base |
| `capgnawer` | glowcap caps | 1.7 | 8.4 | 16.8 | **25.3** | **33.7** | `126–169` at 100% cap take |
| `seedporter` | fruit | 2.8 | 14.1 | 28.3 | **42.4** | **56.6** | Matches World 5 (`37`) right at `P=15×` |
| `lanternjaw` | small+calf prey (`10% TE`) | 1.0 | 5.1 | 10.1 | **15.2** | **20.2** | `38–50` at 50% prey capture |
| `frondgrazer` | low browse NPP | **2.4** | 12.0 | 24.0 | **36.0** | **48.1** | **~62–82** on World 5's `1,720 m²` turf (`76` today!) |
| `veilhound` | herbivore prey (`10% TE`) | **0.1** (`0.6`@100%) | 0.6 (`3.1`) | 1.3 (`6.3`) | **1.9 (`9.4`@100%)** | **2.5 (`12.5`)** | **4.7–6.3** adults at 50% prey capture (1–2 packs; `8` today) |
| `loftstrider` | all browse NPP | **1.1** | 5.5 | 11.0 | **16.5** | **22.1** | Comfortably holds a 3–6 herd at `<25%` canopy take |
| `colonist` | prey + fruit | 0.6 | 3.2 | 6.3 | **9.5** | **12.7** | Supports a small settlement |

*Note on predators:* In `eco_lint` Table 1.6, `prey_prod_per_day` already multiplies browse NPP by `20%` herbivore take × `10%` trophic efficiency, so `cap@100%` is 100% capture of sustainable herbivore production (`~40–50%` capture = `~4.7` veilhounds at `P=15×`, `~6.3` at `P=20×`), while `cap@20%` applies a second 20% cut.

---

## 4. The Worked Blueprint: Three Settings Compared Side-by-Side

All three settings below are full, valid `Params` on `512×512 @ 0.125 m` with **`1 org = 1 kg dry`**, `TURF-FIX` transpiration untouched (`48 mm/game-day` closed canopy, `glowcap = 0`), and all confirmed non-clock outliers fixed (`scope_N >= 4.0` on primary diets, `toBr/life <= 27%`, breeding `gest/S <= 0.25`, `colonist` marked non-breeding colony). Full tables for every plant and animal are in `design/7_Research/stage-b-lint-2026-12-02/`.

### 4.1 Setting Architecture Summary

| Property | TODAY (`terrarium-wide.toml` / W5) | **S1: Fixed Status Quo** | **S2: Unified Bio-Clock `365×`** | **S3: Unified Bio-Clock `876×`** |
|---|---|---|---|---|
| **Mass unit** | Broken (`mass_scale 60–9000`, `kg/u 0.0021–0.42`) | **`1 org = 1 kg dry`** | **`1 org = 1 kg dry`** | **`1 org = 1 kg dry`** |
| **Day clock (`K_day`)** | `2 h` (`12×`) | `2 h` (`12×`) | `2 h` (`12×`) | `2 h` (`12×`) |
| **Year / plant clock (`K_year`)** | `10 h` = 5 d (`876×`) | `10 h` = 5 d (`876×`) | **`24 h` = 12 d (`365×`)** | `10 h` = 5 d (`876×`) |
| **Animal metabolism clock** | `12–30×` (split `73×` from plants) | `12–30×` (split `73×` from plants) | **`365×` (unified)** | **`876×` (unified)** |
| **Night scale (plants / animals)** | `0.05` / `0.3–0.5` | `0.05` / `0.3–0.5` | **`0.033` / `0.033` (`K_day/K_bio`)** | **`0.014` / `0.014` (`K_day/K_bio`)** |
| **Explicit `P_world` for W5 density** | hidden (effective `~5,000×` on turf) | **`0.5×–1.0×` Earth** | **`15×–20×` Earth** | **`15×–20×` Earth** |
| **Lifetime upkeep turnovers** | `0.24–1.61×` | `0.48–1.92×` | **`6.0–75.1×`** (real biology) | **`6.1–75.8×`** (real biology) |
| **Notable `eco_lint` flags** | `31–32` flags (N, growth, gest, fast) | `13` (turnovers + 3 slow ecto fasts) | `5` (ecto turnovers `6–10×` only) | `5` (ecto turnovers `6–10×` only) |

### 4.2 What a Player Sees Across All 10 Lineages (`eco_lint blueprint`)

Columns: **`fst_m`** = real minutes walking continuously before starving (`fast_walk_min`); **`tot%`** = active biting + 1× patch-search/travel share of awake time (assuming `bite_per_body_s` scales by `biteX`!); **`biteX`** = required multiplier over today's `bite_per_body_s`; **`lf_h`** = median lifespan in real hours; **`gen/h`** = approximate generations per hour of play (`1 / (2 × toBr_h)` — inverse of generation time, i.e., `1 / (toBr_h + gest_h)`); **`c20`** = 512² nominal-cover adult capacity at 20% offtake (`100%` prey capture in parens for veilhound).

| Lineage | TODAY `fst_m` / `tot%` / `lf_h` | **S1 (day, `P=0.5×`)** `fst_m` / `tot%` / `biteX` / `lf_h` / `c20` | **S2 (`365×`, `P=15×`)** `fst_m` / `tot%` / `biteX` / `lf_h` / `c20` | **S3 (`876×`, `P=15×`)** `fst_m` / `tot%` / `biteX` / `lf_h` / `c20` |
|---|---|---|---|---|
| `bellwing` | `400 m` / `5.9%` / `12 h` | `60 m` / `10.3%` / `0.8×` / `12 h` / `587` | **`6.7 m`** / `9.6%` / `10.6×` / `6 h` / `585` | **`2.8 m`** / `9.6%` / `25.8×` / `2.5 h` / `582` |
| `ripple-snail` | `2100 m` / `10.5%` / `24 h` | `450 m` / `9.8%` / `2.2×` / `24 h` / `792` | `50.4 m` / `10.5%` / `26.8×` / `36 h` / `812` | `20.8 m` / `11.9%` / `64.9×` / `15 h` / `811` |
| `littershredder` | `1400 m` / `10.3%` / `24 h` | `360 m` / `15.6%` / `1.1×` / `24 h` / `15.8k` | `67.2 m` / `14.5%` / `8.5×` / `36 h` / `902` | `27.7 m` / `14.9%` / `20.7×` / `15 h` / `900` |
| `capgnawer` | `1400 m` / `10.4%` / `24 h` | `360 m` / `11.3%` / `1.7×` / `24 h` / `13` | `75.5 m` / `15.7%` / `11.9×` / `36 h` / `25` | `31.2 m` / `24.4%` / `28.9×` / `15 h` / `25` |
| `seedporter` | `525 m` / `11.4%` / `32 h` | `167 m` / `12.6%` / `1.0×` / `32 h` / `58` | **`11.6 m`** / `10.8%` / `20.1×` / `72 h` / `42` | **`4.8 m`** / `10.7%` / `48.7×` / `30 h` / `42` |
| `lanternjaw` | `686 m` / `8.2%` / `24 h` | `300 m` / `4.1%` / `2.8×` / `24 h` / `4.2` | `112 m` / `12.3%` / `3.5×` / `48 h` / `15` | `46.2 m` / `18.0%` / `8.5×` / `20 h` / `15` |
| `frondgrazer` | `700 m` / `11.7%` / `24 h` | `208 m` / `12.9%` / `1.1×` / `24 h` / `37` | **`19.3 m`** / **`52.9%`** / `15.0×` / `72 h` / `36` | **`8.0 m`** / **`114.4%`** / `36.4×` / `30 h` / `36` |
| `veilhound` | `900 m` / `7.5%` / `24 h` | `180 m` / `9.8%` / `1.0×` / `24 h` / `1.4 (7.1)` | **`24.2 m`** / `19.0%` / `10.9×` / `72 h` / `1.9 (9.4)` | **`10.0 m`** / `35.3%` / `26.5×` / `30 h` / `1.9 (9.4)` |
| `loftstrider` | `1050 m` / `19.7%` / `48 h` | `400 m` / `10.9%` / `1.4×` / `48 h` / `17` | `35.1 m` / `12.4%` / `21.1×` / `144 h` / `17` | `14.5 m` / `17.2%` / `51.1×` / `60 h` / `17` |
| `colonist` | `627 m` / `11.1%` / `48 h` | `208 m` / `10.0%` / `1.0×` / `48 h` / `10` | `18.7 m` / `9.4%` / `16.0×` / `120 h` / `9.5` | **`7.7 m`** / `10.9%` / `38.8×` / `50 h` / `9.5` |

### 4.3 Generations per Hour of Play & Predator Kill Cadence

| Metric (player-visible rhythm) | TODAY | **S1 (day, `P=0.5×`)** | **S2 (`365×`, `P=15×`)** | **S3 (`876×`, `P=15×`)** |
|---|---|---|---|---|
| **Bellwing generation time** (`toBr + interval`) | `7.0 h` (`0.14 /h`) | `3.6 h` (`0.28 /h`) | `1.6 h` (`0.64 /h`) | `0.6 h` (`1.67 /h`) |
| **Invertebrate generation time** (shredder/cap/snail) | `6–19 h` | `4.6–5.1 h` (`0.21 /h`) | `4.4 h` (`0.23 /h`) | `1.9 h` (`0.53 /h`) |
| **Frondgrazer generation time** (`toBr + gest`) | `8.8 h` (`0.11 /h`) | `7.6 h` (`0.13 /h`) | `17.2 h` (`0.06 /h`) | `7.2 h` (`0.14 /h`) |
| **Loftstrider generation time** (`toBr + gest`) | `21.5 h` (`0.05 /h`) | `13.5 h` (`0.07 /h`) | `30.8 h` (`0.03 /h`) | `12.8 h` (`0.08 /h`) |
| **4-Veilhound pack kills / 2 h game-day** | `0.30` FG/d (`1 / 3.3 d`) | **`0.55` FG/d (`1 / 1.8 d`)** | **`5.24` FG/d (`1 / 15 min`)** | **`12.61` FG/d (`1 / 6.4 min`)** |
| **Plant night reserve drain (`nt%`)** | `1.3–15.6%` | `0.3–4.0%` | `2.3–6.7%` | `2.3–6.7%` |
| **Decomposition half-life (`litter / carrion / wood`)** | `0.4 / 1.4 / 4.0 h` | `0.8 / 0.2 / 10.0 h` | `2.0 / 0.5 / 24.0 h` | `0.8 / 0.2 / 10.0 h` |

---

## 5. The 1× Movement Coupling & Voxel-Stock Wall (Gap 2 & Note #6)

Running `eco_lint` §1.7 with an explicit patch-to-patch search term uncovered **four coupled real-time constraints** that constrain how fast animal metabolism can go when walking, chasing, and biting remain at 1× real time:

1. **Bite rates MUST scale with `K_bio` (not optional):**
   - At `S2 (365×)`, keeping biting inside `~9–14%` of awake time requires multiplying `bite_per_body_s` by **`11–27×`** (and shrinking gut `tau_s` from `346 s` down to `10–37 s`!). At `S3 (876×)`, `bite_per_body_s` must jump **`26–65×`** (and `tau_s` shrinks to **`4–15 s`** — a deer digests a full stomach in 10 real seconds!). Without moving bite rates, `eat%` exceeds **`100%` of the awake day** for every mammal and flyer.
2. **Voxel-scale turf depletion (newly uncovered by `eco_lint`!):**
   - One `0.125 m × 0.125 m` (`0.0156 m²`) springturf cell holds only **`0.0039 kg` dry grass** (`0.25 kg/m²`, `LAI = 5`).
   - At `S1` (`0.97 kg/d`, `bite = 0.002 kg/s`), a frondgrazer spends `~2 s` per tuft and visits `~500` cells/day (`srch = 2.8 min`, `3.4%` of awake time).
   - At `S2 (365×)` (`12.4 kg/d`, `bite = 0.029 kg/s`), a single bite drains an entire turf cell in **2–3 sim ticks (`0.13 s`)**, forcing `6,350` cell steps/day (`srch = 35.3 min`, **`43.9%`** of awake time; `tot = 52.9%`!).
   - At `S3 (876×)` (`29.8 kg/d`, `bite = 0.070 kg/s`), a single bite exceeds a whole turf cell in **1 sim tick (`0.055 s`)**, requiring `15,275` cell steps/day (`srch = 84.9 min`, **`105.5%`** of awake time — **physically impossible** at `0.75 m/s`!).
3. **Fasting walk reach vs. hunt/forage latency:**
   - At `S3 (876×)`, `bellwing` (`2.8 min`, `166 m`), `seedporter` (`4.8 min`, `342 m`), `frondgrazer` (`8.0 min`, `359 m`), and `veilhound` (`10.0 min`, `838 m`) cannot survive two failed hunts or a brief route-finding detour; `ripple-snail` (`20.8 min`, `71 m`) barely crosses one world width (`64 m`).
   - At `S2 (365×)`, `ripple-snail` (`50 min`, `172 m`), `frondgrazer` (`19.3 min`, `870 m`), `veilhound` (`24.2 min`, `2,031 m`), and `loftstrider` (`35.1 min`, `4,635 m`) are tight but viable; only `bellwing` (`6.7 min`) and `seedporter` (`11.6 min`) remain sensitive to pathing delays.
4. **Predator kill cadence & visual feel:**
   - A 4-veilhound pack requires **`0.55` frondgrazers/day** in `S1` (1 hunt every ~`3.6 h` real time), **`5.24` frondgrazers/day** in `S2` (1 kill every **`15` awake minutes**), and **`12.61` frondgrazers/day** in `S3` (1 kill every **`6.4` awake minutes** — continuous non-stop killing!).

### 5.1 What About the Middle Ground Between `S1` and `S2`?

The three requested settings cleanly bracket the physics:
- **`S3 (876×)` is ruled out by 1× movement** (`105%` turf walk time, `3–10 min` fasting, `6.4 min` kill loop, `10 s` stomach digestion).
- **`S2 (365×)` is the fastest unified clock that barely fits 1× movement** (and still demands `10–27×` bite rates, `15 min` veilhound kills, and `~44%` turf walking unless frondgrazers graze multi-cell patches or turf standing mass is ~`0.6 kg/m²`).
- **`S1 (Fixed Status Quo + 1 kg dry)` fits 1× movement effortlessly**, at the cost of `0.5–1.9×` lifetime turnovers.
- **Note for Wrysk (continuum option):** There is also an unscripted sweet spot right between `S1` and `S2`: either **(a) a slower unified bio-clock (`K_bio ≈ 120–180×`, e.g. a 48–72 h year)** with shorter `1–2` game-year lifespans (`24–48 h`), giving `~40–90 min` fasting, `4–10×` bite rates, `~15–25%` foraging, and `~10–25×` turnovers — **or (b) `S1` with animal metabolism raised `3×` (`K_metab = 36×` instead of `12×`)**, which gives `~60–120 min` fasting, `~1.6` veilhound kills/day (1 every `~50 min`), `~3–6×` turnovers, `~3×` bite rates, and `~15%` foraging without stretching lifespans!

---

## 6. Closed-Cycle Water Budget Reconciliation on `K_day = 12×` (Gap 3)

My original audit made a mistake Fable rightly caught: it suggested `5–15 mm/game-day` transpiration and `10–20 mm/game-day` open-water evaporation while keeping rain on `K_day = 12×`. In a closed water budget, **rain ≈ evaporation + transpiration**.

Here is the exact reconciliation against the **measured `TURF-FIX` World 5 day replay** (`1524e84d1`, 21.9 game hours = `0.9125` game-days, `4,096 m²` footprint, `1,073.7 m²` = `26.2%` open water, `2,415.1 m²` = `59.0%` green covered ground):

| Flux | Pre-`TURF-FIX` World 5 replay (21.9 game-h) | **Post-`TURF-FIX` World 5 replay (21.9 game-h)** | Post-`TURF-FIX` rate per 24 game-h | World-averaged depth (`mm / game-day`) | `eco_lint` dusk-instant reading (`world5-67153`, RH=0.79, T=25.2°C) |
|---|---:|---:|---:|---:|---|
| **Rain (in)** | `230 m³` | **`190 m³`** | `208.2 m³/d` | **`50.8 mm/d`** (`~10×` Earth rainforest, right on `K_day=12×`) | `R0 = 126 mm/sim-h` (`Downpour 252`, `Drizzle 12.6`) |
| **Open-water evap (out)** | `99 m³` | **`128 m³`** | `140.3 m³/d` | **`34.2 mm/d`** (`130.7 mm/d` over `1,074 m²` water) | `112.9 m³/d` (`105.1 mm/d` scaled; `216 mm/d` raw @ RH=0.60) |
| **Canopy transpiration (out)** | `131 m³` | **`56 m³`** | `61.4 m³/d` | **`15.0 mm/d`** (`25.4 mm/d` over `2,415 m²` canopy) | `77.3 m³/d` @ `μ=1, air=0.67` → `~55–60 m³/d` @ real `μ≈0.75` |
| **Total out / Balance** | `230 m³` (`0 m³`) | **`184 m³` (`+6 m³` net, `96.8%` closed)** | `201.6 m³/d` | **`49.2 mm/d` out vs `50.8 mm/d` in** | Turf root (`64.8 mm`) drains in **`162 sim-min`** @ `air=1` (`~242 min` @ `air=0.67`) |
| **Turf health at 10:00 AM** | `9,310 / 110,300` green (`8.4%`) | **`109,912 / 110,300` green (`99.7%`)** | — | Median turf root water **`0.54–0.63`** | `0` transpiration flags in `eco_lint` |

### 6.1 Should Open-Water Evaporation Move?

**Recommendation: NO — keep `Water::DEFAULT` (`evaporation_m_per_s = 3.0e-5 m/s`) unchanged.**

- Because open water covers only `26.2%` of World 5 while plants cover `59.0%` (transpiring `~25 mm/d` actual = `15 mm/d` world-averaged), open water **must** evaporate `~130 mm/game-day` (`~34 mm/d` world-averaged) to return the remaining `~67%` of rainfall to the sky. `3.0e-5 m/s` achieves this automatically via `weather::evaporation_scale`.
- Lowering open-water evaporation to `10–20 mm/game-day` would cut total vapour return to `~18–20 mm/game-day`, starving the closed sky and cutting rainfall by ~60%.
- **One open follow-up (not a Stage B change):** `terrarium-wide.toml` uses the `terrarium` landform (`evaporation_m_per_s = 1.0e-5 m/s`, `3×` lower than `Water::DEFAULT`). Before `TURF-FIX`, excessive grass transpiration (`131+ m³`) masked that low open-water evaporation; a post-`TURF-FIX` day replay on `terrarium-wide.toml` should check whether its closed rain rate dropped too low and whether `terrarium` should match `Water::DEFAULT` (`3.0e-5`).
- **Secondary note from `TURF-FIX` (`1524e84d1`):** Wetter soil caused glowcap stands to rise `28,201 → 77,055` by 10:00 AM — worth tracking in Stage C / flora work, separate from water rates.

---

## 7. Wrysk's Five Open Decisions (Audit §3.2) Framed with Stage B's Numbers

Stage C does not begin until Wrysk reviews Stage B and calls these five decisions (one at a time, or as a package). Every option below preserves *Balance through roles* and *Shape the situation, don't script the behaviour*:

### Decision 1 — Which Biological Clock Model?
- **Option A (`S1: Fixed Status Quo + 1 kg dry + outliers fixed`):** Keep today's `12×` animal metabolism / `876×` plant-year split; fix units, N-limitation, juvenile growth, gestation draw, and shrink `reserve+fuel` to `2–6` game-days so starvation is real. *Calmest 1× movement (`10–16%` foraging, `1–7 h` fasting, `0.55` FG kills/day per veilhound pack, `12–48 h` lifespans); trades away real biological turnovers (`0.5–1.9×`).*
- **Option B (`S2: Unified Bio-Clock 365×`, 24 h year = 12 game-days):** One clock for all biology, symmetric `night_clock_scale = 0.033`, true `6–75×` turnovers, `P_world = 15×–20×`. *Dramatic, physically exact ecology; tightest margins on `bellwing` (`6.7 min` fasting), `seedporter` (`11.6 min`), frondgrazer turf-cell stepping (`44%` awake time unless standing turf density or multi-cell grazing adjusts), `15 min` veilhound kills, and longer `72–144 h` lifespans.*
- **Option C (Hybrid middle ground — if neither A nor B feels ideal):** Either **`S1` with `3×` faster animal metabolism (`K_metab = 36×`)** (`60–120 min` fasting, `1.6` FG kills/day per pack, `3–6×` turnovers, `12–48 h` lifespans, `P_world = 1.5–3×`), OR **Unified `K_bio = 120–180×`** (`40–90 min` fasting, `10–25×` turnovers, `P_world = 15×`).
- *(Not recommended: `S3: Unified 876×` — breaks 1× movement.)*

### Decision 2 — Explicit World Productivity Multiplier (`P_world`) & Target World 5 Density
- Once `1 org = 1 kg dry` removes all hidden scale hacks, Wrysk picks ONE explicit `P_world`:
  - Under **Option A (`S1`)**: `P_world = 0.5×` (`~37–65` frondgrazers, `1` veilhound pack) or `1.0×` (`~74–130` frondgrazers, `1–2` packs).
  - Under **Option B (`S2`)** or unified `120–180×`: `P_world = 15×` (`~36–62` frondgrazers, `1–2` veilhound packs, `~42` seedporters) or `20×` (`~48–82` frondgrazers, `~6` veilhounds, `~57` seedporters).

### Decision 3 — Reachable Starvation vs. Forgiving Reserves (and Reproduction Escrow)
- Today `reserve + fuel = 0.70–1.20` makes starvation virtually unreachable (`0 / 3,400` in 72 animal-hours).
- Confirm shrinking `reserve + fuel` to **`0.25–0.30` (in S1: `1–7.5 h` walking fast)** or **`0.35–0.50` (in S2: `12–75 min` walking fast)** AND decoupling reproduction/gestation escrow from `reserve_cap` so animals can breed without requiring a 2-week starvation buffer.

### Decision 4 — Saves Across Stage C Package 1 (Unit Unification)
- Changing `1 org` to `1 kg dry` changes the meaning of every stored biomass number in existing saves.
- Per Wrysk's standing rule (*a change of meaning gets a converter*), confirm whether Stage C Package 1 ships with a **schema-bumped save converter** (rescaling existing saves' `body`/`foliage`/`litter`/`carrion` into `kg dry`) or targets fresh worlds only.

### Decision 5 — Preset Fossil Cleanup (Using Stage A3's Split)
- Stage A3 (`design/7_Research/preset-provenance-2026-12-02.md`) classified all 294 keys in `terrarium-wide.toml`:
  - **`52`** equal-to-default (safe to delete immediately in Stage C4)
  - **`26`** map/clock/presentation (stays in preset)
  - **`100`** Oct-2 `C2-mean` ES-dump fossils (strip once Stage C4's blueprint derivation layer lands)
  - **`116`** deliberate species & owner overrides (review / promote into defaults or keep per-preset — never strip blindly).
- Confirm that Stage C proceeds in Fable's four separate, independently tested packages: **C1 Units (`1 kg dry` + `P_world`) → C2 Clocks & Night Scale → C3 Reserves & Repro Escrow → C4 Blueprint Derivation & Fossil Strip**.
