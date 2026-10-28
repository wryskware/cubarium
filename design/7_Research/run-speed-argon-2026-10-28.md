---
design_status: exploration
last_reviewed: 2026-10-28
---

# RUN-SPEED (Argon): Cutting Ecology Iteration from 8–24 Hours to Minutes

## 0. Empirical Audit: Where 8–24 Hours of Compute Actually Go

Recent `terrarium-wide` (640×128×96 at 0.125 m; 7.86M voxels, 80×16 m footprint) runs expose why a single A/B iteration currently costs **48–192 sim-hours (144–576 thread-hours) and 9–20 wall-hours**:

| Study (`runs/...`) | Question & clock window of interest | What was actually run | Compute & wall cost | Why it took so long / what went wrong |
|---|---|---|---|---|
| `vh-stay-2026-10-26` | Do Veilhound pups born at `m220` stay when maturing at `m580–1380`? | `m0→m1440` (24 h) × 2 arms × 4 seeds (`early_read = false`) | 192 sim-h (576 thread-h), ~18 wall-h | First 580 sim-min (~9.7 h) were **byte-identical** between arms (`spec-wide.toml:9`). |
| `vh-feed-2026-10-26` | Does `share_meal` refill adult reserve after `m220` litter for `m720–810` conception? | `m0→m1000` (16.7 h) × 2 arms × 4 seeds | 133 sim-h (400 thread-h), ~14 wall-h | Paid 220–720 sim-min of pre-litter founding/burn-in on every seed and arm. |
| `young-growth-2-2026-10-27` | Does sublinear assimilation (`e = 0.75`) speed juvenile snail/capgnawer growth? | `m0→m720` (12 h) × 2 arms × 2 seeds on EC2 `c7a.4xlarge` | 48 sim-h (144 thread-h), ~9.5 wall-h | Config edit accidentally changed 22 keys across all 10 lineages (`reading.txt:15`); 4 EC2 spot resumes broke `life.csv` (`reading.txt:5`); recruitment still failed due to foraging `f`, which `young_food_probe` measured in **2 sim-min** (`runs/young-food-2026-10-27/probe-fix-wait.txt:9`). |
| `film-budget-2026-10-27` | Does wet-rock glassfilm (`K=0.05`, `r=6/d`) feed ashore snails without crashing light? | `m0→m720` (12 h) × 2 arms × 2 seeds | 48 sim-h (144 thread-h), ~9.2 wall-h | Seed 1 froze a loftstrider (`m126`) and Veilhound (`m269`), caught **only** because spot resumes reopened the 3-min liveness window (`lab/summary.txt:4`); food-web chaos diverged vaulttrees −21% and shredders −33% (`reading.txt:64`). |
| `ls-nurse-2026-10-26` | Can a loftstrider calf born at `m720` nurse and survive `m720→m900`? | Branched from `eco-health` `m703` ckpt for **180 sim-min** (`m703→m883`) | 12 sim-h (36 thread-h), **~2.2 wall-h** | **5× shorter** because `ls_nurse.py` bypassed `ab.py` to fork from a warm `m703` checkpoint (`config/lab/specs/ls-nurse.toml:1-22`). |

### Per-tick and founding cost breakdown (`terrarium-wide`, 3 threads, `overlap=1`, `split=3:3`)

From `runs/film-budget-2026-10-27/lab/continuation/main/s2/err.log` and `reading.txt:38`:
- **Founding (`t=0`)**: **15.8–18.5 s wall time** (`terrain=8.0s`, `settle=2.0s`, `placing=7.4s`, `reach=1.4s`). Founding is negligible (<0.05% of a 12 h run).
- **Tick speed**: **24–28 ms/tick** at `m1–m20` (~2.0× real time), climbing to **40–56 ms/tick** at `m180–m720` (**mean 44.3 ms/tick**, `1.13×` real time) as flora stands (2,700→20,600 glowcaps) and fauna bodies (138→240+) accumulate.
- **Late-run phase split (`m360–m720`, ~48 ms/tick)**:
  - **Bio leg (critical path, ~44–48 ms)**: `fauna = 26.2–35.2 ms` (`sense = 14.9–21.3 ms`, `act + maint = 11–14 ms`), `flora = 13.3–18.0 ms` (`drink = 6.2–7.9 ms`, `cover = 1.6–1.9 ms`, `light = 0.5–1.0 ms`), `settle = 1.1 ms`, `vitals = 0.19–0.26 ms`.
  - **Water leg (overlapped on 3 threads, ~13–35 ms)**: `exchange = 8.6–17.9 ms`, `read_copy = 1.4–3.7 ms`, `infil = 0.5 ms`.
