---
design_status: exploration
last_reviewed: 2026-12-02
---

# SIM-3X: Structural ways to run a Cubarium world at 3x

This is a read-only research study (main `00f917319`, 2026-12-02). Nothing here is a decision, a plan, or a requirement. No code was changed and no simulation was run. Every saving below is an **estimate** built from existing measurements on disk and today's source code unless explicitly marked **measured**.

**The question:** Today the simulation runs at 20 Hz (50 ms of world time per tick). Reaching 1x needs a tick under 50 ms. Reaching **3x** needs a tick under **16.7 ms** (at 20 Hz), or under **33.3 ms** (at 10 Hz), while the renderer runs beside it. Rather than hunting for micro-optimizations, what can the simulation *stop computing*, *compute less often*, or *compute at a coarser grain*, and what would the player lose for each?

**Baseline world note ("World 5" vs `terrarium-wide`):**
The saved World 5 autosave (`/build/scratch/PLAY-FIXES/save/World 5 (autosave)`, tick 168,841, 2026-12-01) is a **512 x 256 x 512** torus (`landform = "planned"`, 262,144 columns, 67.1M voxels at 0.125 m), holding **1,258 animals** (271 littershredders, 252 bellwings, 220 ripple-snails, 217 capgnawers, 140 frondgrazers, 59 tree-guard colonies, 52 lanternjaws, 34 seedporters, 8 Veilhounds, 3 colonists, 2 loftstriders) and **167,123 plant stands** (110,336 springturf, 27,312 velvetpad, 9,488 siphonreed, 7,478 glowcap, 4,904 lanternberry, 4,381 bloomcrown, 1,671 stonecushion, 1,190 umbrellafrond, 363 vaulttree). By contrast, `config/desktop/terrarium-wide.toml` is a 640 x 128 x 96 ring (61,440 columns, 4.27x smaller in footprint). All recent World 5 timings (`sim-10x-probe`, `app-tick-2026-11-30`, `sim-bench`) were taken on the 512 x 256 x 512 World 5 save, so that is the baseline used throughout this study.

---

## 1. Where a tick goes today

### How the tick is wired today (`HEAD = 00f917319`)

With GPU water enabled by default (`Config::water_backend = WaterBackend::Gpu`, `crates/cubarium-voxel/src/config.rs:568`), the overlapped live tick runs `sys_water_in_place` (`crates/cubarium-voxel-sim/src/lib.rs:1474-1494`). That changes the critical path completely from older CPU-water studies:

1. **Water GPU work is hidden, but Water CPU bookends sit IN SERIES on the critical path.** The CPU uploads terrain/write changes (`gpu.follow`), refreshes soil room caches (`gpu.rooms`), submits the GPU water step (`gpu.submit_map`), then runs all of biology (`in_place_bio`) on the CPU while the RTX 5090 steps water (~2.9 ms dry / ~4.4 ms steady rain, so `readback_wait_ms` is ~0.04 ms). After biology finishes, the CPU scatters water deltas back (`gpu.mirror`, `gpu.seal`, `gpu.settle`) and runs `water::slow_phases` (`Drain`, `WaterTable`, `Spring`, `Outlet`). All ~5.4 ms (dry) / ~7.7 ms (rain) of `WaterLeg` CPU work adds **directly** to the tick's wall time.
2. **Flora and Fauna overlap only during their read step.** Inside `in_place_bio` (`crates/cubarium-voxel-sim/src/lib.rs:1719-1748`), `BioStage::begin` (flora prep, then fauna terrain + maintenance) runs serially. `BioStage::read` runs flora reads (`Light` + `Drink` reads + `plan_ahead`) **in parallel** (`side_by_side`) with fauna reads (`FaunaField` + `FaunaSense`). Then `Colony`, `BioStage::finish` (flora finish, then fauna act/births/deaths/burrs), and `Settle` (drink withdrawal + ECS settle) all run serially.
3. **Every tick steps 1/40th of the plants.** Since `PLANT-EVERY-TICK` (2026-11-30), `flora.step_every = 40` (2 s) and `flora.plant_slices = 40` (`crates/cubarium-voxel-flora/src/lib.rs:4013-4015`), so every single tick runs one 16x16-tile slice across all plant phases (including vines).
4. **All other periodic work is staggered across phases** (`crates/cubarium-voxel/src/cadence.rs:17-78`) so no two periodic jobs share a tick: 4 cue/scent fields (every 10 ticks each), slow water `Drain`/`WaterTable` (every 20 ticks), route-water read (every 20 ticks), observer publish (20), colony flush (20), scavenge (100), wall wear (200), larva + tree-guard colonies (200).

### Current World 5 tick breakdown (newest measurements on disk, 2026-11-30)

Sources:
- **Dry & Rain headless (primary):** `runs/sim-bench/2026-11-30-gpu-main-1d14b0956/run/table.txt` (world5-162129, 12 threads on 1 L3 group, RTX 5090 GPU water, quiet desktop CPU load 3.3-5.6, commit `1d14b0956`).
- **Sub-phase split:** `runs/app-tick-2026-11-30/p2-probe-162129/stdout.log` (world5-162129, 12 threads, dry, **31.72 ms** mean, p50 30.89, p95 43.04, max 56.08) and `runs/app-tick-2026-11-30/e1-orbit-counts/stdout.log` (sub-spots on world5-67153).
- **Post-`PLANT-FINISH` adjustment (`7bb9008b2`, on `HEAD`):** `runs/sim-bench/2026-11-30-gpu-plant-finish/run/phases.tsv` moved `Feed` (0.88 -> 0.06 ms) and `film` reads into `plan_ahead` beside fauna reads.
- **Live app note:** `runs/app-tick-2026-11-30/e1-orbit-counts` measured **52.5 ms/tick** (19.1 ticks/s) in the live app orbiting at 1440p; `APP-SHARES` (`c2dc19460`, on `HEAD`) fixed the ~6 ms flora copy-on-write (`Cover` clone + `Beacons` rebuild), cutting the held-snapshot sim step from 38.8 to **31.9 ms** (vs 31.4 ms unhooked), while renderer CPU contention and encoder work remain separate live-app costs.

| Stage (critical-path role) | Dry (ms/tick) | Steady rain (ms/tick) | Share of dry tick | Source & date | What drives it |
|---|---:|---:|---:|---|---|
| **Total headless tick (mean / p95)** | **31.7 / 42.1** | **34.3 / 43.4** | **100% (1.58x)** | `sim-bench` `1d14b0956`, 2026-11-30 | Needs <= 16.7 ms for 3x at 20 Hz |
| **WaterLeg CPU bookends** (serial) | **5.35** | **7.68** | **16.9%** | same | GPU device time (2.9 / 4.4 ms) hides behind bio; CPU cost is `Outlet`/`lake_drain` (1.44-1.57), `gpu.follow` (1.15), `gpu.mirror` (0.42->1.60), `gpu.submit_map` (0.55), `gpu.rooms` (0.50->0.73), `gpu.seal` (0.40), `gpu.settle` (0.20->0.76) |
| **FloraStep** (1/40th slice every tick) | **13.47** | **14.28** | **42.5%** *(~3.2-4.0 ms overlaps Fauna)* | `1d14b0956` + `p2-probe-162129`, 2026-11-30 | `Drink` (2.31), `Cover`/vines (2.24), `Light` (1.99), `Propagate` (1.55), `Decompose`+`film.step` (1.34; film alone ~1.6 on w5-67153), `SeedBank` (1.25), `Grow` (1.00), `Crowns` (0.63), `Feed` (0.06 post-`PLANT-FINISH`). **83.4% of stands are groundcover** (`groundcover_field = false`). |
| **FaunaStep** (1,258 bodies) | **13.68** | **13.35** | **43.2%** | `1d14b0956` + `p2-probe-162129`, 2026-11-30 | `FaunaSense` **7.78** (`FaunaReflex` 3.94, `FaunaWindowRead`/`LiveGrid` 2.44 [4.26 on w5-67153], `FaunaLight` 0.54, `FaunaRemote` 0.46, `FaunaObserve` 0.44), `FaunaAct` **2.34**, `FaunaField` **1.53**, `FaunaMaintenance` **0.96**, `FaunaBirths` **0.72**, `FaunaSync` **0.54**, `FaunaBurrs` 0.09, `FaunaDeaths` 0.08 |
| **Settle** (serial barrier) | **1.76** | **1.68** | **5.6%** | `1d14b0956`, 2026-11-30 | Root drink withdrawals (`sys_withdraw`) + `finish_drink` + ECS entity settle |
| **Colony** (boundary + commit) | **0.27** | **0.28** | **0.9%** | `1d14b0956`, 2026-11-30 | Only 3 colonists in World 5; scales up with 20-100 colonists |
| *Side-by-side read overlap (subtracted)* | *~-2.8 to -3.5* | *~-3.0* | *~-9%* | derived from `sum(phases) - tick` | `Flora` read (`Light` + `Drink` reads + `plan_ahead`) runs parallel to `Fauna` read (`FaunaField` + `FaunaSense`) |

