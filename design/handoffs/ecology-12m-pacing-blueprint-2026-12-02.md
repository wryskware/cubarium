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
- Working leanings recorded in `design/ecology-balance.md`, "Clocks and pace", and `design/colony.md`, "Food and cooking" (2026-12-02: 12-min day leaning, first dry season 5–10 days = 60–120 min with progressive longer dry / shorter wet seasons, bio-year < 12 h visible in a few sessions, 2×/3× speed planned, 4-scenario test set, agriculture/domesticated grazers/pests/invasives leaning)
- Full `eco_lint pacing` outputs: `design/7_Research/pacing-12m-lint-2026-12-02/` (`pacing-comparison.txt`, `p2-pure-120x.txt`, `p1-balanced-360x.txt`, `p3-fast-sitting-720x.txt`, `p4-bio-year-8h.txt`, `p5-bio-year-6h.txt`)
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

## 3. Restated 12-Minute Day Blueprint Sheet (Five Candidates vs. Today)

All five 12-minute-day candidates run `1 org = 1 kg dry`, `512×512 @ 0.125 m` (`0.41 ha`), `day_length = 12.0 min` (`8.0m` sun / `4.0m` night, `K_day = 120×`), and a **progressive Core maintenance dry/wet cycle** separate from the biological year (e.g., Cycle 1: `7 d = 84 m` wet / `2.5 d = 30 m` dry → Mid cycles: `5 d` wet / `3.5 d = 42 m` dry → Late cycles: `4 d` wet / `5.5 d = 66 m` dry). Full per-species tables are in `design/7_Research/pacing-12m-lint-2026-12-02/`.

### 3.1 Architecture & Water Comparison

| Knob / Derived Property | TODAY (`2h` day) | **P2: Pure `120×`** | **P1: `24h` yr** | **P3: `12h` yr** | **P4: `8h` yr** | **P5: `6h` yr** |
|---|---|---|---|---|---|---|
| **Day clock (`K_day`)** | `120 m` (`12×`) | `12 m` (`120×`) | `12 m` (`120×`) | `12 m` (`120×`) | **`12 m` (`120×`)** | **`12 m` (`120×`)** |
| **Animal metabolism (`K_metab`)** | `12–30×` | `120×` | `120×` | `120×` | **`180×`** (`1.5×` day) | **`180×`** (`1.5×` day) |
| **Bio-year (`K_life`)** | `10 h` (`876×`) | `73.0 h` (`120×`) | `24.3 h` (`360×`) | `12.2 h` (`720×`) | **`8.0 h` (`1,095×`, `40d`)** | **`6.0 h` (`1,460×`, `30d`)** |
| **Plant night factor (`K_day/K_life`)** | `0.050` | `1.000` | `0.333` | `0.167` | **`0.110`** | **`0.082`** |
| **Water flux vs. `TURF-FIX` (per s)** | `1.0×` | `1.0×` | `2.0×` | `2.5×` | **`2.5×`** (`12 mm/12m-d`) | **`2.5×`** (`12 mm/12m-d`) |
| **Bare / shaded turf root drain** | `162 m` / `242 m` | `162 m` / `242 m` | `81 m` / `121 m` | `65 m` / `97 m` | **`65 m` / `97 m`** | **`65 m` / `97 m`** |
| **Explicit `P_world` (W5 density)** | hidden | `20.0×` Earth | `6.0×` Earth | `3.0×` Earth | **`3.0×` Earth** | **`2.3×` Earth** |
| **Derived Frondgrazer `TE`** | `24.6%` | `2.1%` | `6.0%` | `10.4%` | **`10.5%`** | **`12.9%`** |
| **4-Veilhound pack kill cadence** | `1` / `6.7 h` | `1` / `73 m` | `1` / `73 m` | `1` / `73 m` | **`1` / `48 m` (`4.0 d`)** | **`1` / `48 m` (`4.0 d`)** |
| **Mammal lifetime turnovers** | `0.7–1.6×` | `32.8–61.2×` | `10.9–20.4×` | `5.5–10.2×` | **`5.8–10.8×`** | **`4.3–8.1×`** |

### 3.2 Player-Visible Metrics Across All 10 Lineages (`eco_lint pacing`)

Columns: `fst_m` = walking fasting window (real min); `tot%` = biting + 1× patch-search share of awake time; `lf_h` = median lifespan (real hours); `c20` = 512² nominal-cover adult capacity at 20% take (`cap@100%` shown in parens for veilhound). (`P2` omitted from this narrow table; see `pacing-comparison.txt`.)