- **On `512²` (12 threads, `design/7_Research/sim-cost-2026-10-27.md`)**: Daytime tick is **73–75 ms** (`0.65×`), night **58 ms** (`0.86×`), dominated by `fauna = 48 ms` (`act = 21 ms`, `sense = 19 ms`) and daytime `flora = 25 ms` (serial `propagate = 16 ms` in `crates/cubarium-voxel-flora/src/seeds.rs:1036`).

**Core insight**: We do not pay 8–24 hours because founding is slow or because every question needs 864,000 ticks. We pay 8–24 hours because **(1)** `ab.py` forces `t=0` cold starts on synchronous age-0 founder cohorts whose first litters (`m220`), calves (`m720`), and maturation (`m580–1380`) happen hours later; **(2)** `main` is re-simulated from scratch on every job; **(3)** `staged.rs` turns off liveness checks after `m3`; and **(4)** whole-ecosystem 12 h runs are used to answer local mechanism questions that checkpoint probes answer in 2 minutes.

---

## 1. Fewer or Shorter Full Runs

### 1.1 Warm Checkpoint Bank + Cached `main` Baseline in `ab` / `labd`

Today, `scripts/studies/ab.py:22-24` hardcodes: *"Each continuation loads only its own new checkpoint; external saved-start libraries are deliberately unsupported."* Meanwhile, `scripts/studies/batch.py:9` and `crates/cubarium/examples/voxel_census.rs:514-540` already support `load=PATH` with `set=key=val` overrides (`saved::apply_overrides` in `crates/cubarium-voxel-sim/src/saved.rs`), and `ls-nurse` (`config/lab/specs/ls-nurse.toml`) and `glowcap-3` (`runs/glowcap-3-2026-10-27/spec2-base.json`) proved that branching from warm checkpoints works cleanly.

Furthermore, on October 26–27, `young-growth`, `young-growth-2`, `film-budget`, `bw-outbreak`, `bw-crowns`, and `lj-quest` each paid 24–48 sim-hours to re-run `main` on `terrarium-wide` seeds 1–2.

**Design**:
1. **Standard Checkpoint Bank**: Maintain a content-addressed bank of canonical `main` trajectories on `terrarium-wide` seeds 1–8 (`runs/bank/<main_rules_sha256>/<config_sha256>/s{1..8}/ckpt/m{0060,0180,0360,0540,0700,0960}` + `census.csv` + `vitals.csv` + `life.csv`), analogous to `crates/cubarium-voxel-sim/src/grown.rs:42-95`.
2. **Fork-at-Clock-Window (`start_min`)**: Extend `scripts/lab/labkit/kinds/ab.py` and `scripts/studies/ab.py` with `start_min = 180 | 540 | 700` (loading the bank checkpoint at `start_min` and running `horizon_min` forward).
3. **Zero-Cost Baseline Reuse**: When `main` binary + base config match the bank key and the candidate only changes post-`start_min` rules/rates (`set=...` or code that does not alter checkpoint format), `ab.py` symlinks/slices the cached `main` arm and runs **only the `new` arm**.