*Check on the live-app gap:* Even after `APP-SHARES` fixed the +6 ms copy-on-write spike, running the renderer beside the sim contends for CPU cores, and the Nov 30 `app_tick` encoder spent 37-39 ms per tick in `marks_stands` (before `497e97a9b` reused quiet mark/glow state). Live-app contention on `HEAD` is **unknown** until measured; to guarantee **16.7 ms in-app**, the headless sim likely needs to reach **~10-12 ms/tick** (leaving 4-6 ms headroom for the renderer).

### What in the older studies is now out of date

1. **Oct 27 & Oct 31 baselines (`sim-cost`, `sim-order-of-magnitude`):** Reported 50-75 ms ticks dominated by animals (38-48 ms) and hidden CPU water (31-48 ms). Since then, GPU water, shared animal maps (stages 1-3 and 5), 40-slice plants (`PLANT-EVERY-TICK`), `PLANT-FINISH`, `TICK-TAILS`, `FIELD-PHASES`, and `SIM-SMALL` cut the headless tick to **31.7 ms dry / 34.3 ms rain**. **Flora (13.5 ms) and Fauna (13.7 ms) are now equal co-bottlenecks**, and GPU water's CPU bookends (5.4-7.7 ms) are *on* the critical path.
2. **Nov 23 ledger (`colony-sim.md`):** States plants use "20 random-tile slices; vines on slice-0 tick 140-180 ms (not sliced)." Out of date: `PLANT-EVERY-TICK` (Nov 30) moved to **40 slices** (one every tick) and sliced vines (`cover::prep_slice` and `cover::grow` per slice), bringing max tick down to ~56-61 ms.
3. **"Rain doubles the tick" (`sim-order-of-magnitude` §1):** Already dropped on 2026-11-05 after GPU water measured +4.9% in steady rain (and `1d14b0956` measured 31.7 -> 34.3 ms, +8.2%).
4. **`app-tick-2026-11-30` CoW regression (`c3-hold-flora` +6 ms):** Fixed the same day in `APP-SHARES` (`c2dc19460`, `RenderCover` holds a `Weak<Cover>` instead of a strong `Arc`).
5. **`groundcover_field` status:** Visually approved by Wrysk on 2026-10-31, yet still `false` by default (`crates/cubarium-voxel-flora/src/lib.rs:4080`), and currently forces unsliced whole-world steps when enabled (`spread.rs:813-818`).

### What is still unknown without a new run

- Live-app tick time and encoder cost on `HEAD` (`00f917319`) after `APP-SHARES`, `497e97a9b`, `TURF-FIX`, and `VINE-FINE`.
- Per-species share of `FaunaStep` post-FAUNA-MAPS (how much of the 13.7 ms comes from shredders, snails, bellwings, capgnawers, and grazers).
- How much `FloraStep` and `LiveGrid` actually shrink when `flora.step_every` and `flora.plant_slices` increase from 40 (2 s) to 160-200 (8-10 s).
- World 5 cost after `TURF-FIX` (Dec 2), which grew glowcap stands from 28k to 77k in a 10-hour replay.
- Cost of 30-100 active colonists (World 5 only has 3, costing 0.27 ms).

---

## 2. Candidate structural changes

**Reading the 12-minute day interaction:** Planned (not built, `design/ecology-balance.md`, "Clocks and pace") is shrinking the day from 2 real hours to **12 real minutes** (720 s) and the biological year from 10 h to **8 real hours** (40 days). Per-tick biological rates (plant growth, drying, metabolism, digestion) rise roughly 10x in real seconds, while physical movement speeds (body lengths per second) and predator-prey strikes stay in real seconds. Every candidate notes how that affects it.

---

### A. Cut it — stop computing detail the player and ecology barely miss

#### A1. Cut per-voxel plant and litter occlusion from `LiveGrid` (terrain + water + body bins only)
*Gloss: `LiveGrid` is a 33-67 MB full-world 3D voxel byte grid rebuilt/patched every tick so animal sight rays check whether tree foliage or a litter pile blocks line of sight.*
- **What changes:** Remove the 3D `LiveGrid` foliage and ground-pool grid; cast predator/prey sight rays directly against terrain and water (`VoxelView`) plus live body bins (`perception::Bins`), and steer browsers toward plants using a block forage index instead of voxel cone rays.
- **Stages removed/thinned:** `FaunaWindowRead` (`crates/cubarium-voxel-fauna/src/live_grid.rs:585-654, 780-995`: `grid.diff_stands`, `grid.ground`, `grid.relay`) and `FaunaWindowLay` (`live_grid.rs:1292-1360`); consumers in `step/windows.rs:149-199`, `step/controllers.rs:549,704,752`, `body.rs:5813-5950`.
- **Estimated saving:** **2.2-3.9 ms/tick** on World 5 (from measured `FaunaWindowRead` 2.44 ms on w5-162129 and 4.26 ms on w5-67153, minus ~0.2-0.4 ms for direct bin/forage checks). Also frees ~67 MB RAM. Full saving comes off the critical path while `FaunaSense` (7.8 ms) exceeds `Flora` reads (~3.5 ms).
- **Player sees/loses:** Animals can see prey, predators, or browse *through* bushes, tree crowns, and litter heaps. Cliffs, walls, overhangs, and water still block sight.
- **Ecology shift:** Slightly faster predator/prey spotting inside dense groves (fewer bush ambushes). Parked neural brains' v2 `Cone` vector loses foliage/pool occlusion if brains ever unpark.
- **12-min day:** Neutral (sight is instantaneous).
- **Build size:** 4-6 days (`cubarium-voxel-fauna`). **Certainty:** derived.

#### A2. Cut voxel-resolution smell diffusion (`Detritus`, `Fungal`, `Film`) to coarse 0.5-1.0 m cells
*Gloss: Three of the four smell/cue fields diffuse across every 0.125 m support face (`senses.rs:90-100`), whereas animal scent already uses coarse 0.5 m cells (`fauna.scent.cell_m`).*
- **What changes:** Move the detritus, fungal, and film cue fields onto the same 0.5-1.0 m coarse cell mesh as animal scent (or replace diffusion with direct local reads of block totals).
- **Stages removed/thinned:** `FaunaField` (`crates/cubarium-voxel-fauna/src/step/field.rs:24-60`, `senses.rs:1-110`, `cadence.rs:59-62`).
- **Estimated saving:** **1.0-1.4 ms/tick** (measured `FaunaField` is 1.53-2.06 ms/tick; 0.5 m has 16x fewer nodes and 1.0 m has 64x fewer, leaving ~0.2-0.4 ms).
- **Player sees/loses:** Shredders, capgnawers, and snails follow smell gradients at 0.5-1.0 m precision instead of 12.5 cm precision — effectively invisible.
- **Ecology shift:** Smell can bleed across thin 1-2 voxel walls unless cell connectivity splits by surface run (as `ScentField` already does). Capgnawers still smell glowcap groves metres away; shredders still find carrion.
- **12-min day:** Neutral.
- **Build size:** 3-5 days (`cubarium-voxel-fauna`). **Certainty:** derived.

