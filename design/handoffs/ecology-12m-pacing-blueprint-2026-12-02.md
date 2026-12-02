---
design_status: exploration
last_reviewed: 2026-12-02
decision_refs: []
---

# 12-Minute Day Pacing Blueprint & 4-Scenario Timing Matrix (2026-12-02)

> **Status:** Exploration blueprint on paper — **not a decision**. Changes **zero** simulation defaults, registry rows, save fields, or simulation laws. Every table below is generated directly from real in-memory `Params` evaluated by `eco_lint pacing` (`crates/cubarium-webmodel/src/blueprint.rs` + `lint.rs`, calling the sim's own `laws::digest`, `laws::bite_want`, `laws::upkeep_per_s`, `laws::motor_per_s`, and `canopy_water` laws).
>
> **Standing design principles (`WORKING_POLICY.md`):** *Balance through roles* and *Shape the situation, don't script the behaviour*.
>
> **Scope guardrails respected:** Plant transpiration (`TURF-FIX`, `1524e84d1`), lanternjaw growth (`eco-lj-grow`), and colonist colony rules are untouched in code; `eco_lint` evaluates them read-only.

Companion artifacts on branch `eco-audit-a` (rebased onto `main` `0ac14d562`):
- Working leanings recorded in `design/direction.md` (2026-12-02: 12-min day leaning, first dry season 5–10 days = 60–120 min, 4-scenario test set, agriculture/domesticated grazers/pests/invasives leaning)
- Full `eco_lint pacing` outputs: `design/7_Research/pacing-12m-lint-2026-12-02/` (`pacing-comparison.txt`, `p2-pure-120x.txt`, `p1-balanced-360x.txt`, `p3-fast-sitting-720x.txt`)
- Refreshed Stage B outputs (now with derived predator `TE` from `laws::digest` and explicit baseline header): `design/7_Research/stage-b-lint-2026-12-02/comparison.txt`
- Prior docs: `design/handoffs/ecology-clocks-return-handoff-2026-12-02.md`, `design/handoffs/ecology-blueprint-stage-b-2026-12-02.md`, `design/handoffs/ecology-tuning-audit-review-2026-12-02.md`.

---

## 1. Executive Summary: Answers to Questions 7–11

Switching from a 2-hour day (`K_day = 12×`) to Wrysk's working **12-minute day (`720 s` = `8.0 min` sun + `4.0 min` night, `K_day = 120×`)** with a **Core dry season every 5–10 days (`60–120 min`, illustrative `7 d = 84 min`, lasting `2.5 d = 30 min`)** solves the core day/night vs. 1×-movement paradox that trapped Stage B's 2-hour-day options:

| Question (Return Handoff §6) | Answer from `eco_lint pacing` |
|---|---|
| **Q7. Which clock owns which rate?** | **4 clean clocks, never mixed:** **(1) Spatial physics (`1×` real time):** walking, chasing, biting, combat. **(2) Day + Weather + Animal Metabolism (`K_day = K_metab = 120×`):** 12-min day (`8m` sun / `4m` night), circadian sleep (`0.5 / 0.3`), and animal upkeep — so **1 game day = 1 real biological day of eating and sleeping** (zero day/night metabolic split!). **(3) Water (`K_water = 12–30×`, i.e., `1.0–2.5× TURF-FIX` per real second — NOT `10×`!):** keeps wet-season turf green and makes bare/unirrigated turf cure inside a 30-min dry spell. **(4) Life-History & Plant Growth (`K_life = 360–720×` = `12–24 h` bio-year) + Core Dry Cycle (`7 d = 84 min`):** separate from each other; Core dry season is a Core maintenance pulse, not a solar year. |
| **Q8. Reachable dry-season fasting + safe 4-min night at 1× movement?** | **YES — cleanly solved.** At `K_metab = 120×`, a 4-minute night drains only **`0.2–2.5%`** of animal reserve, while walking fasting windows sit at **`23 min`** (bellwing), **`43 min`** (seedporter), **`72 min`** (frondgrazer), **`90 min`** (veilhound), **`131 min`** (loftstrider), and **`173–260 min`** (invertebrates) — survivable across any night, yet reachable inside 1–2 dry spells or a prey collapse. Bite rates need only **`2.5–5.7×`** today's (never `25–65×`), and frondgrazer foraging + search stays **`24.5%`** of awake time (no voxel-depletion wall). |
| **Q9. Plant regrowth & crop pacing for Scenario #1 + Agriculture?** | Under **`P3 (K_life = 720×`, `12.2 h` bio-year)**, a clear-cut vaulttree grove regrows to mature canopy in **`~2.6 real hours`** (hurts across 2 dry cycles, recoverable in 2–3 sittings), bare soil dries `33%` faster than shaded woodland (`65 m` vs `97 m`), and a future fast 30-bio-day crop matures in **`60 min` (`5` twelve-minute days)** — harvesting right before the 84-min first dry season, while a 90-bio-day main crop (`180 min = 15 d`) must survive the first dry season! Under **`P1 (K_life = 360×`, `24.3 h` bio-year)**, fast crops take `120 min` (`10 d`), missing a 60–90 min first dry season unless fast-forwarded. Under **`P2 (Pure 120×`, `73 h` bio-year)**, crops (`6–18 h`) and grazer booms (`40–122 h`) are far too slow for a play sitting. |
| **Q10. Closed water budget at a 12-minute day?** | **Scale water per real second (`1.0–2.5× TURF-FIX`), NEVER `10×` per game day.** Multiplying `TURF-FIX` (`24 mm/sim-h`) by `10×` would drain turf roots in `16 min` and create `2.5 m/h` firehose rain. At **`2.0–2.5× TURF-FIX` per real second** (`rain R0 = 252–315 mm/sim-h`, `evap = 216–270 mm/sim-h` raw / `108–135` @ RH=0.80, `transpiration = 48–60 mm/sim-h` = `9.6–12.0 mm / 12-min day`), the exact `TURF-FIX` closure ratio (`96.8%` closed on World 5) is preserved identically, while turf roots (`64.8 mm`) drain in **`65–81 min`** on sun-baked ground vs. **`97–121 min`** under canopy shade — creating the exact dry-season & deforestation contrast! |
| **Q11. Derived predator transfer efficiency (`laws::digest`, Caution #2)?** | Replaced the hardcoded `10% TE` in `lint.rs` with `derived_trophic_efficiency(...)` computed from `laws::digest`, `laws::upkeep_per_s`, `laws::motor_per_s`, parental package cost, and lifespan. **Huge finding:** Under a pure unified clock (`S2`, `S3`, or `P2`), frondgrazer `TE = 2.1%` (true endotherm biology!), which feeds only **`2.5–3.0` Veilhounds** at `100%` prey capture on `0.41 ha` even at `P_world = 20×` (not even one 4-pack!). Under **`P1 (120×/360×)`**, derived `TE = 6.0%` (`7.0` Veilhounds @ 100%, **1 full pack** at `P_world = 6×`); under **`P3 (120×/720×)`**, derived `TE = 10.4%` (`12.3` Veilhounds @ 100%, **1–2 full packs** at just `P_world = 3×`). |

---

## 2. Stage B Review Cautions Addressed

1. **Caution #1 (untested in live sim):** Still respected — this document is a paper study only; no Stage C build starts until Wrysk authorizes a package, and Package C1 will test unit unification on a fork of a grown save first.
2. **Caution #2 (hardcoded 10% predator TE):** Fixed in `crates/cubarium-webmodel/src/lint.rs` (`derived_trophic_efficiency`) with a new mechanism test (`derived_trophic_efficiency_follows_turnovers_and_digest_n_limit`). Both Stage B (`stage-b-lint-2026-12-02/comparison.txt`) and the 12-minute tables now report exact derived `TE%` directly from `laws::digest`.
3. **Caution #3 (`P_world` ≠ Wrysk's "10–20× nature" leaning):** Explicitly separated here. `P_world` is strictly a spatial plant-productivity multiplier (Earth NPP per m² per biological year) — and under `P1` (`6×`) or `P3` (`3×`) it is much smaller than `15–20×` anyway.
4. **Caution #4 (colonist starvation & loftstrider dispersal):** Noted explicitly: `0` starvations in the 72 animal-hours `life.csv` runs applies strictly to the **8 wild non-lanternjaw lineages** (`76/225` colonies starved in the same runs), and loftstrider's `dispersal.group_max = 3` is a recorded role-call choice, not a defect.
5. **Caution #5 (standing turf mass assumption) & baseline fix:** `comparison.txt` and `pacing-comparison.txt` now explicitly print `Baseline (TODAY column): config/desktop/terrarium-wide.toml (512x512)`. On a 12-minute day at `K_metab = 120×`, even at Earth's `0.25 kg/m²` standing turf, frondgrazer patch-search time drops from `44–106%` down to a comfortable **`13.9%`** (`tot = 24.5%`).

---

## 3. Restated 12-Minute Day Blueprint Sheet (Three Candidates vs. Today)

All three 12-minute-day candidates run `1 org = 1 kg dry`, `512×512 @ 0.125 m` (`0.41 ha`), `day_length = 12.0 min` (`8.0m` sun / `4.0m` night, `K_day = 120×`), animal metabolism on `K_metab = 120×`, and Core maintenance dry cycle at `7 d = 84 min` wet / `2.5 d = 30 min` dry (illustrative inside Wrysk's 5–10 day, 60–120 min leaning). Full per-species tables are in `design/7_Research/pacing-12m-lint-2026-12-02/`.

### 3.1 Architecture & Water Comparison

| Knob / Derived Property | TODAY (`terrarium-wide.toml`) | **P2: Pure Unified `120×`** | **P1: Balanced `360×`** | **P3: Fast Sitting `720×`** |
|---|---|---|---|---|
| **Day clock (`K_day`)** | `120 min` (`12×`) | **`12 min` (`120×`)** | **`12 min` (`120×`)** | **`12 min` (`120×`)** |
| **Sun / Night length** | `80.4 m` / `39.6 m` | **`8.0 m` / `4.0 m`** | **`8.0 m` / `4.0 m`** | **`8.0 m` / `4.0 m`** |
| **Animal metabolism (`K_metab`)** | `12–30×` | **`120×`** (unified w/ day) | **`120×`** (unified w/ day) | **`120×`** (unified w/ day) |
| **Life-history / plant year (`K_life`)** | `876×` (`10 h` yr) | `120×` (`73.0 h` yr) | **`360×` (`24.3 h` yr)** | **`720×` (`12.2 h` yr)** |
| **Plant night factor (`K_day / K_life`)** | `0.050` | **`1.000`** (no hack!) | **`0.333`** | **`0.167`** |
| **Water flux vs. `TURF-FIX` (per real s)** | `1.0×` (`24 mm/sim-h` tr) | `1.0×` (`4.8 mm / 12m-d`) | **`2.0×` (`9.6 mm / 12m-d`)** | **`2.5×` (`12.0 mm / 12m-d`)** |
| **Bare / shaded turf root drain** | `162 m` / `242 m` | `162 m` / `242 m` | **`81 m` / `121 m`** | **`65 m` / `97 m`** |
| **Explicit `P_world` (for W5 density)** | hidden (`~5,000×` turf) | `20.0×` Earth | **`6.0×` Earth** | **`3.0×` Earth** |
| **Derived Frondgrazer `TE` (`laws::digest`)** | `24.6%` (low turnovers) | **`2.1%`** (real endotherm) | **`6.0%`** | **`10.4%`** |
| **4-Veilhound pack kill cadence** | `1` FG / `6.7 h` | **`1` FG / `73 min` (`6.1 d`)** | **`1` FG / `73 min` (`6.1 d`)** | **`1` FG / `73 min` (`6.1 d`)** |
| **Mammal lifetime turnovers** | `0.7–1.6×` | `32.8–61.2×` | **`10.9–20.4×`** | **`5.5–10.2×`** |

### 3.2 Player-Visible Metrics Across All 10 Lineages (`eco_lint pacing`)

Columns: `fst_m` = walking fasting window (real min); `tot%` = biting + 1× patch-search share of awake time; `biteX` = multiplier vs. today's `bite_per_body_s`; `lf_h` = median lifespan (real hours); `c20` = 512² nominal-cover adult capacity at 20% take (`cap@100%` shown in parens for veilhound).

| Lineage | TODAY `fst_m` / `tot%` / `lf_h` | `biteX` (all 12m) | **P2 (`120×`, `P=20×`)** `fst_m` / `tot%` / `lf_h` / `c20` | **P1 (`360×`, `P=6×`)** `fst_m` / `tot%` / `lf_h` / `c20` | **P3 (`720×`, `P=3×`)** `fst_m` / `tot%` / `lf_h` / `c20` |
|---|---|---:|---|---|---|
| `bellwing` | `400 m` / `5.9%` / `12 h` | `3.1×` | `23 m` / `10.3%` / `18 h` / `824` | `23 m` / `10.3%` / `6 h` / `742` | `23 m` / `10.3%` / `3 h` / `742` |
| `ripple-snail` | `2100 m` / `10.5%` / `24 h` | `7.8×` | `173 m` / `10.6%` / `110 h` / `1.1k` | `173 m` / `10.8%` / `36 h` / `1.0k` | `173 m` / `10.9%` / `18 h` / `1.0k` |
| `littershredder` | `1400 m` / `10.3%` / `24 h` | `2.5×` | `231 m` / `15.6%` / `110 h` / `927` | `231 m` / `15.6%` / `36 h` / `2.8k` | `231 m` / `15.6%` / `18 h` / `5.6k` |
| `capgnawer` | `1400 m` / `10.4%` / `24 h` | `3.5×` | `260 m` / `12.3%` / `110 h` / `35` | `260 m` / `12.3%` / `36 h` / `31` | `260 m` / `12.3%` / `18 h` / `31` |
| `seedporter` | `525 m` / `11.4%` / `32 h` | `5.4×` | `43 m` / `12.9%` / `219 h` / `46` | `43 m` / `13.0%` / `73 h` / `41` | `43 m` / `13.0%` / `36 h` / `41` |
| `lanternjaw` | `686 m` / `8.2%` / `24 h` | `1.0–2.8×` | `385 m` / `10.4%` / `146 h` / `7.1` | `385 m` / `7.6%` / `49 h` / `15` | `385 m` / `4.6%` / `24 h` / `25` |
| `frondgrazer` | `700 m` / `11.7%` / `24 h` | `4.0×` | `72 m` / `24.5%` / `219 h` / `50` | `72 m` / `24.5%` / `73 h` / `45` | `72 m` / `24.5%` / `36 h` / `45` |
| `veilhound` | `900 m` / `7.5%` / `24 h` | `2.9×` | `90 m` / `12.3%` / `219 h` / `0.6 (2.8)` | `90 m` / `12.3%` / `73 h` / `1.4 (7.0)` | `90 m` / `12.3%` / `36 h` / `2.5 (12.3)` |
| `loftstrider` | `1050 m` / `19.7%` / `48 h` | `5.7×` | `131 m` / `11.7%` / `438 h` / `23` | `131 m` / `11.7%` / `146 h` / `21` | `131 m` / `11.7%` / `73 h` / `21` |
| `colonist` | `627 m` / `11.1%` / `48 h` | `4.3×` | `70 m` / `10.2%` / `365 h` / `8.3` | `70 m` / `10.2%` / `122 h` / `8.6` | `70 m` / `10.2%` / `61 h` / `10.0` |

*World 5 lush-turf note:* Nominal cover assumes `1,003 m²` turf (`35%` of land); World 5's actual `1,720 m²` turf (`1.7×` nominal) scales `frondgrazer` to **`~77` adults** and `veilhound` `cap@50%` prey capture to **`~5.1` (P1)** and **`~8.9` (P3)** — right on 1–2 full packs!

---

## 4. Milestone Scenario Timing Matrix (Today vs. 12-Minute Day)

All times below are **real minutes at 1× speed** derived directly by `eco_lint pacing` (`compute_scenario_timings` in `blueprint.rs`; divide by 3 for `3×` fast-forward). Core dry cycle illustrated at **every 7 days (`84 min`), lasting 2.5 days (`30 min`)**.

| Scenario | Metric | TODAY (`2h` day, `10h` dry) | **P2 (`12m`, `120×`)** | **P1 (`12m`, `360×`)** | **P3 (`12m`, `720×`)** | Read / Fit to 60–90 min Sitting |
|---|---|---|---|---|---|---|
| **#6. First dry season unprepared** | First visible sign | `660 m` (`11.0 h`) | `99 m` (`33 m` @ 3×) | **`99 m`** (`33 m` @ 3×) | **`99 m`** (`33 m` @ 3×) | Dry onset at `84 m`; turf yellows & water drops inside 1st sitting. |
| *(Core baseline gate)* | Serious consequence | `762 m` (`12.7 h`) | `184 m` (`3.1 h`) | `165 m` (`2.7 h`) | **`149 m`** (`50 m` @ 3×) | Unirrigated bare turf cures (`65 m`), colonists fast `70 m` if stores empty. |
| **#1. Felling too many trees** | First visible sign | `24 m` (litter only) | `22 m` | **`22 m`** (`1.8 d`) | **`22 m`** (`1.8 d`) | Seedporters feel food drop (`22 m`); litter decays (`60 m` in P3). |
| *(Wrysk's anchor)* | Serious consequence | `525 m` (`8.7 h`) | `162 m` (`2.7 h`) | **`81 m`** (`6.8 d`) | **`65 m`** (`5.4 d`) | Exposed ground dries `33%` faster than shade (`65 m` vs `97 m`), seedporters starve (`43 m`), grove takes **`~2.6 h`** to regrow! |
| **#3. Killing off Veilhounds** | First visible sign | `355 m` (`5.9 h`) | `2,409 m` (`40 h`) | `803 m` (`13.4 h`) | **`402 m` (`6.7 h`)** (`2.2 h` @ 3×) | Frondgrazer herd visibly booms (`1.5×` expansion). |
| *(Predator release)* | Serious consequence | **NEVER** (`cap > 30k`) | `121.7 h` (too slow) | `41.4 h` | **`21.3 h`** (`~7 h` @ 3×) | Overgrazes turf to cap & crashes over `72 m` fast. *(See §4.1 note to tighten #3 further!)* |
| **#2. Hunting out the grazers** | First visible sign | `450 m` (`7.5 h`) | **`45 m`** (`3.8 d`) | **`45 m`** (`3.8 d`) | **`45 m`** (`3.8 d`) | Veilhounds hit emergency hunger & miss their `73 m` hunt cycle. |
| *(Prey depletion)* | Serious consequence | `1,080 m` (`18.0 h`) | **`108 m` (`1.8 h`)** | **`108 m` (`1.8 h`)** | **`108 m` (`1.8 h`)** | Pack starves / disperses / pressures colony within **one sitting** (`36 m` @ 3×)! |
| **Future: Agriculture crops** | Fast crop (`30d` bio) | `49 m` (`0.4 d`) | `360 m` (`30 d`) | `120 m` (`10 d`) | **`60 m` (`5.0 d`)** | **P3** harvests 1 fast crop *before* the `84 m` first dry season! |
| *(Wrysk's 2026-12-02 leaning)* | Main crop (`90d` bio) | `148 m` (`1.2 d`) | `1,080 m` (`90 d`) | `360 m` (`30 d`) | **`180 m` (`15 d`)** | Main crop must survive the first dry season (irrigation / drought resistance) to harvest on Cycle 2! |

### 4.1 What the Sim Can Produce Today vs. What Is Missing (by Scenario)

- **Scenario #6 (First dry season unprepared):** Core maintenance dry season, soil drying, turf curing, and colonist starvation are **already in the sim**. Missing for a 12-min day: decoupling `dry_season_every_days` (Core maintenance cycle, ~7 d) from biological year rates, and scaling water per real second (`~2.0–2.5× TURF-FIX`) rather than per game-day.
- **Scenario #1 (Felling too many trees):** Canopy shade, litterfall, glowcaps, seedporter roosts/fruit, and VPD moisture curing are **already in the sim**. Missing: direct shade-to-VPD microclimate coupling (currently VPD is global weather RH/T — adding a local shade cut on `transpiration_scale` makes clear-cut ground dry visibly faster than shaded woodland even *before* the dry season!) and reachable seedporter reserves (`43 min` vs. today's `525 min`).
- **Scenario #3 (Killing off Veilhounds):** Top-down predation is **already proven** (`96` frondgrazer kills across 3 runs). Missing: unified `1 kg dry` units (so grazers actually dent turf instead of facing a `30,000`-grazer surplus) and reachable reserves (`72 min` vs. `700 min`).
  - *Pacing note on #3:* Even under `P3 (720×)`, frondgrazers take `6.7 h` at 1× (`2.2 h` at 3×) for first visible boom and `21 h` (`7 h` at 3×) to peak & crash, because `frondgrazer` has a single calf per `6.1 h` cycle (`0.5` bio-yr). If Wrysk wants Scenario #3 to peak within 2–3 hours at 1× (1–2 sittings), frondgrazer litters of 1–2 calves or slightly faster `K_life` (`~900–1,000×`) brings first sign to `~3–4 h` (`~1 h` at 3×) while keeping `K_metab = 120×` unchanged!
- **Scenario #2 (Hunting out the grazers):** Veilhound hunting, pack dynamics, and colonist targeting (`prey[Colonist] = true`) are **already in the sim**. Missing: shrinking Veilhound fasting from `18 h` (`900 min` walking) down to `~90–108 min` (`K_metab = 120×`), so prey loss triggers hunger in `45 min` and starvation/colony pressure within `~1.8 h`.
- **Secondary scenarios (#4 Water over-extraction, #5 Fruit/glowcap stripping) & Future Agriculture:**
  - **#4:** Works automatically alongside #6 once colony water extraction exists; shore glassfilm and ripple-snails (`173 min` fasting) react within 1–2 cycles.
  - **#5:** Seedporter decline now shows in `43–86 min` (vs. `9 h` today), while plant recruitment decline remains an authentic multi-sitting consequence.
  - **Future Agriculture / Domesticated Grazers / Pests / Invasives (not built; leaning recorded):** Under **`P3`**, fast crops (`60 m = 5 d`) and main crops (`180 m = 15 d`) align directly with the `84 m` wet / `30 m` dry cycle; wild frondgrazers, seedporters, capgnawers, and bellwing larvae immediately act as *proto-pests* once `1 kg dry` units make their grazing visibly strip unprotected plots; and an introduced invasive species with no local predator will mirror Scenario #3 (boom → strip → crash) naturally through *Balance through roles*.

---

## 5. Recommended Reading & Next Questions for Wrysk (One at a Time)

Between the three 12-minute-day candidates:
- **`P2 (Pure 120×)`** is too slow for a colony game (crops take `6–18 h`, lifespans `9–18` real days, derived `TE = 2.1%` can't feed a 4-Veilhound pack on `0.41 ha`).
- **`P1 (120× metab / 360× life, 2.0× water, P=6×)`** gives strong biological turnovers (`11–20×` mammals), 1 full Veilhound pack (`TE = 6.0%`), and great Scenario #1/#2/#6 pacing — slightly slow for crops (`2–6 h`) and Scenario #3 (`13 h` first sign).
- **`P3 (120× metab / 720× life, 2.5× water, P=3×)`** hits **every** single-sitting milestone at once: `3–36 h` lifespans, `60 m` fast crops / `180 m` dry-season-spanning crops, `22–65 m` deforestation cascade, `45–108 m` Veilhound starvation, `1–2` full Veilhound packs (`TE = 10.4%`), `2.5–5.7×` bite rates, and `~1` pack hunt every `73 min` — at the modest cost of `5.5–10.2×` mammal turnovers (`1–1.4×` for short-lived invertebrates).

**Open questions for Wrysk (from Return Handoff §6, ready to take one at a time):**
1. **Dry/wet cadence & fast-forward (Q2 + Q4):** Assuming a **12-minute day**, how many days should the wet season (`5–10 d` = `60–120 min`) and dry season (`2–3 d` = `24–36 min`) last after the first — and do you plan to have a **3× fast-forward** speed (which turns a `6.7 h` Scenario #3 boom into `~2.2 h`)?
2. **Biological year vs. Core dry cycle (Q3):** Confirm separating the **Core maintenance dry cycle** (every ~7 twelve-minute days = `84 min`) from the **biological year** (`P1: 24 h` vs. `P3: 12 h`)?
3. **Then downstream (Q5 + Q6):** Pick between **`P1` (`360×` life, `24 h` bio-yr)** and **`P3` (`720×` life, `12 h` bio-yr)** — after which Stage C Package 1 (Units `1 kg dry` + `P_world` + save converter decision) can be scoped cleanly.