- **Arithmetic / Factor**: Cutting `m0→m720`/`m1440` down to a `120–180 min` window around the biological event (`m180→m360` post-boom grazing, `m540→m720` pup maturation, `m700→m880` calf nursing / second litter) reduces ticks by **4–8×**. Reusing the cached `main` arm cuts task count by **2×** (from 2 arms to 1). Combined: **8–16× reduction in compute** and **4–8× reduction in wall time** (e.g., `vh-stay` drops from 192 sim-h / 18 wall-h to 12 sim-h / 1.5 wall-h on 4 slots).
- **Preserves vs Misses**: Preserves full 3D voxel geometry, water, multi-species competition, and spatial pathing during the active window. *Misses*: cumulative shifts in habitat/flora structure prior to `start_min` if a rule change would have altered early founding (`m0–start_min`), and shows a 5–15 min transient after `set=` rate changes (`batch.py:10`).
- **Implementation Cost**: Small (~120 LOC across `scripts/lab/labkit/kinds/ab.py`, `scripts/studies/ab.py`, and a `scripts/lab/bank.py` helper indexing `saved::State` schema hash + binary commit).
- **Validation**: Replay `ls-nurse` (`m703→m883`), `vh-stay` (`m540→m840`), and `film-budget` (`m180→m360`) from banked `m180/m540/m700` checkpoints and verify direction and effect sizes match the existing 12–24 h full runs.

### 1.2 Three-Tier Pre-Flight Gate: Config-Diff Audit, 2-Minute Checkpoint Probes, and `cubarium-webmodel` Screen

Three recent failure modes wasted 10–20 wall-hours each:
1. **Unintended config blast radius**: `young-growth-2` intended to change 4 keys on 2 species but overwrote 22 keys across all 10 lineages (`runs/young-growth-2-2026-10-27/reading.txt:15-31`).
2. **Unsolvable bioenergetic budgets**: Launching 12 h runs for parameter sets whose steady-state intake $f \cdot k \cdot x^e - b \cdot x < 0$ or whose light attenuation starves the understory (`scripts/studies/juv_growth_predict.py`, `crates/cubarium-webmodel/src/fauna/sync.rs`).
3. **Local foraging/stock questions run as 12 h censuses**: `film_budget_probe.rs` (`crates/cubarium-voxel-sim/examples/film_budget_probe.rs:1-85`) and `young_food_probe` (`runs/young-food-2026-10-27/probe-fix-wait.txt:1-45`) answered the exact mechanism questions of `film-budget` and `young-growth-2` in **0 to 2 sim-minutes** across 2–5 banked checkpoints (`m183, m303, m543, m783`), logging 1,080 sense/mouth/intake samples across 90 juvenile bodies in **<15 seconds wall time**.

**Design**:
- **Gate 0 (Instant, <1 s)**: In `scripts/lab/labkit/kinds/ab.py:validate`, diff `config_main` vs `config_new` through the parameter registry (`crates/cubarium-voxel-sim/src/lib.rs`) and print the exact `(species, key, old, new)` table; fail validation if unmentioned species change unless `allow_cross_lineage = true`. Run `crates/cubarium-webmodel` law-sync + open-loop solver (`crates/cubarium-webmodel/tests/it/wmsync_laws.rs`, `webmodel::Web`) on the diff to verify positive juvenile growth margin and trophic equilibrium.
- **Gate 1 (Checkpoint Probe, 15–60 s wall time)**: Generalize `film_budget_probe.rs` and `young_food_probe` into a standard `voxel_probe` binary (`crates/cubarium-voxel-sim/examples/voxel_probe.rs`) that loads 4 banked checkpoints (`m60, m180, m360, m700`), applies `set=` or the candidate binary, steps **120–180 sim seconds (2–3 min)**, and reports per-species `intake/ceiling`, `stomach_fill`, `mouth_stock/K`, `time_budget (feeding/travel/waiting/stuck)`, and flora `net_growth / light_reach`.

- **Arithmetic / Factor**: Screening 5 candidate parameter sets via Gate 0 + Gate 1 takes **<3 minutes wall time** (4 checkpoints × 2 sim-min × 35 ms/tick = 16.8 s per checkpoint on 1 slot; 4 slots in parallel = **~20 s per candidate**) vs 5 × 9 h = 45 wall-hours (**>100× faster screening**, eliminating 70–80% of full runs).
- **Preserves vs Misses**: Gate 1 uses real 3D voxel geometry, real animal mouths, and real plant stands at mature densities. *Misses*: multi-hour population feedbacks (carrying-capacity overshoot, predator numerical response).
- **Implementation Cost**: Small–Medium (~250 LOC: promote `young_food_probe` + `film_budget_probe` into `crates/cubarium-voxel-sim/examples/voxel_probe.rs` and wire config-diff + `cubarium-webmodel` check into `scripts/lab/labkit/kinds/ab.py`).
- **Validation**: Run `voxel_probe` on the `young-growth-2`, `film-budget`, and `shredder-food` candidate configs at `m303` and `m783` and confirm its 2-minute `intake/ceiling` and `film_organic` deltas match the 12-hour `reading.txt` conclusions.