| Lineage | TODAY `fst_m`/`tot%`/`lf_h` | **P1 (`24h` yr, `P=6`)** | **P3 (`12h` yr, `P=3`)** | **P4 (`8h` yr, `180×`, `P=3`)** | **P5 (`6h` yr, `180×`, `P=2.3`)** |
|---|---|---|---|---|---|
| `bellwing` | `400m` / `5.9%` / `12h` | `23m` / `10.3%` / `6h` / `742` | `23m` / `10.3%` / `3h` / `742` | **`15m`** / `10.0%` / `2h` / `738` | `15m` / `10.0%` / `1.5h` / `754` |
| `ripple-snail` | `2100m` / `10.5%` / `24h` | `173m` / `10.8%` / `36h` / `1.0k` | `173m` / `10.9%` / `18h` / `1.0k` | **`110m`** / `10.9%` / `12h` / `1.0k` | `110m` / `11.0%` / `9h` / `1.0k` |
| `littershredder` | `1400m` / `10.3%` / `24h` | `231m` / `15.6%` / `36h` / `2.8k` | `231m` / `15.6%` / `18h` / `5.6k` | **`147m`** / `15.2%` / `12h` / `5.6k` | `147m` / `15.2%` / `9h` / `7.4k` |
| `capgnawer` | `1400m` / `10.4%` / `24h` | `260m` / `12.3%` / `36h` / `31` | `260m` / `12.3%` / `18h` / `31` | **`166m`** / `13.0%` / `12h` / `31` | `166m` / `13.0%` / `9h` / `32` |
| `seedporter` | `525m` / `11.4%` / `32h` | `43m` / `13.0%` / `73h` / `41` | `43m` / `13.0%` / `36h` / `41` | **`27m`** / `12.3%` / `24h` / `41` | `27m` / `12.3%` / `18h` / `42` |
| `lanternjaw` | `686m` / `8.2%` / `24h` | `385m` / `7.6%` / `49h` / `15` | `385m` / `4.6%` / `24h` / `25` | **`245m`** / `5.3%` / `16h` / `25` | `245m` / `4.5%` / `12h` / `30` |
| `frondgrazer` | `700m` / `11.7%` / `24h` | `72m` / `24.5%` / `73h` / `45` | `72m` / `24.5%` / `36h` / `45` | **`45m`** / `31.2%` / **`24h`** / `45` | `45m` / `31.2%` / `18h` / `46` |
| `veilhound` | `900m` / `7.5%` / `24h` | `90m` / `12.3%` / `73h` / `1.4(7.0)` | `90m` / `12.3%` / `36h` / `2.5(12.3)` | **`56m`** / `13.7%` / **`24h`** / `2.5(12.3)` | `56m` / `13.7%` / `18h` / `3.1(15.5)` |
| `loftstrider` | `1050m` / `19.7%` / `48h` | `131m` / `11.7%` / `146h` / `21` | `131m` / `11.7%` / `73h` / `21` | **`82m`** / `11.7%` / **`48h`** / `21` | `82m` / `11.7%` / `36h` / `21` |
| `colonist` | `627m` / `11.1%` / `48h` | `70m` / `10.2%` / `122h` / `8.6` | `70m` / `10.2%` / `61h` / `10.0` | **`43m`** / `9.9%` / `40h` / `10.0` | `43m` / `9.9%` / `30h` / `11.0` |

*Bite scaling:* `P1`/`P3` need `2.5–5.7×` today's `bite_per_body_s` (`ripple-snail` `7.8×`); `P4`/`P5` need `3.9–9.1×` (`ripple-snail` `12.2×`).
*World 5 lush-turf note:* Nominal cover assumes `1,003 m²` turf (`35%` of land); World 5's actual `1,720 m²` turf (`1.7×` nominal) scales `frondgrazer` to **`~77` adults** and `veilhound` `cap@50%` prey capture to **`~5.1` (P1)**, **`~8.9` (P3/P4)**, and **`~11.2` (P5)** — right on 1–2 full packs!

---

## 4. Milestone Scenario Timing Matrix (Today vs. 12-Minute Day, `1× / 3×`)

All times below are **real minutes (`1× / 3×` fast-forward)** derived directly by `eco_lint pacing` (`compute_scenario_timings` in `blueprint.rs`). Cycle 1 Core dry cycle illustrated at **`7 d = 84 m` wet, `2.5 d = 30 m` dry** (progressively escalating in later cycles to shorter wet / `4–6 d = 48–72 m` dry).