#### A3. Replace discrete groundcover stands with the existing `groundcover_field` (and slice it)
*Gloss: `groundcover_field` stores grass and moss as a continuous per-face cover fraction rather than individual plant stand objects.*
- **What changes:** Enable `FloraConfig::groundcover_field` (`crates/cubarium-voxel-flora/src/lib.rs:4080`) by default and add slice support (`spread.rs:813-818`), converting World 5's 139,319 springturf, velvetpad, and stonecushion stands (83.4% of all stands) into field cells.
- **Stages removed/thinned:** `FloraStep` (`Light`, `Drink`, `Grow`, `SeedBank`, `Propagate`, `Crowns` in `flora/src/step.rs:371-716`), `LiveGrid` (`grid.diff_stands`, `grid.relay`), and renderer stand mark encoding (`marks_stands`).
- **Estimated saving:** **3.0-5.5 ms/tick** headless on World 5 (wide `GC23` measured **-17% total tick** before slicing; on World 5, removing 83% of stand records from `Light`/`Drink`/`Grow`/`SeedBank`/`Propagate`/`Crowns` [~9.5 ms] while paying ~2.5-3.5 ms for the field + ~0.5-1.0 ms less `LiveGrid`, adjusted for `side_by_side` overlap). Also cuts renderer stand-encoding load substantially.
- **Player sees/loses:** Already reviewed by Wrysk on 2026-10-31 ("theres literally no difference visually on any row from a/b"); turf/moss draw deterministic tufts from cover density.
- **Ecology shift:** Discrete turf birth/death becomes continuous cover spread/retreat; `GC23` saw frondgrazer late intake shift -3 to -10% (tunable in the ecology rebalance).
- **12-min day:** **Helps** — faster drought curing and regrowth across a 12-min day is much cheaper as a continuous cover fraction than creating/destroying tens of thousands of stands per minute.
- **Build size:** 3-5 days (`cubarium-voxel-flora`: slice the field in `spread.rs` and `step.rs`, add save converter or re-found). **Certainty:** measured on wide (-17%), derived for World 5.

#### A4. Simplify plant root boxes to column-bucket reads (instead of 100-972 voxel loops)
*Gloss: `Soil` already stores pore water in 1-6 vertical buckets per `(column, soil run)` (`crates/cubarium-voxel/src/soil.rs:1-36`), yet root drinking still iterates 3D voxel boxes (5x4x5 = 100 voxels for turf, 9x12x9 = 972 for vaulttrees).*
- **What changes:** Read root water directly from the top 1-2 soil buckets of each column in the plant's footprint (or 2x2 coarse soil columns) rather than stepping every voxel inside the 3D root box.
- **Stages removed/thinned:** `Drink` (`drink.reads` 1.24 ms, `drink.settle` 0.71 ms, `flora/src/step.rs:541-591`) and `Settle` (`sys_withdraw` 1.61 ms, `cubarium-voxel-sim/src/lib.rs:1768-1772`).
- **Estimated saving:** **1.2-2.2 ms/tick** alone (~0.6-1.0 ms/tick if stacked with A3, because groundcover accounts for most root boxes).
- **Player sees/loses:** Nothing visible if soil columns stay 1x1; 25 cm wet-soil patches on banks/cliffs if soil columns coarsen to 2x2.
- **Ecology shift:** Minimal — root boxes only sum available water anyway, and shallow vs deep roots still separate by bucket depth.
- **12-min day:** Neutral (volume exact).
- **Build size:** 2-4 days (`cubarium-voxel-flora`, `cubarium-voxel`). **Certainty:** derived.

#### A5. Thin glassfilm updates (`film.step`) to active shore/shallow sites and a slower clock
- **What changes:** Stop running `film.step` (`FILM_EVERY = 20` ticks = 1 s, `crates/cubarium-voxel-flora/src/film.rs:53-59`) on every damp site every second; run film on a 10-20 s clock and skip deep-lake faces below the ~2.5 m light cutoff.
- **Stages removed/thinned:** `Decompose` (`film.step`, measured 1.61 ms/tick in `e1-orbit-counts`, `flora/src/step.rs:451-458, 649-659`) and `Light` (`film_sites`).
- **Estimated saving:** **0.8-1.4 ms/tick** (thinning 4-10x leaves ~0.2-0.4 ms).
- **Player sees/loses:** Subtle algal sheen on wet rock updates every 10-20 s instead of every 1 s — invisible in play.
- **Ecology shift:** Negligible — film grows over ~1 hour (`film_growth_per_s = 0.0015`) and dries over ~10 min (`film_dry_death_per_s = 0.005`), so a 1 s clock is 600-3,600x finer than its biology.
- **12-min day:** Still huge headroom (even at 10x faster rates, turnover is 1-6 minutes -> 6-36 steps per turnover).
- **Build size:** 1-2 days (`cubarium-voxel-flora`). **Certainty:** derived.

#### A6. Stop single-voxel colony edits from triggering whole-world `Beacons` and `LiveGrid` rebuilds
- **What changes:** Patch only affected 1 m blocks in `Beacons` (`light.rs:768-771`, which currently rebuilds the entire world whenever `terrain_version` or `crowns.generation` bumps) and `LiveGrid` (`flora/src/edit.rs:428,499`) when colonists dig, build (`COLONY_FLUSH` every 1 s), or fell a tree.
- **Stages removed/thinned:** `warm.beacons` (`beacons.full_build`, 3.5 ms when triggered) and `grid.whole_stands` / `grid.whole_ground` (`live_grid.rs:780-930`).
- **Estimated saving:** **0.5-1.0 ms/tick mean**, and **-8 to -15 ms on p95/max spikes** in an active building colony.
- **Player sees/loses:** Nothing (exact same result, fewer hitches).
- **Ecology shift:** None (exact).
- **12-min day:** **Helps** — faster colony pacing produces more digs and fells per real second.
- **Build size:** 2-3 days (`cubarium-voxel-flora`, `cubarium-voxel-fauna`). **Certainty:** derived (invalidation path verified in code; active-colony spike size unmeasured).

---

### B. Tick less — slow the global world tick (10 Hz or 5 Hz) with fluid interpolated motion

*How motion stays fluid today:* The renderer **already interpolates** animal positions and orientations between consecutive ticks (`FigureTrack`, `crates/cubarium/src/voxel/figure.rs:1670-2044`, linear wrapped lerp + shortest-arc heading / quaternion `slerp`, strictly clamped with no extrapolation at `animal_poses.rs:437-442`, and fine-rigged walk cycles infer speed from smoothed 60 Hz drawn positions at `cubarium-gpu/src/fine_pose.rs:198-239`). It already handles arbitrary tick spans `cur.tick - prev.tick`, so 60 fps display fluidity does **not** require 20 Hz simulation ticks — **provided** ~15 hardcoded `TICK_HZ` (= 20) render sites (`hosted.rs:4311`, `animal_poses.rs:169,375`, `figure.rs:1846,1922,1939`) and two snap thresholds (`JUMP_VOXELS = 6.0` at `figure.rs:1562`, `GLIDE_MIN_VOXELS = 1.0` at `figure.rs:1566`) are updated.