### 1.3 Fix Rolling Segment Liveness (`staged.rs`) + Rate-Based Sequential Stopping (`stops.py`)

**Critical Bug Found in `crates/cubarium-voxel-sim/src/staged.rs:780-802`**:
`Runner::start` opens the engagement `Window` at `minute = 0` (`staged.rs:753`) with `check_min = 3` (`staged.rs:237`). At `minute == self.check_end` (`m3`), line 786 calls `if let Some(window) = self.window.take()` and checks `window.check(sim)` (`engagement.rs:413`). **It never reopens `self.window` for the rest of the run!** Subsequent `segment_min` boundaries (`staged.rs:798`) only call `instant_check`, which checks `saved::driven` and `Residuals`—**not** whether animals are frozen, starving with food in sight, or stuck!
In `film-budget-2026-10-27/lab/summary.txt:4-5`, seed 1's frozen loftstrider (`m126`) and frozen Veilhound (`m269`) were **only** caught because EC2 spot reclaims happened to restart `Runner::start` at `m126` and `m269`, giving a fresh 3-minute `Window`! On an uninterrupted host, a simulation with frozen animals runs blindly for 12–24 hours.

Second, `design/7_Research/census-length-audit-2026-09-29.md:27-68` proved that while terminal headcounts (`alive_end`) have $CV \approx 26\text{--}100\%$ at 12 hours, **per-capita rates and vital means** (`stomach_fill_mean`, juvenile `dx/dt`, `pressed_stuck_*`, `film_organic`, `births/adult-hour`) stabilize within **60–120 sim minutes**. Yet `scripts/lab/labkit/stops.py:80-170` only evaluates terminal population/mortality ratios at the fixed `early` stage (`m60`) and then lets continuation run all the way to `m720`.

**Design**:
1. **Rolling Liveness Window**: In `crates/cubarium-voxel-sim/src/staged.rs:797`, reopen `self.window = Some(Window::open(sim))` for `check_min = 3` at the start of every `segment_min` (every 20 sim-min), aborting within 3 minutes of any freeze (`engaged-stuck`, `foraging-idle`, `pressed_stuck`).
2. **Every-Segment Sequential Stopping in `stops.py`**: Poll `census.csv` + `vitals.csv` at every 20-min segment boundary (`m60, m80, m100, ...`) and stop early when either:
   - *Futility / Regression*: Candidate fails a declared mechanism target (e.g., juvenile `dx/dt` or `stomach_fill_mean` worse than `main` across all paired seeds for 3 consecutive 20-min segments), or
   - *Clear Dominance*: Paired across seeds, the target rate metric exceeds the predicted effect threshold with zero sign flips across $\ge 3$ segments (60+ sim-min) and no secondary stock regression exceeds 15%.

- **Arithmetic / Factor**: Aborting broken/frozen or futile runs at `m60–m140` instead of `m720–m1440` saves **5–10×** on failed iterations; rate-based stopping finishes successful mechanism checks in **2–3 sim-hours instead of 12 sim-hours (4–6× wall-time reduction)**.
- **Preserves vs Misses**: Rolling `Window` catches every behavioral freeze (`engagement.rs:413`) throughout the run. Rate stopping preserves mechanism verification; *cannot see* 10-hour multi-generation extinction cascades (which remain covered by periodic overnight soak runs on `main`).
- **Implementation Cost**: Trivial (~25 LOC in `crates/cubarium-voxel-sim/src/staged.rs:780-805`; ~90 LOC in `scripts/lab/labkit/stops.py` and `scripts/lab/labkit/kinds/ab.py`).
- **Validation**: Run the rolling window against `vh-wayhome-2026-10-27` (`m269_before` vs `m269_after`) and retrospectively replay `stops.py` over the segment logs of the last 10 `runs/*/lab` directories to confirm zero false kills of runs that later succeeded.