| Scenario | Metric | TODAY (`2h` day) | **P1 (`24h` yr)** | **P3 (`12h` yr)** | **P4 (`8h` yr, `180×`)** | **P5 (`6h` yr, `180×`)** |
|---|---|---|---|---|---|---|
| **#6. First dry season unprepared** | First sign | `660m / 220m` | `99m / 33m` | `99m / 33m` | **`99m / 33m`** | **`99m / 33m`** |
| *(Core baseline gate)* | Consequence | `762m / 254m` | `165m / 55m` | `149m / 50m` | **`149m / 50m`** | **`149m / 50m`** |
| **#1. Felling too many trees** | First sign | `24m / 8m` | `22m / 7m` | `22m / 7m` | **`13m / 4m`** | **`13m / 4m`** |
| *(Wrysk's anchor)* | Consequence | `525m / 175m` | `81m / 27m` | `65m / 22m` | **`65m / 22m`** (`1.7h` regrow) | **`65m / 22m`** (`1.6h` regrow) |
| **#3. Killing off Veilhounds** | First sign | `355m / 118m` | `803m / 268m` | `402m / 134m` | **`265m / 88m`** | **`198m / 66m`** |
| *(Predator release)* | Consequence | **NEVER** | `41.4h / 13.8h` | `21.3h / 7.1h` | **`14.0h / 4.7h`** | **`10.7h / 3.5h`** |
| **#2. Hunting out the grazers** | First sign | `450m / 150m` | `45m / 15m` | `45m / 15m` | **`28m / 9m`** | **`28m / 9m`** |
| *(Prey depletion)* | Consequence | `1080m / 360m` | `108m / 36m` | `108m / 36m` | **`67m / 22m`** | **`67m / 22m`** |
| **Future: Agriculture crops** | Fast (`30d` bio) | `49m / 16m` | `120m / 40m` | `60m / 20m` | **`39m / 13m`** (`3.3 d`) | **`30m / 10m`** (`2.5 d`) |
| *(Wrysk's 2026-12-02 leaning)* | Main (`90d` bio) | `148m / 49m` | `360m / 120m` | `180m / 60m` | **`118m / 39m`** (`9.9 d`) | **`89m / 30m`** (`7.4 d`) |

### 4.0 How Escalating Dry/Wet Cycles Interact with `P4` (`8 h` Bio-Year)

| Progression stage | Example wet → dry schedule | What breaks if the colony doesn't adapt (`P4` numbers) |
|---|---|---|
| **Cycle 1 (first gate)** | `7 d (84 m)` wet → `2 d (24 m)` dry | Fast crops (`39 m`) yield 1–2 harvests before drought; shaded woodland stays green (`97 m` drain); **clear-cut bare ground & unirrigated plots show early stress**; basic food stores survive easily. |
| **Mid cycles (Cycles 2–4)** | `5–6 d (60–72 m)` wet → `3.5–4 d (42–48 m)` dry | Dry spell exceeds **seedporter (`27 m`)**, **colonist (`43 m`)**, and **frondgrazer (`45 m`)** walking fasts if food runs out; unirrigated main crops (`118 m`) wilt unless watered; bare felled slopes approach full curing (`65 m`). |
| **Late cycles (Cycle 5+)** | `4 d (48 m)` wet → `5–6 d (60–72 m)` dry | Dry spell exceeds **bare turf curing (`65 m`)** and **Veilhound fasting (`56 m`)**, approaching **shaded turf curing (`97 m`)** — requiring real reservoirs, irrigated agriculture, stored fodder for domesticated grazers, and underground wood/fungal buffers. |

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

## 5. Recommended Reading & Readiness for Stage C

Between the five 12-minute-day candidates:
- **`P2 (Pure 120×, 73 h yr)`** and **`P1 (360×, 24 h yr)`** are too slow for your goal of seeing annual events (like a Veilhound litter) within a few sittings.
- **`P4 (12 m day, 180× metab / 1,095× life = 8.0 h bio-year, 2.5× water, P_world = 3.0×)` is the cleanest all-round target:**
  - Annual events (Veilhound litter) land every **`8 h`** (`2.7 h` @ 3×); lifespans (`frondgrazer/veilhound 24 h`, `loftstrider 48 h`) match today's familiar scale.
  - All four core scenarios play out cleanly: **#6** (`99–149 m` / `33–50 m` @ 3×), **#1** (`13–65 m` / `4–22 m` @ 3×, grove regrows `1.7 h`), **#2** (`28–67 m` / `9–22 m` @ 3×), **#3** (`4.4–14 h` / `88 m–4.7 h` @ 3×).
  - Future crops fit the progressive drought curve (`39 m = 3.3 d` fast crop harvests before drought; `118 m = 9.9 d` main crop spans Cycle 1 drought).
  - Derived Frondgrazer `TE = 10.5%` cleanly sustains **1–2 full Veilhound packs** (`~1` kill every `48 m` = `4` days), mammal turnovers sit at `5.8–10.8×`, and 1× foraging + search stays `10–31%`.
- **`P5 (6.0 h bio-year, 180× metab, P_world = 2.3×)`** pulls Veilhound litters to `6 h` (`2 h` @ 3×) and Scenario #3 first sign to `3.3 h` (`66 m` @ 3×), at the cost of lower mammal turnovers (`4.3–8.1×`) and `bellwing` juvenile growth nudging `35.6%` of its `1.5 h` lifespan.

**Ready for Fable review & Stage C authorization when Wrysk is ready:**
1. Confirm **`P4` (`8 h` bio-year)** vs. **`P5` (`6 h` bio-year)** (or a tweak to `K_metab = 120×` vs. `180×`).
2. Confirm Fable's recommended Stage C build order: **Package C1 (Units `1 kg dry` + explicit `P_world` + save converter)** proved on a fork of a grown save before touching clocks (**C2**), reserves (**C3**), and preset fossil cleanup (**C4**).