#### B1. Run the world at 10 Hz (`dt = 0.10 s`; 3x budget doubles to 33.3 ms/tick)
- **What changes:** Halve the global tick rate from 20 Hz to 10 Hz (`dt = 0.10 s`), threading `dt` through fauna/water/renderer and doubling `JUMP_VOXELS`/`GLIDE_MIN_VOXELS`.
- **Stages removed/thinned:** Halves per-simulated-second cost of all fixed-per-tick overhead: `WaterLeg` CPU bookends (`5.35 -> ~3.0 ms` per 50 ms equiv.), `LiveGrid` (`2.44 -> ~1.5 ms`), `FaunaMaintenance` + `FaunaBirths` + `FaunaDeaths` + `FaunaBurrs` + `FaunaSync` (`2.4 -> ~1.2 ms`), `Settle` (`1.76 -> ~0.9 ms`), and Bellwing 20 Hz decisions (halved to 10 Hz). **Does NOT halve** time-rate work (`FloraStep` must step 2x as many plants per 10 Hz tick to keep a 2 s plant clock -> ~24 ms/tick unless paired with C1; walker decisions, cue fields, and motion sub-steps scale roughly with sim time; GPU water pipes do 2x inner CFL steps, ~4.5 ms GPU, still hidden behind bio).
- **Estimated saving:** Alone (with no plant-clock change), a 10 Hz tick takes **~45 ms** = **~22.5 ms per 50 ms of sim time** (equivalent to saving **~9.2 ms per 20 Hz tick** — reaches **2.2x**, *not* 3x alone). Paired with slower plants (C1), easily beats the 33.3 ms 3x budget!
- **What breaks & must be fixed:**
  1. ~75+ compile-time `cubarium_voxel::DT` (= 0.05) sites in fauna (`step/act.rs:403` `speed = dist / DT`, `body.rs`, `step/maintenance.rs`) and ~15 `TICK_HZ` sites in the renderer.
  2. Saved/live integer tick counters (`age_ticks`, `still_ticks`, `Strike::ticks_left`, `SurplusWindow` bit-ring, `Flush`, `Clutch`, ledger `*_ticks_by_founder` at `fauna/src/lib.rs:1292-1353, 1881-1912`, `snapshot.rs:693-914`) — breaks save compatibility unless rescaled or converted to seconds.
  3. **Water fall & cave exchange:** Both CPU (`cubarium-rules/src/water/host.rs:996-999`) and GPU (`cubarium-water-gpu/shaders/fall.wgsl:18-48`) move falling water **1 cell per substep** regardless of `dt`. At 10 Hz, waterfalls drop from 10 m/s to 5 m/s unless `water_substeps` rises 4 -> 8 (or `fall` moves up to 2 cells/substep). `outlet_weir_per_tick` (`water.rs:3806`) must double.
  4. **Short combat/escape timers:** Bellwing `flush_reaction_s = 0.05 s` (`body.rs:2002`) quantizes to `0.10 s` (matching Seedporter's entire `windup_s = 0.10 s`), and `0.15 s` strikes round to `0.20 s`. Walker `0.25 s` decision cadence rounds to `0.20 s` (5 Hz) or `0.30 s` (3.33 Hz).
- **Player sees/loses:** Motion stays 60 fps smooth. Display/edit latency increases from 50 ms to 100 ms. Bellwings turn slightly wider in dense vines; waterfalls slow unless fall moves 2 cells/substep.
- **Ecology shift:** Slight rise in Seedporter catches of Bellwings unless windup/flush are rebalanced; minor shift in walker reaction timing.
- **12-min day:** Slightly hurts — per-tick biological increments are 20x today's (still safe with exponential `decay_share`, ~0.1-1% per tick).
- **Build size:** **15-25 days** across 8 crates (`cubarium-voxel`, `cubarium-rules`, `cubarium-water-gpu`, `cubarium-voxel-flora`, `cubarium-voxel-fauna`, `cubarium-voxel-sim`, `cubarium`, `cubarium-gpu`). **Certainty:** derived.

#### B2. Run the world at 5 Hz (`dt = 0.20 s`; 3x budget quadruples to 66.7 ms/tick)
- **What changes:** Cut the global tick rate 4x to 5 Hz (200 ms/tick), with `FigureTrack` interpolating 12 display frames per tick (at 60 fps) — or adding a separate 20 Hz sub-clock for fast motion/combat/water.
- **Stages removed/thinned:** Cuts fixed-per-tick overhead 4x (`WaterLeg` CPU, `LiveGrid`, `Maint`, `Births`, `Settle`). Again, time-rate work (`FloraStep` x4 = ~50 ms/tick!) stays high unless paired with C1.
- **Estimated saving:** Alone, a 5 Hz tick takes **~70-85 ms** = **~17.5-21 ms per 50 ms of sim time** (equiv. to **-11 to -14 ms per 20 Hz tick** — still short of 3x without C1!). With C1, easily exceeds 3x.
- **What breaks severely (why 5 Hz is much harder than 10 Hz):**
  1. **Predator strikes and escapes collapse:** Seedporter (`windup_s = 0.10 s`) and Lanternjaw/Veilhound (`0.15 s`) windups both collapse to **1 tick (`0.20 s`)**; Bellwing `flush_reaction_s` (`0.05 s` -> `0.20 s`) becomes longer than windup so flyers cannot react before a lunge (`step/act.rs:1855-1900`, `flush.rs:62-64`). Lunges become single-tick teleports.
  2. **Bellwing flight control destabilizes:** `bellwing_altitude_gain = 4.0` (`knobs.rs:637`) gives `gain * dt = 0.8`, causing vertical oscillation and 4x overshoot past flowers and vine gaps.
  3. **Water physics hits hard limits:** `Fall` slows 4x (10 -> 2.5 m/s, visibly syrupy waterfalls). Virtual pipes' CFL loop (`pipes.rs:448-455`) needs 4x inner steps per substep, hitting `max_steps = 16` (`Tick::overflow` on GPU) on steep rivers and Caldera's 200 L/s waterfall.
  4. **Close-up motion degrades:** Linear interpolation over 200 ms cuts corners on tight turns, slides feet over 0.125 m stairs, adds **200 ms latency** to clicks/edits, and `JUMP_VOXELS = 6.0` snaps any body moving faster than 3.75 m/s.
  5. **Moving water + combat + flyers to a fast sub-clock** brings back most of the complexity and a large share of the CPU work you tried to eliminate.
- **Player sees/loses:** Noticeably sluggish waterfalls, corner-cutting/sliding animals up close, 200 ms click latency, and choppy hunts/flight.
- **Ecology shift:** Major perturbation to predation catch rates and flyer feeding without a combat/flight rewrite.
- **12-min day:** Hurts (40x today's per-tick biological increments; grazing/feeding bouts need careful clamping).
- **Build size:** **20-35 days** across all sim and render crates. **Certainty:** derived.

#### B3. Fast-forward-only coarsening (full 20 Hz at 1x, coarser water/plants/senses only at 2x/3x)
- **What changes:** Keep 100% full 20 Hz fidelity during 1x play (matching `design/water.md`, "How the water is stepped", and existing `FAST_FORWARD_WATER_EVERY = 20` at `cubarium-voxel-sim/src/lib.rs:230`), and only switch on coarser cadences (GPU water every 2nd tick, 2-4x slower plant clock and calm animal decisions) while the player runs 2x or 3x.
- **Stages removed/thinned:** Same stages as C1 + C3 + C5, toggled dynamically by speed multiplier.
- **Estimated saving:** **~8-14 ms/tick during 3x fast-forward**, 0 ms at 1x.
- **Player sees/loses:** **Zero loss at 1x.** At 3x, water updates at 30 Hz (2nd-tick GPU water) and animations are slightly snappier, which feels natural during fast-forward.
- **Ecology shift:** Moderate caution — 3x must not diverge ecologically from 1x (note `water_every = 20` flooded valleys in Oct 19 studies, so fast-forward water coarsening must stay mild, e.g. GPU water every 2nd tick with doubled substeps, never `water_every = 20` on CPU).
- **12-min day:** **Helps** — a 12-min day runs in 4 real minutes at 3x; players use 3x for routine building/travel and drop to 1x for hunts and dry-season crises.
- **Build size:** **5-10 days** (`cubarium-voxel-sim`, `cubarium-water-gpu`, `cubarium-voxel-flora`, `cubarium-voxel-fauna`, `cubarium-session`). **Certainty:** derived.

---

### C. Decouple — move slow systems off the 20 Hz tick onto relaxed elapsed-time clocks

#### C1. Slow the plant clock from 2 s (`step_every = 40`) to 8-10 s (`step_every = 160-200`, `plant_slices = 160-200`)
- **What changes:** Raise `flora.step_every` and `flora.plant_slices` from 40 (2 s) to 160-200 (8-10 s), stepping 1/160th to 1/200th of the map per tick using the exact elapsed-time `dt` math already in `crates/cubarium-voxel-flora/src/step.rs:268-288`. (On World 5's 1,024 16x16 tiles, 200 slices gives ~5 tiles per slice.)
- **Stages removed/thinned:** Every phase of `FloraStep` (`13.5 ms` dry -> ~3.5-4.5 ms), `Settle` drink withdrawals (`1.76 -> ~0.4 ms`), and `LiveGrid` dirty-slice churn (`grid.diff_stands` + `grid.relay` see 4-5x fewer changed stands/columns each tick).
- **Estimated saving:** **9.5-11.5 ms/tick** off the critical path! *Arithmetic:* `Flora` serial prep + close + finish (~10.3 ms) drops 4-5x to ~2.3-3.0 ms (**-7.3 to -8.0 ms**; `Flora` read ~3.2 ms was already hidden behind `FaunaSense`, so shrinking it saves 0 ms directly), plus `Settle` (**-1.0 to -1.2 ms**), plus `LiveGrid` churn (**-1.2 to -2.3 ms**). **Zero new code needed to measure!**
- **Player sees/loses:** Virtually nothing. Plant growth takes hours and visual colour/glow changes ease on the frame clock ("nothing pops"). A freshly browsed plant waits up to 8-10 s (instead of 2 s) for its next growth step.
- **Ecology shift:** Very small (`stride-2026-10-09` went 0.2 -> 2 s with only -2% foliage and all species kept). Bites still withdraw live stock immediately, and `due_in_window` keeps seed checks exact (`step.rs:275-278`). Check drought wilting edges and `film_steps` scaling.
- **12-min day:** **Key check:** Under a 12-min day (720 s), a 10 s plant step is **1/72 of a day** (~20 game-minutes) and 1/2,880 of an 8-hour year; at 6 s (`step_every = 120`), it is 1/120 of a day (~12 game-minutes). Dawn/dusk photosynthesis turns on across tiles over 6-10 real seconds, which reads organically rather than as a pop.
- **Build size:** **0 days** to test (knobs exist today!), **1-2 days** to verify edge cases (`touched.rs` `EPOCH_CAP = 24`, paired census). **Certainty:** derived (directly tested in Section 4, Arm 3).

#### C2. Move `lake_drain` (`Outlet`) off every tick onto `slow_water_every` (1 s) or the GPU
*Gloss: In today's GPU water path, `water::outlet` still runs on 1 CPU thread every tick and calls `lake_drain` (`crates/cubarium-voxel/src/water.rs:3686-3725`), walking every lake-floor column on CPU and marking thousands of dirty cells that must be re-uploaded to the GPU (`gpu.follow`) on the next tick.*
- **What changes:** Move `lake_drain` onto the existing `slow_water_every` clock (default 20 ticks = 1 s, `config.rs:253`) with exact 1 s flux — or port it to a GPU kernel — leaving only the 1-cell sill weir `outlet_step` at 20 Hz.
- **Stages removed/thinned:** `Outlet` (`1.44-1.92 ms/tick` serial CPU!) and `gpu.follow` + `gpu.write_journal` (`1.15 ms/tick` uploading CPU dirty writes back to GPU).
- **Estimated saving:** **1.8-2.5 ms/tick** off the critical path in both dry and rainy weather (`Outlet` 1.44 -> ~0.07 ms, plus ~0.4-0.9 ms off `gpu.follow`).
- **Player sees/loses:** **Nothing.** Lake-to-aquifer seepage moves lake level by fractions of a millimetre per minute.
- **Ecology shift:** Zero (exact mass conservation).
- **12-min day:** Completely safe (1 s is 1/720 of a 12-min day).
- **Build size:** **1-2 days** (`cubarium-voxel/src/water.rs`, `cubarium-voxel-sim/src/lib.rs`). **Certainty:** measured (`Outlet` 1.44-1.92 ms + `gpu.follow` 1.15 ms in all Nov 30 GPU runs; upper bound testable zero-code in Section 4, Arm 4).

#### C3. State-gated animal decision & remote-sense cadences (calm animals 1-2 Hz, alert/hunting 4-20 Hz)
- **What changes:** Keep alert, fleeing, hunting, and striking animals at 4 Hz (`0.25 s`, Bellwings at 20 Hz when flushing/chasing), while relaxing calm/routine walkers (shredders, snails, capgnawers, peacefully grazing herds) to **0.5-1.0 s** decisions and `remote_hz` from 4 Hz to 1-2 Hz.
- **Stages removed/thinned:** `FaunaReflex` (`2.6-4.8 ms`), `FaunaObserve` (`0.34-0.65 ms`), `FaunaRemote` (`0.42-0.65 ms`), `FaunaLight` (`0.54-1.05 ms`), `FaunaCone` (`0.24-0.65 ms`) in `step/windows.rs:95-114`, `step/controllers.rs:56-303`, `perception.rs:754-765`.
- **Estimated saving:** **2.0-3.5 ms/tick** on World 5 (Oct 31 measured blanket 1 s cutting `sense` by **-55%** and `reflex` by **-60%**; on today's post-FAUNA-MAPS `Reflex+Observe+Remote+Light` of ~5.5 ms, cutting the calm ~85% of bodies by half-to-three-quarters saves ~2.0-3.5 ms).
- **Player sees/loses:** Calm small animals and grazing herds pause up to 0.5-1 s longer before turning to a new patch — barely noticeable since they already walk slowly and pause to inspect (`design/fauna.md`, "Motion"). Chases, flights, and hunts remain crisp at full rate.
- **Ecology shift:** Low if alert/threat wake-up triggers immediately from `perception::sense_pass` / tremor / hits (avoids the Oct 31 blanket-1 s objection).
- **12-min day:** Neutral (steering and fights stay in real seconds).
- **Build size:** **2-4 days** (`cubarium-voxel-fauna`: turn `CONTROLLER_PERIOD_S` into a knob + calm state multiplier). **Certainty:** measured upper bound (Oct 31), derived for state-gated version.

#### C4. Move `FaunaMaintenance`, `FaunaBirths`, `FaunaDeaths`, and `FaunaBurrs` onto a 1 Hz physiology clock
- **What changes:** Step basal upkeep, digestion, N-pool, healing, growth, nursing, rider drain, circadian sleep, egg upkeep, birth checks, drying/death checks, and burr carrying once per second (staggered 1/20th of animals per tick by `id % 20`) with exact `dt = 1.0 s`, instead of running 12+ parallel-sync passes over all 1,258 bodies every 50 ms.
- **Stages removed/thinned:** `FaunaMaintenance` (`0.96-1.26 ms`, `step/begin.rs:64-128`, `step/maintenance.rs`), `FaunaBirths` (`0.72-1.07 ms`, `step/births.rs:54-156`), `FaunaDeaths` (`0.05-0.11 ms`, `step/deaths.rs:213-243`), `FaunaBurrs` (`0.09-0.11 ms`), plus 2-3 of the 5 `FaunaSync` gathers (`0.54-0.82 ms`).
- **Estimated saving:** **1.8-2.5 ms/tick** (20x fewer passes -> ~0.15-0.25 ms amortised, and removes `births` serial spikes).
- **Player sees/loses:** **Nothing.** Hunger, growth, wounds, births, and deaths evolve over minutes to hours; a 1 s quantization is invisible.
- **Ecology shift:** Virtually none — all rates already integrate in seconds (`digest` time constant is 60-300 s, `heal` takes 1.5 game days). Needs care for tick-counter fields (`SurplusWindow`, `age_ticks`, `retry_ticks`).
- **12-min day:** Completely safe (1 s = 2 game-minutes).
- **Build size:** **4-6 days** (`cubarium-voxel-fauna`). **Certainty:** derived.

#### C5. Decouple GPU water CPU mirror/readback onto a 10 Hz clock (every 2nd tick)
*Gloss: Even though the GPU runs water in ~2.9 ms hidden behind biology, the CPU spends ~3.9 ms dry / ~5.9 ms rain every tick copying deltas, sealing rooms, and updating the CPU water mirror (`gpu.follow`, `gpu.submit_map`, `gpu.rooms`, `gpu.mirror`, `gpu.seal`, `gpu.settle`).*
- **What changes:** Step GPU water every 2nd world tick (10 Hz, `dt = 0.10 s`, 8 substeps on GPU — ~5.8 ms dry / ~8.8 ms rain on GPU, still hidden behind a 10-12 ms CPU bio leg!), or read back the CPU mirror every 2nd tick while GPU steps run continuously.
- **Stages removed/thinned:** `WaterLeg` CPU bookends excluding `Outlet` (`cubarium-water-gpu/src/leg.rs:206-331`, `cubarium-voxel/src/water/gpu.rs:96-463`: **3.9 ms dry / 5.9 ms rain**).
- **Estimated saving:** **1.8-2.0 ms/tick dry**, **2.8-3.0 ms/tick rain** (at 5 Hz mirror readback during 3x fast-forward: **2.8-3.0 ms dry / 4.3-4.5 ms rain**).
- **Player sees/loses:** Surface water updates at 10 Hz during 1x play (and **30 Hz during 3x fast-forward**!), smoothed visually by screen-space water shaders. (At 5 Hz in 1x, falling sheets look stepped — better reserved for 3x.)
- **Ecology shift:** Minimal — biology already reads a 1-tick-lagged water mirror, and walking route graphs only refresh water every 1.0 s (`route_water_every_s`).
- **12-min day:** Neutral.
- **Build size:** **3-5 days** (`cubarium-water-gpu`, `cubarium-voxel-sim`: lift `water_every > 1` guard in `water/gpu.rs:98-100`). **Certainty:** derived.

#### C6. Relax the 4 cue/scent fields (`FaunaField`) from 0.5 s to 2.0 s
- **What changes:** Change `UPDATE_TICKS` (`crates/cubarium-voxel-fauna/src/senses.rs:76`) from 10 (0.5 s) to 40 (2.0 s), staggered 1 field every 10 ticks, with scaled decay/diffusion.
- **Stages removed/thinned:** `FaunaField` (`step/field.rs:24-60`: **1.41-2.06 ms/tick**).
- **Estimated saving:** **1.0-1.5 ms/tick** (4x fewer updates -> ~0.35-0.50 ms). *(Overlaps A2: doing both drops `FaunaField` below 0.1 ms.)*
- **Player sees/loses:** Nothing visible.
- **Ecology shift:** Small — `fungal_half_life_s` is already 300 s; detritus and film fields have 2 s half-lives and would need exact exponential decay or 2-step diffusion to preserve scent reach. Moving animal trails update every 2 s instead of 0.5 s.
- **12-min day:** Neutral.
- **Build size:** **1 day** (`cubarium-voxel-fauna`: promote `UPDATE_TICKS` to a knob). **Certainty:** derived.

#### C7. Decouple `LiveGrid` plant/ground refresh to every 1-2 s (keep body lay at 20 Hz)
*An alternative to cutting `LiveGrid` outright (A1) if Wrysk wants to keep foliage/litter sight occlusion.*
- **What changes:** Refresh `LiveGrid`'s static plant and litter-pool bytes (`grid.diff_stands`, `grid.ground`, `grid.relay`) only once every 20-40 ticks (1-2 s) instead of every tick on every plant slice, while keeping `FaunaWindowLay` (`lay_bodies`, **0.09 ms**) every tick so live animals never lag.
- **Stages removed/thinned:** `FaunaWindowRead` (`live_grid.rs:585-654`: **2.44-4.26 ms/tick**).
- **Estimated saving:** **1.5-3.0 ms/tick** (batching 20-40 slices' dirty columns amortises the single-threaded strided column clears in `grid.relay`; overlaps A1 and C1).
- **Player sees/loses:** **Nothing** — foliage and litter piles change over minutes, so 1-2 s occlusion lag is invisible.
- **Ecology shift:** Essentially zero (animals stay 20 Hz).
- **12-min day:** Completely safe.
- **Build size:** **2-3 days** (`cubarium-voxel-fauna`, `cubarium-voxel-flora/src/touched.rs` raise `EPOCH_CAP`). **Certainty:** derived.

---

### D. Coarsen or sleep by place and attention

#### D1. Super-individuals (clusters of 4-6) or a density field for the tiny numerous species
*Gloss: A "super-individual" simulates one agent representing N = 4-6 real animals (eating N times as much, losing 1 when a predator catches one, drawn as N cosmetic followers). A "density field" drops individual agents altogether and stores a count per patch (as bellwing larvae already do in `larva.rs`), spawning cosmetic local critters near the camera.*
- **What changes:** On World 5, just three tiny species — **littershredders (271) + bellwings (252) + ripple-snails (220)** — are **743 of 1,258 bodies (59%)**, and adding **capgnawers (217)** makes **960 (76.3%)**. Replace those 3 (or 4) species with super-individuals ($N = 4\text{--}6$) or a per-patch density field.
- **Stages removed/thinned:** All per-body fauna passes (`FaunaObserve`, `FaunaReflex`, `FaunaAct`, `FaunaMaintenance`, `FaunaBirths`, `FaunaDeaths`, `FaunaSync` = ~9-11 ms total today), plus **eliminates the 730-adult bellwing boom spike** (which pushed ticks to 62 ms in `colony-sim.md`).
- **Estimated saving:**
  - *Super-individuals ($N = 4$ on shredders + snails + bellwings):* bodies 1,258 -> ~700 (-44%), 20 Hz bellwings 252 -> ~63 (-75%). Est. **3.5-5.0 ms/tick** today (**1.8-2.8 ms/tick** on top of C3/C4).
  - *Density field (same 3 species):* bodies 1,258 -> ~515 (-59%). Est. **5.0-7.5 ms/tick** today (**2.5-4.0 ms/tick** on top of C3/C4).
- **Player sees/loses:**
  - *Super-individuals:* Small critters move in loose pods of 4-6 sharing one temperament instead of solo wanderers.
  - *Density field:* You can no longer click, follow, or name an individual snail, shredder, or bellwing. The newly shipped fine littershredder rig (`design/art-direction/standing-picks.md`, "The littershredder", 2026-11-30) draws cosmetic critters sampled from local patch density rather than tracked individuals.
- **Ecology shift:** Significant — alters grazing patchiness, individual dispersal, and predator search/handling (a predator meeting a pod of 4 finds 4 meals together unless pods scatter on strike; density fields remove body-to-body chases for those prey).
- **12-min day:** **Helps** — faster boom-and-bust cycles (bellwing outbreaks, shredder surges) stay $O(\text{patches})$ instead of blowing up tick time during booms.
- **Build size:** **8-14 days** (super-individuals) or **12-18 days** (density field + cosmetic local critters) across `cubarium-voxel-fauna`, `cubarium`, `cubarium-gpu`. **Certainty:** derived (exact World 5 roster from `meta.json`; per-species CPU share unmeasured -> +/-30% uncertainty).

#### D2. Distance / attention LoD for off-camera and far-from-colony animals
*Note: Explicitly revisits Wrysk's 2026-10-18 leaning ("the camera decides drawing only", `design/sim-speed.md`, "What may change for speed"); listed here as an option for Wrysk's call in Section 5.*
- **What changes:** Step animals inside the camera view or within the colony's radius at full 20 Hz fidelity, while stepping animals far from both at 1-2 Hz using analytic travel along route edges and simplified patch-intake rates (RimWorld/Veloren-style off-screen simulation). Headless ecology studies keep a `camera_lod = false` switch.
- **Stages removed/thinned:** All per-body fauna stages (`FaunaObserve`, `FaunaReflex`, `FaunaAct`, `FaunaMaintenance`, `FaunaBirths`). On a 512x512 world at the new 139-voxel opening zoom (`CAM-ZOOM`), ~75-90% of animals are off-screen at any moment.
- **Estimated saving:** **4.5-7.5 ms/tick** today (**2.0-3.5 ms/tick** on top of C3/C4). Crucially, scales to **1024^2+ worlds** where >95% of animals are off-screen.
- **Player sees/loses:** Animals smoothly hand off to full 20 Hz as the camera pans over them, though an off-screen hunt was resolved statistically instead of voxel-by-voxel. World outcomes become slightly sensitive to where the player looks.
- **Ecology shift:** Risk of subtle bias between watched and unwatched zones unless the coarse intake/predation model is calibrated against full sim.
- **12-min day:** Neutral to helpful.
- **Build size:** **10-16 days** (`cubarium-voxel-fauna`, `cubarium-voxel-sim`, `cubarium-session`). **Certainty:** guess / derived upper bound.

#### D3. State-based sleep for asleep animals and dormant/nighttime flora tiles (camera-independent)
- **What changes:** Extend `WaterSleep`'s camera-independent sleep rule to biology: (1) move sleeping/stationary animals out of every-tick `FaunaMaintenance`/`FaunaAct`/`FaunaBirths`/`FaunaSync` loops into a 1 Hz sleep bucket (woken immediately by dawn, threat, hunger, or edit); (2) skip `Light`, `Drink`, `Grow`, and `Propagate` on nighttime photosynthetic tiles (`daylight == 0`), dry-season cured turf, and bare tiles.
- **Stages removed/thinned:** `FaunaMaintenance` + `FaunaAct` + `FaunaBirths` (~20-40% asleep by day, ~60-75% at night) and nighttime `FloraStep` (`Light` + `Drink` + `Grow` + `Propagate` ~7-8 ms during the 33% night window).
- **Estimated saving:** **1.5-2.5 ms/tick by day**, **5.0-8.0 ms/tick at night** and during dry-season dormancy. *(Improves average and night speed, not worst-case daytime peak.)*
- **Player sees/loses:** **Nothing** — 100% camera-independent and visually identical.
- **Ecology shift:** Zero if wake triggers cover all external events (threats, bites, rain, dawn, edits).
- **12-min day:** Neutral (night is 4 min of every 12-min day; dry season 1 day in 5-10).
- **Build size:** **5-8 days** (`cubarium-voxel-flora`, `cubarium-voxel-fauna`). **Certainty:** derived.

#### D4. Coarse ecological sites (2x2 = 0.25 m) under 0.125 m terrain and water
*Updated from `sim-voxel-2026-10-27.md` §2D ("Option D").*
- **What changes:** Keep terrain, walking, 0.125 m colonist digging, free water, and vines at 0.125 m, while keying `Ground` (litter/mineral/carrion/seed bank), stand sites, `groundcover_field`, cue fields, and `Soil` columns on 2x2-column (0.25 m) blocks per surface run.
- **Stages removed/thinned:** `FloraStep` minus vines (~11 ms), `FaunaField` (1.5-2.0 ms), `Settle` (1.6 ms), and `LiveGrid` (`grid.ground` + `grid.diff_stands`).
- **Estimated saving:** **5.0-8.0 ms/tick** alone (**2.0-3.5 ms/tick** stacked on top of A3 + C1).
- **Player sees/loses:** Terrain, stairs, digging, water, and animals stay sharp 0.125 m; turf patches, litter marks, and wet-soil shading resolve in 25 cm squares.
- **Ecology shift:** Narrow 12.5 cm wet strips merge unless split by surface run; per-site seed/establishment rates must normalise per m^2.
- **12-min day:** **Helps** (4x fewer sites to turn over).
- **Build size:** **8-12 days** (`cubarium-voxel`, `cubarium-voxel-flora`, `cubarium-voxel-fauna`; save schema bump). **Certainty:** derived.

---

## 3. Combined packages that reach (or approach) 3x on World 5

### Non-overlapping baseline budget (World 5, 12 threads, RTX 5090 GPU water)

To avoid double-counting overlapping timers, every package below is summed across the **seven serial buckets** of a World 5 tick (`1d14b0956` + `p2-probe-162129` + `PLANT-FINISH`):

1. `WaterLeg` CPU bookends: **5.35 ms dry / 7.68 ms rain** (`Outlet` 1.44 + GPU CPU bookends 3.91 / 6.11)
2. `Flora` serial (`prep` + `drink_close` + `finish` post-`PLANT-FINISH`): **~10.3 ms**
3. `Fauna` begin (`Terrain` + `Maintenance` + `Sync`): **~1.25 ms**
4. `Bio Reads` (`max(Flora_read ~3.5, Fauna_read ~9.3)`): **~9.3 ms** (`Field` 1.53 + `LiveGrid` 2.44 + `Remote` 0.46 + `Observe` 0.44 + `Reflex` 3.94 + `Light`/misc 0.49)
5. `Colony`: **0.27 ms**
6. `Fauna` finish (`Act` 2.34 + `Births` 0.72 + `Deaths` 0.08 + `Burrs` 0.09 + `Sync` 0.30): **~3.53 ms**
7. `Settle`: **1.76 ms**
- **Sum:** **31.76 ms dry / 34.09 ms steady rain** (matches measured 31.69 / 34.27 ms).

> **Critical reminder on the live app:** These totals are **headless**. Running the renderer beside the sim adds CPU contention (unmeasured on `HEAD` after `APP-SHARES`, estimated ~3-6 ms/tick), and at 3x (60 ticks/s) the renderer's own world-change encoder (`marks_stands` was 37-39 ms/tick on Nov 30 before `497e97a9b`) must be decoupled from the per-tick rate (e.g. updating slow plant/ground marks at 5-10 Hz, not 60 Hz) or it will throttle the app regardless of sim speed. For comfortable **in-app 3x**, target **~10-12 ms headless** (at 20 Hz) or **~22-25 ms headless** (at 10 Hz).

### Four packages, ranked from least player loss to most player loss

| Package | Stack of candidates | Est. headless tick (dry / rain) | Reaches 3x? (headless / in-app) | Rough build | What the player loses |
|---|---|---:|---|---|---|
| **1. Relaxed Clocks, Same World** *(20 Hz)* | **C1** (8-10 s plants) + **A3** (sliced groundcover field) + **C2** (1 s `lake_drain`) + **C4** (1 Hz maint/births/deaths) + **C6** (2 s cue fields) + **C7** (1-2 s `LiveGrid` plant refresh) + **A6** (incremental edit invalidation) | **~14.7 ms / ~16.9 ms** *(3.4x / 3.0x)* | **Yes dry** (borderline rain); **tight in-app** (leaves only ~2 ms for renderer contention) | 14-22 days | **Almost nothing.** 20 Hz motion, water, hunts, foliage occlusion, and every individual animal stay intact. Groundcover look is already approved; plants step every 8-10 s instead of 2 s. |
| **2. Decoupled World + Lean Senses** *(20 Hz — best balance for World 5)* | **Package 1** + **A1** (drop `LiveGrid` foliage/pool occlusion; replaces C7) + **C3** (calm animals decide 1-2 Hz, alert stays 4-20 Hz) + **C5** (GPU water CPU mirror at 10 Hz, or 10 Hz in 3x via B3) | **~10.3 ms / ~11.4 ms** *(4.9x / 4.4x)* | **Yes — dry, rain, AND in-app** (~5-6 ms headroom under 16.7 ms!) | 22-34 days | Animals see through bushes/trees/litter (not cliffs or water); calm small critters turn 0.5-1 s more slowly; water mirror updates at 10 Hz (30 Hz visual rate during 3x!). Still 20 Hz, still every individual animal. |
| **3. 10 Hz World + Relaxed Clocks** *(10 Hz; 3x = 33.3 ms)* | **B1** (10 Hz global tick) + **C1** (8-10 s plants) + **A3** (sliced groundcover) + **C2** (1 s `lake_drain`) + **C4** (1 Hz maint/births/deaths) | **~24.3 ms / ~27.0 ms** per 10 Hz tick *(4.1x / 3.7x)* | **Yes — dry, rain, AND in-app** (~6-9 ms headroom under 33.3 ms!) | 25-38 days | Keeps foliage occlusion and 100% individual animals, **but** adds 100 ms edit/display latency, slows waterfalls unless fall doubles substeps, nudges bellwing/seedporter strike timing, breaks saves, and touches ~90 `DT`/`TICK_HZ` sites. |
| **4. Scale to 1024^2 & Big Colonies** *(20 Hz)* | **Package 2** + **D1** (super-individuals or density field for shredders/snails/bellwings) *or* **D2** (off-camera/far-from-colony animal LoD) + **D4** (2x2 coarse ecological sites) | **~6.5-8.0 ms / ~7.5-9.0 ms** *(6-7.5x)* | **Yes, with huge headroom** for 100 colonists, bellwing booms, and 1024^2 maps | 40-60 days | Small species stop being individually persistent (D1) *or* off-screen ecology runs coarsely (D2), and turf/litter/soil coarsen to 25 cm squares (D4). |

**Bucket arithmetic for Package 1 (dry / rain):** `WaterLeg` 3.4 / 5.6 + `Flora` serial 2.0 + `Fauna` begin 0.25 + `Bio Reads` 5.7 (`Field` 0.4 + `LiveGrid` 0.8 + `Remote` 0.46 + `Observe` 0.44 + `Reflex` 3.6) + `Colony` 0.27 + `Fauna` finish 2.65 (`Act` 2.34 + 1 Hz rest 0.31) + `Settle` 0.40 = **14.67 ms dry / 16.87 ms rain**.

**Bucket arithmetic for Package 2 (dry / rain):** `WaterLeg` 1.7 / 2.8 (C2 + C5) + `Flora` serial 2.0 + `Fauna` begin 0.25 + `Bio Reads` 3.0 (`Field` 0.4 + terrain/bins 0.3 + `Remote` 0.25 + `Observe` 0.25 + `Reflex` 1.8) + `Colony` 0.27 + `Fauna` finish 2.65 + `Settle` 0.40 = **10.27 ms dry / 11.37 ms rain**.

**Why 5 Hz (`B2`) is not a recommended package:** Without C1, 5 Hz still does 4x flora work per tick (~70-85 ms) and misses 3x; *with* C1, staying at 20 Hz (Package 2) already hits ~10.3 ms (~4.9x) without breaking predator strikes, bellwing flight stability, waterfalls, or close-up turning.

---

## 4. One batched measurement to confirm or kill the top candidates

**Goal:** Test the biggest levers and measure the real live-app headroom in **one single labd job (~8-10 minutes wall time)** with **zero new code**, using existing binaries (`gpu_water_probe`, `crates/cubarium/examples/gpu_water_probe.rs:9-12`; `app_tick`, `crates/cubarium/examples/app_tick.rs:14-18`) and existing admitted `set=` knobs (`crates/cubarium/examples/bench_knobs/mod.rs:8-74`, `crates/cubarium-voxel/src/world.rs:2436-2446`). **Do not run this here.**

- **World:** Copy `/build/scratch/PLAY-FIXES/save/World 5 (autosave)` (tick 168,841, 512 x 256 x 512, 1,258 animals, 167,123 stands) to a scratch dir for the job.
- **Execution:** Sequential arms inside one job on the exclusive RTX 5090 timing lane (`CUBARIUM_GPU=5090 CUBARIUM_WATER_GPU=on`), each headless arm pinned to one L3 group via `scripts/run-study.py --slot 0` with `threads=12 warm_ticks=400 ticks=1200 window=200`.

| # | Arm | Harness & exact existing knobs/flags | Candidate tested | Pre-registered expectation (mean ms/tick) & kill/confirm rule |
|---|---|---|---|---|
| 1 | `base_dry` | `gpu_water_probe ... backend=gpu rain=dry` | Baseline (`HEAD`) | **~32-35 ms** (may be slightly higher than Nov 30's 31.7 ms at tick 168,841 after `TURF-FIX`). |
| 2 | `base_rain` | `gpu_water_probe ... backend=gpu rain=steady` | Rain baseline | **~35-38 ms** (`WaterLeg` +2.2-3.0 ms over `base_dry`). |
| 3 | `flora_10s` | `gpu_water_probe ... rain=dry set=flora.step_every=200 set=flora.plant_slices=200` | **C1** (10 s plant clock) | **Expect ~21-24 ms** (**-9.5 to -11.5 ms** vs `base_dry`: `FloraStep` ~13.5->~4.0, `Settle` ~1.7->~0.4, `FaunaWindowRead` drops 1-2 ms). **Kill/revise C1** if saving is <6 ms (means fixed per-tick slice overhead dominates). |
| 4 | `no_lake_drain` | `gpu_water_probe ... rain=dry set=world.lake_drain_m2_per_s=0` | **C2** upper bound (1 s / GPU `lake_drain`) | **Expect ~29.5-32.5 ms** (**-1.8 to -2.5 ms**: `Outlet` 1.5->~0.0, `gpu.follow` drops ~0.4-0.9 ms). **Confirm C2** if delta >= 1.5 ms. |
| 5 | `slow_fauna_knobs` | `gpu_water_probe ... rain=dry set=fauna.perception.remote_hz=1.0 set=fauna.teachers.route_water_every_s=4.0 set=fauna.maps.forage_safety_refresh_s=60.0 set=fauna.maps.water_film_every_s=8.0 set=fauna.life.gut_void_s=120.0 set=fauna.founders.bellwing.larva.step_s=40.0` | Existing fauna cadence knobs | **Expect -0.5 to -1.2 ms** (`FaunaRemote` 0.46->~0.12, `maps.water`/`forage` down). Confirms that existing fauna cadence knobs alone are small and that `CONTROLLER_PERIOD_S` (C3), `LiveGrid` (A1/C7), `Maint`/`Births` (C4), and `FaunaField` (A2/C6) carry the real fauna time. |
| 6 | `water_2sub_slow60` | `gpu_water_probe ... rain=dry set=world.water_substeps=2 set=world.slow_water_every=60` | GPU water floor check | **Expect -0.1 to -0.5 ms** (proves GPU compute is already hidden behind bio and that CPU mirror/readback [C5] + `Outlet` [C2], not GPU substeps, is the water bottleneck). |
| 7 | `combined_zero_code` | `gpu_water_probe ... rain=dry` + Arms 3 + 4 + 5 knobs + `per_tick=1` on last window (`ticks=200` extra or single 1200-tick run with `per_tick=1` off then 200-tick `per_tick=1` tail) | **C1 + C2 + existing fauna knobs** together | **Expect ~18.5-21.5 ms** (**-12 to -14 ms** total, zero code!), exposing the exact remaining floor (`LiveGrid`, `FaunaReflex`, `FaunaAct`, `FaunaField`, `FaunaMaintenance`, `WaterLeg` CPU bookends) and p95 spikes. |
| 8 | `base_dry_end` | `gpu_water_probe ... backend=gpu rain=dry` | Drift / noise bracket | Within ~2-5% of `base_dry`; if wider, host load contaminated the run. |
| 9 | `app_live_orbit` | `app_tick --save DIR --scratch TMP --width 2560 --height 1440 --warm 15 --ticks 600 --orbit 12 --weather clear` | **Live-app contention & encoder on `HEAD`** | Measures current `tick_wall_ms`, `step_ms`, `encoder` (`marks_stands`), and `feed_cpu` after `APP-SHARES` + `497e97a9b`. Tells us exact headless target needed for 16.7 ms in-app. |

- **Estimated wall time:** 8 `gpu_water_probe` arms (~45-55 s each including 400 warm + 1,200 measured ticks + 1 s load) = **~6.5 min**, plus 1 `app_tick` arm (~45 s) = **~7.5-8.5 minutes** (plus build if not already cached).
- **Two items this zero-code batch cannot measure directly** (would need tiny follow-up code only if Wrysk wants them):
  - **A3 (`groundcover_field`)** is not a `set=` knob (`flora/src/lib.rs:3937`) and needs a freshly founded or converted save;
  - **C3 (decision period)**, **C6 (`FaunaField` `UPDATE_TICKS`)**, and **A1 (no `LiveGrid`)** are compile-time constants today (`manifest.rs:1265`, `senses.rs:76`) and need ~20 LOC of probe knobs to time directly.

---

## 5. Questions only Wrysk can answer

Each is a real choice about what the game may lose.

1. **Fast-forward vs 1x fidelity:** May 2x/3x fast-forward run coarser rules than 1x (for example, GPU water updating every 2nd tick and calm animals deciding more slowly only while fast-forwarding), or should 1x and 3x run the exact same simulation?
2. **Sight through plants and litter:** May animals see prey, predators, and browse *through* bushes, tree canopies, and litter piles (keeping terrain cliffs, caves, and water solid to sight)? Cutting `LiveGrid` foliage/pool occlusion is worth ~2.2-3.9 ms/tick and 67 MB of RAM.
3. **Calm animal reaction speed:** May calm, non-alert animals (wandering shredders, snails, capgnawers, peacefully grazing herds) decide every 0.5-1.0 s instead of 0.25 s, while alert, fleeing, hunting, and striking animals stay at 0.25 s (and bellwings at 0.05 s)? Worth ~2.0-3.5 ms/tick.
4. **Slower plant clock + groundcover carpet:** Is an 8-10 s plant step (~15-20 game-minutes under the planned 12-minute day) plus enabling `groundcover_field` by default acceptable? Together those are the single biggest near-zero-loss lever (~10-12 ms/tick) and can be tested first.
5. **Individual small critters vs clusters or density fields:** For the ~740-960 tiny animals (littershredders, ripple-snails, bellwings, optionally capgnawers), must every single one remain a tracked individual (including the new fine littershredder rig), or may they become small pods of 4-6 ("super-individuals") or a per-patch density field with cosmetic local critters?
6. **Camera/colony attention LoD:** On large worlds (512^2 and especially 1024^2+), may animals far from both the camera and the colony be stepped coarsely (revisiting the 2026-10-18 "camera decides drawing only" leaning for live play, while keeping full camera-independent mode for ecology studies)?