### 1.4 Layer-Isolated & Clamped-Stock Micro-Runs (`FrozenWater`, Targeted Scenarios)

In `film-budget-2026-10-27/reading.txt:64`, changing only glassfilm parameters (`flora.film_*`) caused `founders_ripple-snail` to diverge at `m20` (26 vs 21), which cascaded through chaotic RNG/scheduler coupling into **−33% littershredders and −21% vaulttrees at `m720`**. Because all 20 species share PRNG/spatial interactions, a small change in snail grazing scrambles predator-prey encounters across the entire map within 20 minutes, destroying Common Random Numbers (CRN) and requiring many seeds to average out noise.

Meanwhile, targeted reproducers in this repo already run in **minutes**:
- `runs/seed1-stuck-2026-10-27/chain.sh:16-23` verified the `defend.rs` stuck-animal fix by running `0.1` sim-hours (**6 sim minutes**, `<4.5 min` wall time across 4 seeds).
- `runs/vh-wayhome-2026-10-27` verified the `m269` Veilhound homeward path fix in **3 sim minutes** from the `m269` checkpoint.
- `crates/cubarium-voxel-sim/src/lib.rs:429` already implements `ScheduleMode::FrozenWater` (skipping the water solver when hydrology is at steady state).

**Design**:
- Add two isolation flags to `voxel_census` (`crates/cubarium/examples/voxel_census.rs`) for mechanism runs branched from warm checkpoints:
  1. `schedule=frozen_water` (`ScheduleMode::FrozenWater`, `lib.rs:429`): freezes hydrology after the checkpoint's steady-state lake/seep equilibrium when testing fauna or terrestrial flora rules.
  2. `freeze_nonfocal=<species_list>` (or `clamp_flora=true`): keeps non-focal lineages on deterministic/clamped stock trajectories or steps only the focal trophic guild (e.g., snails + capgnawers + glassfilm + glowcaps, with predators/trees frozen at checkpoint state).

- **Arithmetic / Factor**: Restores Common Random Numbers across paired seeds (reducing variance so **2 seeds for 60–90 min** have higher statistical power than **4–8 seeds for 720 min** in a chaotically diverging full web) and cuts per-tick cost by 35–50%. Net reduction: **8–15× compute reduction** for guild-specific iterations.
- **Preserves vs Misses**: Preserves exact 3D spatial foraging, local resource depletion, and intra-guild competition. *Misses*: cross-guild trophic cascades (e.g., whether more snails feed more shredders).
- **Implementation Cost**: Small (~100 LOC in `crates/cubarium-voxel-sim/src/lib.rs` and `voxel_census.rs`).
- **Validation**: Compare 60-min guild-clamped runs vs 60-min unclamped runs from `m180` on `film-budget` and `young-growth-2` to verify focal species metrics (`snail_alive`, `film_organic`, juvenile `dx/dt`) agree within 5% while inter-seed variance drops >3×.

### 1.5 Smaller Worlds (`terrarium-d96`) & Fractional Factorial Batching (`batch.py`)

- **World Size by Home Range**: `terrarium-wide` (640×128×96 = 7.86M voxels, 80×16 m) exists to give wide-ranging pack predators (`Veilhound`) and `Loftstrider` multi-territory separation (`config/desktop/terrarium-wide.toml:1-6`). However, `film-budget`, `young-growth-2`, `glowcap-3`, `bw-outbreak`, and `shredder-food` tested **snails, capgnawers, shredders, and flora**, whose home ranges and dispersal kernels are `<8 m`. Running them on `terrarium-d96` (256×128×96 = 3.14M voxels, 32×16 m; **2.5× fewer columns/voxels**) preserves the exact 0.125 m voxel size, 96-cell sky height, and vertical bank/shore geometry while cutting tick cost by **~2.5×** (~18 ms/tick vs 44 ms/tick). *(By contrast, coarsening voxel size to 0.25 m breaks `film_shore_band_m`, 1-voxel step climbs, and juvenile mouth reach (`0.13 m`, `probe-fix-wait.txt:24`), so narrower 0.125 m strips beat coarser voxels.)*
- **Fractional Factorial Batching**: On Oct 26–27, four nearly orthogonal fixes (`film-budget` for wet-rock film, `young-growth-2` for juvenile `e=0.75`, `ls-nurse` for loftstrider nursing, `shredder-food` for shredder carrion) were run as separate 2-arm jobs. Using `scripts/lab/labkit/kinds/batch.py` (`kind = "batch"`) to run a $2^{4-1}$ fractional factorial (or 1 shared `base` + $K$ single-factor arms + 1 `all_combined` arm = $K+2$ arms instead of $2K$ arms) immediately saves **$K/(K+2) \approx 1.6\text{--}2\times$** in total runs and tests interaction effects in the same wall-clock window across the 28 local + eidolon cores (`config/lab/hosts.toml`).

---

## 2. Making Each Run Faster

### 2.1 Simulation Critical-Path Optimizations (CPU Bio-Leg + Water Sleep)

On `terrarium-wide` (3 threads, `overlap=1`), water and bio run in parallel (`crates/cubarium-voxel-sim/src/lib.rs:424`), so wall time per tick is $\max(T_{\text{water}}, T_{\text{bio}}) + T_{\text{settle}}$. Late in a 12 h run (`m360–m720`), $T_{\text{bio}} = 40\text{--}48\text{ ms}$ dominates $T_{\text{water}} = 13\text{--}35\text{ ms}$ (`runs/film-budget-2026-10-27/lab/continuation/main/s2/err.log`). Note that `water_sleep` (`LAKE-SLEEP`) was just enabled by default on 2026-10-28 (`crates/cubarium-voxel/src/config.rs:260`), keeping $T_{\text{water}}$ off the critical path once lakes settle. Therefore, every millisecond saved on the **bio leg** (`flora + fauna`) directly reduces tick wall time:

1. **Enable `groundcover_field = true` in live presets (`crates/cubarium-voxel-flora/src/lib.rs:3749`)**: Already implemented and tested (`design/7_Research/sim-voxel-2026-10-27.md:72`); replaces thousands of discrete groundcover stands with per-face cover, cutting wide-world tick time by **17% (~7.5 ms/tick)** and `drink + cover` by 30%.
2. **Incremental / Parallel `Flora::propagate` (`crates/cubarium-voxel-flora/src/seeds.rs:1036`)**: Currently walks the entire 3D voxel grid serially every daytime flora step (`STEP_EVERY = 20` ticks = 1 sim-sec), taking **16–24 ms** on `512²` and **4–6 ms** on `terrarium-wide` (`sim-cost-2026-10-27.md:14`). Iterating only the indexed list of fruiting/seed-bearing stands in parallel via `rayon` cuts `propagate` to **<1.5 ms**.
3. **Localize Top Fauna Reflex Voxel Scans (`crates/cubarium-voxel-fauna/src/sense.rs`, `act.rs:1-20`)**: `fauna.sense` is **15–21 ms/tick** on `terrarium-wide` (`err.log`). As documented in `sim-voxel-2026-10-27.md:36-47`, four reflexes (`roam_reflex`, `vine_nest`, `warm_beacons`, `light`) re-scan raw 3D voxel neighborhoods every 0.05 s tick even though terrain/cover changes on a 1.0 s (`STEP_EVERY = 20`) cadence. Caching static/1 Hz habitat columns and moving the serial glider loop (`crates/cubarium-voxel-fauna/src/act.rs:1-20`) into the parallel sense pass saves **~8–11 ms/tick**.

- **Arithmetic / Factor**: On `terrarium-wide`, $T_{\text{bio}}$ drops from ~44 ms to ~24 ms (**1.8× faster ticks**). On `512²`, daytime ticks drop from ~74 ms to ~38 ms (**1.95× faster ticks**).
- **Preserves vs Misses**: `propagate` indexing and parallel glider sense are exact (0 ecological drift); `groundcover_field` changes groundcover from discrete stands to continuous face cover (already designed as the canonical representation in `groundcover-field-plan-2026-10-18.md`).
- **Implementation Cost**: Small–Medium (`groundcover_field`: 1-line config flip in `terrarium-wide.toml` + verification; `propagate` fruiting-stand list: ~80 LOC in `seeds.rs:1036`; reflex 1 Hz cache: ~150 LOC in `sense.rs`).
- **Validation**: Bit-identical census verification for `propagate` and glider sense; 2-hour paired `ab` check for `groundcover_field = true`.

### 2.2 Adaptive Time Steps for Slow Systems in Headless Screening Mode

Flora already steps at `STEP_EVERY = 20` ticks (`1.0 s` sim time), while water and fauna step at `0.05 s` (`20 Hz`). In headless screening runs branched from settled checkpoints (`m180+`):
- Running water at `water_every = 4` (5 Hz with $4\times$ `dt_s` on slow seep/evaporation fluxes, or `ScheduleMode::FrozenWater` between rain events) eliminates overlapped thread contention so all 3–4 threads in the L3 slot serve the `rayon` bio pool (`split = 0:3` instead of `split = 3:3` with `overlap = 1`).
- Giving the bio pool all 4 physical cores of a slot instead of splitting 2+2 across overlapped water/bio cuts `fauna.sense` + `flora.drink` wall time by **~1.35×**.

### 2.3 Skipping Unread Work vs Fixing the Spot-Resume `vitals` Bug

- **Measured truth on readout overhead**: In `runs/film-budget-2026-10-27/lab/continuation/main/s2/err.log`, `vitals=` takes **0.19–0.26 ms/tick** (**0.4% of tick time**), and `reach=` runs only at founding (`1.43 s`) and run end (`1.45 s`). **Do not strip `vitals.csv` or `life.csv` hoping for speed**—it saves <0.5% and destroys diagnostic observability.
- **What *does* waste hours**: When EC2 spot instances reclaim and resume a run (`young-growth-2` resumed 4 times per continuation), `crates/cubarium/examples/voxel_census.rs:143-147` re-books every living body at load time with `origin = "observed"` and drops in-segment accumulators before the crash, corrupting `life.csv` recruitment counts (`runs/young-growth-2-2026-10-27/reading.txt:5-11`). Persisting the `Vitals` open-life table inside the checkpoint sidecar (`ckpt/mNNNNNN.vitals.bin`) makes spot resumes 100% transparent to `eco_read.py`.

### 2.4 Better Use of Threads, L3 Groups, and Local vs EC2 Hosts

- **Dynamic Thread Scaling Across Run Horizon**: On `terrarium-wide`, ticks at `m0–m120` take 24 ms (where >2 threads hit barrier overhead), while ticks at `m360–m720` take 48–56 ms (`err.log`). `Sim::set_threads` (`crates/cubarium-voxel-sim/src/lib.rs:1077`) already supports live thread resizing. Giving a warm-branched `m540→m720` run **4–6 threads within one L3 group** (2 runs per 12-core eidolon group or 2–3 runs on the 16-core desktop CCD, `config/lab/hosts.toml:1-21`) instead of 3 threads cuts late-run tick time from ~48 ms to ~31 ms (**1.55× faster wall clock**).
- **Keep Short Branched Runs on Local + Eidolon (28 Physical Cores)**: Launching an EC2 spot job incurs cold Rust compilation + S3 staging + spot reclaim replays (`young-growth-2` lost ~2.5 wall-hours to 4 spot interruptions). With Strategy 1.1 reducing a 4-seed A/B check to 4 single-arm tasks of 120–180 sim-min, all 4 tasks fit simultaneously on `eidolon` (24 cores) + `local` (4 cores) and finish in **~1.2–1.8 wall-hours** with zero cloud cost or spot interrupts.

### 2.5 GPU Offload Assessment

**Verdict: Do not offload ecology simulation rules to the GPU.**
Late `terrarium-wide` ticks are dominated by 200–1,300 heterogeneous fauna agents executing branch-heavy decision trees (`sense`, `act`, `engagement`) and 20,000 sparse plant stands (`drink`, `propagate`). Moving mutable voxel columns across PCIe every 50 ms to run divergent per-species state machines would be memory-transfer-bound and duplicate `cubarium-voxel-fauna` in WGSL/CUDA. Keep the GPU dedicated to `--gpu-target headless` visual captures and `WaterGpu` rendering.

---

## 3. Top 3 Recommendations in Order & What Not To Do

### Ranked Top 3 Strategies (Multiplicative Total Gain: ~15–25× Wall-Time Reduction)

1. **Strategy 1 — Warm Checkpoint Bank + Branched A/B + Cached `main` Baseline in `ab.py` (`8–16×` compute reduction, `4–8×` wall-time reduction)**
   - *Why #1*: Eliminates the two largest sources of wasted work immediately—simulating `m0→m580/m700` of identical pre-event burn-in (`vh-stay`, `vh-feed`, `ls-nurse`) and re-running `main` from scratch on every job.
   - *First concrete step*: Add `start_min` and bank lookup (`runs/bank/<rules_sha256>/<config_sha256>/sN/ckpt/mNNNNNN`) to `scripts/lab/labkit/kinds/ab.py` and `scripts/studies/ab.py`, seeded from existing `main` checkpoints at `m180, m360, m540, m700`.

2. **Strategy 2 — Two-Stage Pre-Flight Gate (`voxel_probe` 2-Min Multi-Checkpoint Probe + Config-Diff / `cubarium-webmodel` Audit) + Rolling Liveness & Rate Stopping (`4–6×` shorter full runs, `>100×` faster candidate screening)**
   - *Why #2*: Catches config accidents (`young-growth-2`'s 22-key leak) and foraging/light budget misses (`film-budget`, `young-food`) in **<60 seconds** before any multi-hour run starts, while fixing the `staged.rs:786` single-shot liveness bug so frozen animals (`m126`, `m269`) abort within 3 sim-minutes on any host.
   - *First concrete step*: Fix `crates/cubarium-voxel-sim/src/staged.rs:786-802` to reopen `Window::open(sim)` for 3 minutes at every `segment_min` boundary, and add config-diff validation + `voxel_probe` (generalized from `crates/cubarium-voxel-sim/examples/film_budget_probe.rs`) to `scripts/lab/labkit/kinds/ab.py`.

3. **Strategy 3 — Bio-Leg Critical-Path Speedup (`groundcover_field`, Indexed `propagate`, 1 Hz Reflex Column Cache) + Narrower `terrarium-d96` World for Non-Apex Checks (`1.8–4.5×` faster ticks per run)**
   - *Why #3*: Directly attacks the 40–48 ms late-run bio leg (`fauna.sense + flora.drink + flora.propagate`) and avoids simulating 640-wide worlds when testing short-range flora/invertebrate rules.
   - *First concrete step*: Flip `groundcover_field = true` in a paired 2-hour `terrarium-wide` check and replace the full-grid scan in `crates/cubarium-voxel-flora/src/seeds.rs:1036` (`propagate`) with parallel iteration over fruiting stands.

### What I Would Not Do

- **Do not offload fauna or flora ecology rules to the GPU**: 200–1,300 branch-heavy agents and sparse stand updates do not amortize PCIe state sync and would fork the Rust rule codebase for `<1.1×` net gain.
- **Do not strip `vitals.csv` or `life.csv` logging for speed**: `err.log` proves `vitals` costs `0.21 ms/tick` (`0.4%` of tick time); stripping it saves <3 minutes over 12 hours while blinding rate-based early stopping and probes.
- **Do not coarsen simulation voxels from `0.125 m` to `0.25 m` for ecology checks**: `0.25 m` cells break `film_shore_band_m` capillary fringes, step climbs, and juvenile mouth reach (`0.13 m`); use narrower `0.125 m` strips (`terrarium-d96`, 256×128×96) instead.
- **Do not run 12–24 h cold-start (`t=0`) A/B jobs with `early_read = false` for late-life events**: Always fork from the warm checkpoint bank just prior to the biological clock window of interest.
