---
design_status: exploration
last_reviewed: 2026-12-14
decision_refs: []
---

# Cubarium simulation engine audit, 12 December 2026

## Where the game stands, 13 December

**On the game's own water path the tick takes 28.7 ms on the 1× and 2× plant clock and 21.8 ms on the 3× clock.** The budgets are 25 and 16.67 ms. Labd `1213-092701-sim-bench-gpu-672fa2f4-6-1528` ran main `672fa2f46` on the desktop with GPU water on the RTX 5090, ten simulation threads on the 32 MiB L3 group, the day-12 world, 120 warm and 480 measured ticks, dry. The game was running on the same machine and disturbed the second control, so read the first control and the 3× arm.

| Plant period | Mean | p50 | p95 | p99 | FloraStep | FaunaStep | WaterLeg |
|---|---:|---:|---:|---:|---:|---:|---:|
| 40, first control | 28.72 | 28.54 | 33.90 | 36.56 | 19.82 | 11.02 | 1.63 |
| 120 | 21.77 | 21.46 | 27.42 | 30.36 | 11.33 | 9.45 | 1.62 |
| 40, second control (disturbed) | 35.78 | 31.31 | 68.84 | 123.77 | 25.07 | 13.33 | 2.01 |

The first job of the original diagnosis used the same L3 group and measured 39.53 and 38.02 ms. FloraStep and FaunaStep overlap during the reads, so they do not add.

**1× holds in play on the desktop.** After both simulation merges, a moving 1440p traced Godot orbit on the day-12 forest held 19.95 ticks/s on the 5090, dry and in rain (commit `2522ea171`, job `1212-185005-rp-appweave-1f24`). The 12 ticks/s captures further down are the renderer of that morning.

**The Eidolon times in the two sections below are comparisons only.** With CPU water the water leg runs beside the plants and animals, eight workers each on one six-core group, and takes 31.6 ms by itself. In the game the GPU steps the water, and the whole plant and animal leg runs alone on the schedule's thread between the submit and the readback ([`sys_water_in_place`](../../crates/cubarium-voxel-sim/src/lib.rs)). The old/new/old savings stand. The readings against a budget do not: "another 54% for 3×" and "the 52.08 ms loop exceeds 1×" describe that bench. Once the plant and animal leg drops below the water leg, that bench stops seeing further gains at all.

**Eidolon can now time the leg as the game runs it.** `scripts/sim-bench/submit.py --in-place` sets `CUBARIUM_OVERLAP_INPLACE=1`: plants and animals first, then the CPU water. Read `no_water`, the mean less `WaterLeg`. On main it gave 27.57 ms at period 40 and 20.72 at 120, against 27.09 and 20.15 for the desktop's mean less its water leg. `--fine` adds the fine clocks and one record a tick.

### Where a tick goes now

Eidolon, main `672fa2f46`, eight threads, fine clocks on, the water held to one thread so the leg ran nearly alone (labd `1213-094150-sim-bioleg-672fa2f4-7fb1`). Wall ms a tick on the schedule's thread, in tick order.

| Stage | Period 40 | Period 120 |
|---|---:|---:|
| Drinking fields, before the leg | 2.67 | 2.66 |
| Plant begin | 3.74 | 2.23 |
| Animal begin | 1.14 | 1.02 |
| Reads side by side | 9.63 | 7.47 |
| ↳ plant read | 8.61 | 3.67 |
| ↳ animal read | 9.02 | 7.44 |
| Plant finish | 10.15 | 6.87 |
| Animal finish | 2.77 | 2.70 |
| Leg, plant begin to animal finish | 27.66 | 20.38 |

- **On the 3× clock the animals set the read.** Their read was the longer one on 471 of 480 ticks, and the plant side waited 3.8 ms for it. At period 40 the two are level.
- **About 17 ms a tick barely moves with the plant clock**: the drinking fields 2.7, the animal read 7.4 to 9.0, the seed bank 1.5 to 2.0, propagation 2.5 to 3.8, the animal finish 2.7.
- Inside the animal read at 40 / 120: warming the shared cues 3.0 / 1.9 (light and nectar beacons 1.74 / 1.01, maps 0.94 / 0.56, routes 0.37 / 0.33), the sight windows about 1.9 (remote senses 0.5, the sight grid 0.85 / 0.74, blooms 0.38 / 0.25), then the decisions.
- Inside the plant finish at 40 / 120: propagation 3.77 / 2.51 (its plan 2.74 / 2.01: donors 1.42 / 0.96, spores 1.32 / 1.05 for about 220 candidate faces and 7 to 9 ms of worker time), seed bank 1.52 / 2.01, crowns 1.97 / 0.74, cover growth 1.21 / 0.85.
- The 11 bellwings used 0.47 and 0.46 worker-ms a tick over observe, decide, motion and serial body: 3.6% and 4.1% of FaunaStep (12.93 and 11.16 ms).

### First cut on the game's path

**Warming the drinking fields beside the plants' start saves 2.05 ms at period 40 and 1.14 ms at 120.** The recheck of about 19,900 route faces a tick ran alone before the leg. It reads the world's water and writes only the animals' drinking fields, so it now runs beside the plant begin when the tick runs in place (`ca47eeb28`, on main with merge `a9657a2de`; the full suite passed, and seven independent tests hold the four tick paths to the same fields, animals and water). Eidolon, in place, old/new/old, mean less water leg:

| Plant period | Controls | New | Saved |
|---|---:|---:|---:|
| 40 | 27.58 / 27.56 | 25.52 | 2.05 ms (7.4%) |
| 120 | 20.67 / 20.77 | 19.58 | 1.14 ms (5.5%) |

Labd `1213-095705-sim-bench-f1289fa5-ca47e-bfba` and `1213-095713-sim-bench-f1289fa5-ca47e-6bf3`. At 120 the plant begin is shorter than the recheck, so the recheck now sets that stage.

### Second to sixth cuts

All are on main, each with an independent test pass and the full suite. Eidolon, in place, old/new/old, mean less water leg, 120 warm ticks:

| Cut | Merge | Period 40 | Period 120 |
|---|---|---:|---:|
| Spore landing checks skip the sky ray for a face shut at any sky | `c0ed9a338` | 26.08 → 25.10, 0.97 ms | 20.15 → 19.58, 0.58 ms |
| The animals' shared caches refresh side by side | `68590026c` | 25.44 → 24.76, 0.68 ms | 19.46 → 18.67, 0.79 ms |
| A newcomer's canopy is read only from the stands that can reach it | `01869620e` | 24.51 → 23.47, 1.04 ms | 18.69 → 17.48, 1.21 ms |
| The drinking recheck reads its faces on the pool | `8a42c5718` | 23.47 → 23.10, 0.37 ms | 17.48 → 16.14, 1.33 ms |
| A hunter remembers its route searches from where it stands | `95da1ca31` | 23.71 → 22.96, 0.76 ms (controls 1.06 apart) | 16.17 → 15.79, 0.38 ms |

- **Spores.** A cold sky ray was about 40 of a glowcap face's 46 µs, and nine faces in ten fail on their substrate whatever the sky. Darkness only opens gates, so the face is read at its darkest first and the ray is cast only if it passes there. Verdicts and landings are unchanged: an independent sweep held 27,840 species and face pairs to the full gates. The first version saved nothing. The serial sweep reads about one planned landing in five again, after litter falls near it, and it cast the rays the plan had skipped. It now reads them the plan's way.
- **Animal caches.** Beacons, the flowers' heads, the sight grid, and the route graphs followed by the ripple-snail's water map are four jobs on the pool, before the animals observe. `FaunaStep` fell 1.46 and 0.91 ms. The tick gained less than that: at period 40 the plant read is the longer side, and at 120 the plant read's drink rose 0.4 ms beside the new jobs. Per-tick digests of the old and the new order match, and one thread agrees with several every tick.
- **Canopy.** A runner's search spent 16 of its 22 µs asking whether a daughter would have light under the canopy. Each ask walked about 1,280 stands in a window as wide as the widest crown; about 48 were near enough by their own species' crown. Stands beyond their own species' reach are now skipped, and whole columns through species bits kept in the column index: 42 → 6 µs an ask, the light the same to the bit against an oracle with no window. The seed bank's germinations ask the same question and gained more than the runners did. In a settled world the cut is 0.60 ms at period 40. It landed after the 5090 run below.
- **Drinking.** Each tick about 19,900 faces near changed water are rechecked for a drinkable source, and about 550 change. The time was the reads themselves (55%) and a hash set of faces already seen (13%); a finer change record would not have helped, because most rechecked faces are real banks where the water moves. The pass now lists the unseen faces with a bitset, reads them from the frozen world on the pool, and applies the answers in the listed order: 3.13 → 1.46 ms a tick dry and 2.7 → 1.76 in steady rain, the same faces and the same field at any thread count. The gain shows where the plant begin beside it is short: 1.33 ms at period 120 dry and 0.79 in rain, 0.37 at period 40 dry and nothing in rain.
- **Patrol.** The lanternjaws' patrol rule read as 12 ms of work every five ticks on both worlds, and looked like decisions that did not spread over the workers. It was one animal on each world repeating one search at every decision: on Wrysk's world a flower pick that grew 115,000 route nodes to settle a flower 4.4 m away (5 to 10 ms), on the day-12 world a carcass proved out of reach each time (4 to 15 ms). One decision cannot be split, so it set that tick's animal read. Each hunter now remembers up to eight flower picks and eight meal searches under its start (the route graph, the start node, the walk's steps), and a new start drops them. The heavy tick's decide pass fell from 8.0 to 3.1 ms on Wrysk's world and from 5.4 to 2.1 on the day-12 world; on Wrysk's world the leg's p95 fell from 24.2 to 20.4 ms and its mean by 1.1. The same decisions, held by an independent run with the memory against one with fresh searches.

### The timing starts cold

**A timing taken soon after a load overstates the tick by about 1.6 ms at period 40.** The world's sky memo ([`SkyMemo`](../../crates/cubarium-voxel/src/world.rs)) fills as faces are asked and is emptied whole by a load and by any change of terrain. With 120 warm ticks it is still nearly empty. Same commit (`918411bd7`), fine clocks on, in place on Eidolon: 26.1 ms less water after 120 warm ticks, 24.4 after 2,400. The drop is spore planning 0.9, the animals' decisions 0.9, the seed bank 0.4 and the drinking fields 0.4. The world also moved in those 2,280 ticks (166 spore faces a tick against 236), so not all of it is the memo.

- Every figure above this heading was taken after 120 warm ticks. For a statement against a budget, warm for 2,400.
- In a settled world the spore cut is worth 0.3 to 0.6 ms at period 40, not 0.97.
- A colony that digs or builds empties the memo at each edit, so the cold figures are also what a busy colony pays. No number here has a colony in it.

### The cuts on the 5090

**With GPU water the tick is now 23.6 ms on the 1× and 2× plant clock and 19.4 ms on the 3× clock.** Labd `1213-122552-sim-bench-gpu-672fa2f4-6-07b5`: the desktop's RTX 5090 in its exclusive timing phase, ten simulation threads, 600 warm and 480 measured ticks, dry, old main against main with all three cuts. The desktop was busy throughout (load average 11 to 15).

| Arm | Mean | p50 | p95 | p99 |
|---|---:|---:|---:|---:|
| `672fa2f46`, period 40, first control | 26.89 | 26.38 | 32.54 | 38.75 |
| `68590026c`, period 40 | 23.61 | 23.34 | 28.48 | 33.62 |
| `68590026c`, period 120 | 19.38 | 19.15 | 25.03 | 29.74 |
| `672fa2f46`, period 40, second control | 27.57 | 26.96 | 33.24 | 40.81 |

The three cuts take 3.6 ms off the tick at period 40, which is what the separate Eidolon timings sum to. Period 120 had no control in this job; the morning's run read 21.77 ms there after a shorter warm.

**With all five cuts the tick is 24.1 ms at period 40 and 18.3 ms at period 120, on a busier desktop.** Labd `1213-145739-sim-bench-gpu-68590026-8-5dc6`, the same card, threads, warm and world, the three-cut commit as the control:

| Arm | Mean | p50 | p95 | p99 |
|---|---:|---:|---:|---:|
| `68590026c`, period 40, first control | 26.31 | 26.00 | 32.20 | 36.55 |
| `8a42c5718`, period 40 | 24.12 | 23.63 | 29.06 | 34.50 |
| `8a42c5718`, period 120 | 18.26 | 17.70 | 24.32 | 29.61 |
| `68590026c`, period 40, second control | 25.38 | 25.00 | 31.09 | 33.74 |

The fourth and fifth cuts take 1.7 ms off at period 40 against this job's controls. The controls themselves read 2.2 ms slower than the same commit did three hours earlier (25.85 against 23.61), with the desktop's load a little higher, so two jobs on the desktop do not compare closer than about 2 ms: read each job against its own controls.

### The world in play

**Wrysk's own world is lighter than the timing world on the mean, and has three hitches the timing world hides or lacks.** A copy of "World 6 kept" (day 8, 225,000 plants, about 1,090 animals with two Veilhounds and a colony of 57) is the fixture `runs/sim-bench/fixtures/world6-day8-103347`. Main `8a42c5718` on Eidolon, in place, 600 warm ticks, fine clocks on (labd `1213-145956-sim-bench-8a42c571-8a42c-1ec3`), plant and animal leg in ms:

| Plant period | Mean less water | p50 | p95 | p99 | Max |
|---|---:|---:|---:|---:|---:|
| 40 | 18.6 | 16.7 | 24.1 | 25.8 | 69.8 |
| 120 | 14.1 | 12.1 | 20.1 | 21.9 | 63.7 |

The day-12 timing world reads 23.1 and 16.1 on the same commit. On Wrysk's world the animals' read is the longer of the two reads at both clocks, and the long ticks are all the animals':

1. **The lanternjaws' patrol, one tick in five.** About 82 lanternjaws decide where to steer on the same one or two ticks of every five, about 145 µs a decision and 12 ms in all per five ticks, on both worlds. On Wrysk's world the decisions do not spread over the workers: the observe pass is 7.9 ms on that tick against 1.0 to 2.1 on the others, and the leg 23.1 ms against 16.1 to 16.6. On the timing world they spread about 2.4 ways on 8 threads (5.4 ms). It was one lanternjaw repeating one search, and the sixth cut (above, on main) removes it.
2. **The colony's survey, every 200 ticks: 10 ms.** The rule `colony` reads its scene (owners 2.7 ms, reads 2.2, territories 1.0) and its budget (1.4) for 57 bodies over 178,000 faces, on one thread in the animal finish.
3. **One tick of 53 ms** in the 480 measured: the rimling pods lifting. The pods' own step runs every 40 ticks in the births step, and on that tick 19 of the world's 21 pods lifted at once. Each lift searches for hosts within 5 m and found about 2,400 candidates, 2.7 ms a search on one thread: reading the vines' faces was 41 ms of the tick and the stands 10. Timed with four timers on branch `births-timers` (`9495f21ec`, labd `1213-161439-sim-bench-9495f21e-9495f-4dc4`), then split by the worker's own runs. I named the nesting step from the code, and then the soil egg bank from the first timers; both were wrong. The egg bank's step costs 0.02 ms and does not run on that tick.
4. **The nesting lineages' step, every 200 ticks: 7.4 ms** (the bellwings' patches; counting the flowers takes 1.4 of it), also on one thread in the births step.

**Seventh cut: hitches 2 to 4 are shortened** (main `c410ce357`). Eidolon, in place, Wrysk's world, 960 ticks, old/new/old (labd `1213-174729-sim-bench-9495f21e-03bae-4b16`, without the sixth cut):

| | Before, ms | After, ms |
|---|---:|---:|
| The pods' lift tick: births step | 53.2 | 8.2 |
| ↳ that tick's plant-and-animal leg | 69.9 | 24.8 |
| The colony's survey: the rule | 10.2 | 7.0 |
| The nesting step | 7.4 | 2.5 |
| Slowest leg of the 960 | 69.9 | 33.5 |
| Leg, p99 | 26.9 | 25.5 |
| Mean less water | 18.68 | 18.45 |

- **Pods.** The lifts the step is sure of are searched on the pool before the loop, against the plants as the step begins, once for each distinct point. At a pod's turn its search is brought up to date by reading again only the stands and vines that feeding earlier in the step took leaf from. A vine's faces are indexed once a step. A patch of groundcover eaten, or one thread, means a search made at the turn as before.
- **Nesting.** The flower units and each unit's patch radius are read on the pool; the pass that hands out patches stays in unit order on one thread.
- **Colony.** The survey reads the plants once and the budget later in the same step uses those reads; the crowned-tree scans and the guard targets run on the pool.
- **Same world.** Debug builds compare every kept or read-ahead result with a read made at the point of use (`85cf4e4e2`). The same checks forced on in a release build ran 1,080 ticks on Wrysk's world and on the day-12 world and never fired (labd `1213-175258-sim-bench-c70df65f-0f954-b7c2`, `1213-175304-sim-bench-c70df65f-0f954-d00f`); on the day-12 world only the colony's checks ran. All 56 repeatable per-tick work counters match old against new on the 960 ticks. The independent pass holds the rewritten host search to a copy of the old one, to the bit, and each of the three steps to the same world at 1, 2 and 8 threads.
- **Short of the aim.** I asked for 2 ms a step; the pod tick is 8.2 ms (5.8 of it the searches ahead), the survey 7.0 and nesting 2.5. More for the pods needs a nearest-face lookup by cell in place of a scan of the vine's faces; more for the colony needs its territory pass on the pool and is a package of its own.
- **The next hitch** is a rebuild of the fliers' open-air ledges, 15 ms on one tick of the 960 (`warm.open_air_ledges` in [`controllers.rs`](../../crates/cubarium-voxel-fauna/src/step/controllers.rs)).

The hunters' waypoint rebuild listed in `design/tasks/performance.md` did not show in this window: the rule clocks `pack` and `serial` are near zero. The window is 54 seconds of one midday, so two Veilhounds that did not hunt in it prove nothing about a hunt; that still needs a window with one.

**On the 5090 with GPU water the simulation alone fits both speeds on this world.** Labd `1213-160028-sim-bench-gpu-8a42c571-f-7502`, exclusive timing phase, ten threads, 600 warm ticks, desktop load 15 to 23:

| Arm | Mean | p50 | p95 | p99 | Max |
|---|---:|---:|---:|---:|---:|
| Main `8a42c5718`, period 40, two controls | 18.75, 19.64 | 17.68, 18.49 | 24.97, 26.48 | 27.39, 28.90 | 75.0, 91.8 |
| With the sixth cut, period 40 | 17.43 | 16.93 | 21.43 | 25.28 | 74.5 |
| With the sixth cut, period 120 | 13.17 | 12.70 | 17.52 | 23.19 | 68.6 |

**In the app it does not yet: 28.6 ticks/s of 40 at 2× and 43.9 of 60 at 3×.** The renderer thread ran its in-app probe on the same world and card (labd `1213-161402-world6-5090-speeds-1196`, main without the sixth cut, 2560×1440, Smooth at 100%, the camera orbiting, 30-second windows):

| Speed | Ticks/s | Pictures/s | Tick, ms | Step, ms | Copy for the renderer, ms |
|---|---:|---:|---:|---:|---:|
| 1 | 20.0 | 56.1 | 50.0, paced | 28.2 | 4.1 |
| 2 | 28.6 | 51.2 | 35.0 | 30.9 | 3.1 |
| 3 | 43.9 | 57.7 | 22.8 | 19.8 | 2.0 |

The step is about half as long again in the app as alone (plants 18.4 ms against 12.1, animals 13.9 against 9.3 at speed 1), in every phase alike. There the simulation's pool has twelve threads on six cores and shares them with the picture side's helpers; alone it had ten threads on eight cores. So a millisecond cut from the step alone is worth about one and a half in the app, and the rest of the gap is the shared cores, which the renderer thread is working on (the fine models' and vines' lists move off the simulation's cores).

### The plant clock at 2×

**Plants now step every 80 ticks at 2×, where they stepped every 40** (Wrysk, 13 December; main `147119d38`). The game already ran the plants every 120 ticks at 3×, so a plant was refreshed every 2 real seconds at 1× and at 3× but every second at 2×, and in the app at 2× the plants were 20 of the step's 31 ms. Eidolon, in place, main `ea8eccb03`, tick less the water leg:

| World | Period 40 | Period 80 | Period 120 |
|---|---:|---:|---:|
| Wrysk's | 17.54 | 14.29 | 13.05 |
| Day 12 | 22.00 | 16.59 | 14.85 |

A world saved before the change holds 40 and takes 80 when it loads; a config that names a value keeps it. Every figure above this section that says "the 1× and 2× plant clock" or "period 40" is the old 2× clock, and is still the 1× clock. **In the app 2× now runs at 37 to 39 ticks/s of 40 on Wrysk's world, where it ran at 28.6.** The renderer thread reran its probe on the 5090 with main `536c49ce2`, which has the 80-tick clock and the sixth cut (run folder `/build/scratch/VEG-3070/world6-5090-speeds/run`; same picture settings as the run above, labd's CPUs 8-15 and 24-31, one 30-second window an arm):

| Speed | Ticks/s | Pictures/s | Tick, ms | Step, ms | Plants, ms | Animals, ms | Before: ticks/s, step |
|---|---:|---:|---:|---:|---:|---:|---|
| 1 | 20.0 | 58.5 | 50.0, paced | 25.1 | 16.9 | 12.0 | 20.0, 28.2 |
| 2 | 38.7 | 55.5 | 25.8 | 21.1 | 12.1 | 11.8 | 28.6, 30.9 |
| 2, a second run | 36.7 | 54.4 | 27.3 | 23.2 | 13.2 | 13.2 | |
| 3 | 44.7 | 57.0 | 22.4 | 19.3 | 9.9 | 11.5 | 43.9, 19.8 |

At 2× the plants' step fell from 20.1 to 12.1 ms (the clock) and the animals' senses from 8.4 to 5.3 ms (the sixth cut). The second run at 2× was meant as a control at the old clock and is not one: the phases that follow the plant period are the same in both runs (crowns 1.0 and 1.1 ms against 2.2 at period 40, light 2.7 and 3.0 against 5.2). A period of exactly 40 set on a world saved before the change counts as the retired default and moves to 80 with it. So the two runs are two samples of the same setting, about 10 % apart. 3× barely moved: its plant clock did not change, and its step is 19.3 ms against the 16.67 it needs.

### What is left for 2× and 3×

**2× is met on the mean with the simulation alone: 24.1 ms against 25 on a busy desktop, 23.6 or better on a quieter one.** Its p95 is 29 ms, so one tick in ten or so still runs long. **3× is 1.6 ms away** on the timing world: 18.3 ms against 16.67. Wrysk's own world is lighter and fits both speeds with the simulation alone (13.2 ms on the 3× clock), but not yet in the app, where the step runs about half as long again: see "The world in play". In play, after the 80-tick clock and the sixth cut, the tick is 25.8 to 27.3 ms against 25 at 2× (37 to 39 ticks/s of 40) and 22.4 against 16.67 at 3× (44.7 of 60): see "The plant clock at 2×".

**That is the simulation alone, on the desktop.** In the app the step shares its cores with the renderer's helpers. On 13 December the renderer thread measured the game at 8.5 to 12 ticks/s at 1× on the RTX 3070 machine (Ryzen 5 5600, the simulation on four cores) in this same forest. 1× holds in play on the desktop only.

**On that machine the tick itself must come down by about a quarter for 1×.** The probe reads 38.4 to 38.8 ms a tick less the water leg (main `68590026c` in place on its CPU at four threads, 600 warm ticks, fine clocks on, labd `1213-122736-sim-bench-68590026-68590-3b5f`). In the app it is longer. The renderer thread's run on `286017187` with every render helper switched off still measured a 53.7 ms step (the water leg 5.9 of it) and a 10.5 ms snapshot hook: 15.2 ticks/s. With the helpers on, the step is 76.8 ms and the rate 10.9. A 50 ms tick there needs the step near 40 ms and the hook under 10. The probe's stages at period 40, wall ms:

| Stage | Wardian, 4 threads | Eidolon, 8 threads, settled |
|---|---:|---:|
| Plant begin, with the drinking fields beside it | 4.97 | 3.28 |
| Animal begin | 1.54 | 0.95 |
| Reads side by side | 14.31 | 8.26 |
| ↳ plant read | 14.11 | 7.58 |
| ↳ animal read | 10.54 | 7.41 |
| Plant finish | 12.30 | 7.93 |
| Animal finish | 3.88 | 2.85 |

The plants set every long stage there: begin, read and finish are 31.6 of the leg's 37.2 ms. The Eidolon column is main before the second and third cuts, after 2,400 warm ticks.

**All of that machine's cores are worth about 13% to the leg.** The game keeps four logical CPUs for drawing (`WORKER_RESERVE` in [`voxel.rs`](../../crates/cubarium/src/sink/gpu/voxel.rs), split by [`HostedCpus`](../../crates/cubarium-session/src/placement.rs)), which is two of the 5600's six cores, and pins the simulation's workers to the other four. The same probe with nothing else running: 37.2 ms at 4 threads, 34.4 at 6, 32.4 at 12. The reads and the plant finish shorten; the plant begin and the animals' begin and finish do not. Wrysk, 13 December: the game should be free to use every core there. Whether a smaller reserve pays in the app is the renderer thread's to measure, ticks and pictures together.

Next, by size:

1. **The plant finish**: crowns publish (2.1 ms on the smaller machine, 1.7 on Eidolon), cover growth (2.0, 1.2), the feed plan (1.8, 1.0). The figures in this list predate the fourth cut, which took the runners' search and part of the seed bank out of it.
2. **The plant read**, which sets the read stage at period 40 on both machines: the drink's reads are 4.0 and 2.4 ms of it.
3. **The plant begin's one-thread chain**, 1.5 ms at period 120 and 3.0 at period 40 on Eidolon, 4.9 on the smaller machine. Since the fifth cut it is longer than the drinking recheck beside it (1.3 to 1.8 ms), so it sets that stage again. The recheck still copies each lineage's whole distance field when a pass ends; copying only what the repair changed is worth 0.1 to 0.3 ms and shows only on the copied path without a card.
4. **The cold sky memo.** A runner's first visit to a face after a load or a terrain change costs another 25 to 37 µs in sky rays. Keeping the memo across terrain edits that a face's rays never touch would spare a digging colony most of it.
5. **Hunter routing and a working colony.** This world has no Veilhounds and no colonists, so the waypoint rebuild of 8 to 13 ms listed in `design/tasks/performance.md` is outside every number here.

### Where the work stopped, 14 December

**The work is paused here; 3× is not reached in the app.** The last in-app reading on Wrysk's world is 44.7 of 60 ticks/s at 3× (step 19.3 ms against 16.67), on the half of the desktop's processor the job service uses. The rate in Wrysk's own launch, which runs on the other half, has not been read: the dev panel shows it as "Sim N ticks/s".

**Eighth cut, merged and not timed: a mother held before her site makes no site search** (main `025bc223f`). The parents' pass searched for a nest site for every egg layer on every tick. The laying step then stopped most of them at their season or at the wait for a full clutch, and dropped the answer. A bellwing saving for five eggs repeated her host search for up to 180 seconds this way. One rule now serves both steps. Results are the same: a debug-build check ties the two steps together, five independent tests caught four of four deliberate mutations, and the suite passed (9,613). **No saving is claimed.** The before/after timing waited three hours for the 5090 and was cancelled unrun. In the 3× profile of Wrysk's world before the cut, the parents' pass was 0.69 ms of the tick and its site searches took 1.22 ms of processor time across the pool. To time it, run `c2f26ace6` against `025bc223f` with `scripts/sim-bench/submit.py --in-place --fine` on the `world6-day8-103347` fixture. Set both `flora.step_every=120` and `flora.plant_slices=120` on each arm: the 3× clock needs both.

**The 3× profile of Wrysk's world before that cut** (Eidolon, in place, period 120, ms a tick; the run folder is deleted): the plant-and-animal leg is 12.5. That is the plant begin 1.55 with the drinking fields beside it, the animal begin 1.14, the reads side by side 3.75 (plant 2.44, animal 3.71), the plant finish 2.85 and the animal finish 3.21. The animals' step is 8.05 across those stages: sensing 3.32, acting 1.66, births 1.23, upkeep 0.83, the roster sync 0.61, the fields 0.39. The plants' step is 6.83.

**Exact cuts on the animal side are nearly used up.** A read-only study of what each stage reads and writes found at most 0.7 ms in running more of the animal stages beside the plant stages:

- The drinking fields' warm-up followed by the animal begin could run beside the plant begin: 0.5 ms at most. It needs the gut voids, gut seeds and dispersal deposits queued until the plant begin ends, and the gliders' roost check held back.
- The two finishes cannot overlap. Acting, births and deaths read and write the stands, ground, cover and crowns that the plant finish writes.
- One small exact cut is left: every pass over the bodies marks the roster stale, so the roster is copied whole about four times a tick at about 0.15 ms each. Splitting that copy over the pool might save 0.3 ms (a guess; profile it first).

**The larger cuts change behaviour, so they are Wrysk's call.** [`sim-speed.md`](../sim-speed.md) records Wrysk's yes of 8 December to two of them, and neither is built:

- Animal upkeep (hunger, healing, births, deaths) once a second: about 1.9 ms here. About thirty saved fields count ticks, and existing saves must still load.
- Smell fields every two seconds: 0.3 ms at most. They refresh every half second today.

With both, the reading above would rise to roughly 51 to 55 of 60. The larger gap is that every simulation stage runs about half as long again in the app, where it shares its cores with the renderer's helpers.

## Plant storage on main

**Ordered plant blocks saved 3.7–8.1% of tick time** across five matched simulation cases. With two alternating scene buffers, the headless loop rose from 18.08 to 19.20 ticks/s. The change merged in `4796ad7fd`. Plant clocks, GPU water and the size and layout of saved plant records are unchanged.

A plant stays rooted in one place. A birth used to shift much of a single world-sized array, even when the next plant decision only needed the neighbouring columns. The [new store](../../crates/cubarium-voxel-flora/src/stand_store.rs) gives each occupied x coordinate a contiguous block of plants. Batches of births and deaths move records within those blocks. A small index samples one block number per 32 positions so readers can still ask for the nth plant.

**Why strips work here.** The game already finds neighbours by column and crown reach. An [octree](https://pointclouds.org/documentation/tutorials/octree.html) helps with 3D spatial queries. Those queries weren't causing the large copies. Keeping x outermost preserves the exact order of sites and of the plant, fungus and understorey on a shared site. This also preserves the order of growth, resource claims and the saved sequence. The approach is closest to [LAMMPS's use of contiguous pages alongside spatial bins](https://docs.lammps.org/Developer_par_neigh.html). We measured strips against the previous flat array. We did not benchmark an octree.

Each [scene buffer](../../crates/cubarium-voxel-flora/src/stand_store.rs#L662) owns its plant blocks. A change elsewhere can shift every global position while leaving most blocks intact. On reuse, each buffer checks its own update history and copies only the required ranges and listed changes. Expired history forces a full read. The field option that mixes ground tufts into the plant list still uses a dense merge. A very dense single x coordinate would still be expensive to edit.

### Matched results for plant storage

Labd `1212-141957-ss-verify-5f27` ran `717849842`, `4cf262abf`, then the original again in each case. All runs were headless on Eidolon with CPU water, the same day-12 world, eight threads and the same CPU placement. Each binary came from its own checkout. Times are milliseconds per tick. Savings use the mean of the two controls. The period is the number of ticks between updates to an individual plant.

| Case · plant period | Control means | New mean | Time saved | Control p99s | New p99 |
|---|---:|---:|---:|---:|---:|
| Dry · 40 | 41.49 / 41.57 | 39.40 | 5.1% | 49.47 / 49.21 | 45.33 |
| Dry · 120 | 36.35 / 36.54 | 33.48 | 8.1% | 49.08 / 48.78 | 40.46 |
| Four colonists digging · 40 | 48.42 / 47.90 | 45.63 | 5.3% | 108.10 / 108.68 | 104.84 |
| Downpour to clear · 40 | 43.38 / 43.53 | 41.85 | 3.7% | 55.17 / 55.39 | 52.32 |
| Downpour to clear · 120 | 38.64 / 39.49 | 36.34 | 7.0% | 50.43 / 52.98 | 43.71 |

The storm profiles explain the gain. Publishing seedlings and removing displaced plants shifted **51.29 → 0.41 MiB/tick** at period 40 and **80.79 → 0.98** at 120. These counts measure shifted rows times 256 bytes, excluding allocations and metadata. Seed insertion took 2.58 → 0.08 ms and 3.95 → 0.14 ms respectively. The full plant update after the parallel reads took 17.02 → 15.09 and 14.32 → 10.05 ms. The two read phases run concurrently. Their combined wall times changed little, at 13.22 → 13.45 ms at 40 and 10.36 → 10.40 ms at 120. The 11 bellwings accounted for 3.2% and 3.5% of FaunaStep in the two new profiles.

Within each case, all three standalone runs agreed on movement, feeding, plant and animal counts, final resource checks and terrain checks. Water counts and residuals also agreed at the recorded windows. The four settlers dug 8 cells and filled 3 during the colony case. The largest absolute water residual across windows was 6.70 × 10⁻⁸ m³. After the dry run at period 40, both revisions held 260,440 plants.

### Cost to prepare a scene

Each row compares the average of two controls with the new storage. The headless session used the app’s usual four-thread reservation and copied the scene on every tick. The two-buffer case alternated buffers, so each reused an older version. This measures CPU preparation without drawing, Godot or queue pressure.

| Scene buffers | Plant records written per update | Plant copy (ms) | Scene copy (ms) | Whole loop (ms) | Ticks/s |
|---|---:|---:|---:|---:|---:|
| One | 195,279 → 8,788 | 5.10 → 1.26 | 5.28 → 3.78 | 54.69 → 51.14 | 18.28 → 19.55 |
| Two | 227,930 → 17,459 | 5.74 → 1.86 | 5.87 → 4.26 | 55.32 → 52.08 | 18.08 → 19.20 |

**Memory tradeoff.** At the end of the dry simulation, the live plant store retained 125.77 → 70.21 MiB. Its used space was 63.63 MiB including the directory and rank samples. In a separate session, a single scene buffer retained 64.98 → 70.12 MiB for plant records. With two buffers, capacity rose from 64.98 MiB each to 70.12 and 70.13 MiB. These are vector capacities at the end of each run, excluding allocator overhead. A flat vector can double when a single birth exceeds capacity. A scene that already had enough room gained a small amount of overhead from keeping growth space in each block.

**Where to look next.** In the two-buffer case, the plant copy fell below the concurrent ground and water preparation times of 3.21 and 3.10 ms. These overlap, so adding them overstates their cost. The 52.08 ms loop still exceeds the 50 ms budget at 1×. Measure the ground, water and animal preparation workers together in a live session before changing plant storage again. Standalone fast play still needs work on the ordered plant update and animal observation.

### Checks and reproduction

The initial storage revision passed the workspace, RTX and release type checks and 9,466 CPU tests. After bounding spare capacity and tightening the [origin checks](../../crates/cubarium-voxel-flora/src/lib.rs#L5439), the workspace checked again and 41 plant, 60 fauna and 24 CPU scene and 18 ground-cover tests passed. Tests include a flat reference for structural edits, shared sites, rank boundaries, saved bytes, malformed order, clones, stale buffers, mixed views and missed updates. There was no device or visual benchmark.

The diagnostic branch `sim-st-probe` at `1a0071445` holds the three exact example files. Use those sources on both revisions, the [fixture and run settings](#reproducing-these-measurements) below and a private `LAB_FILES/save` copy for the colony fixture. For the scene runs, use `app_tick.rs` with `CUBARIUM_PACK_LAPS=1`, no hook, clear weather, speed 1, eight threads, reserve four and `--hold snapshot` for ticks 146521–146761. Set `SIM_BUFFERS=1` for a single buffer or `SIM_BUFFERS=2` to alternate after each fill. Read `HeapBytes` for the stand vectors after measurement, including directories and rank samples. All six runs advanced 240 ticks. The new single-buffer case reported 241 snapshots across the sampling boundary, the other five 240. Counts and copy times are per snapshot.

## Earlier simulation changes

**Keep the 20 Hz clock, simultaneous reads and ordered decisions. Keep GPU water as it is.** The biggest delays came from doing work for an entire world after a small local change. A colonist digging a few cells could stall the simulation for over a second. A new plant could make the animal sight code check a quarter of a million plant records. Both costs could be reduced without changing how often anything thinks, grows or drinks.

### Matched headless comparison

The baseline was `7b4a31dba`. The simulation changes were tested at `5859b10ee`, which has the same tree as the merge `ad715ae06`. Both versions had the same renderer code. On Eidolon's Ryzen 9 9900X, we ran each case on the original, then the new build, then the original again. We kept eight workers in the same L3 cache group and used **CPU water throughout**. The two controls show run-to-run variation. Time saved is the reduction in mean step time against their average. Each p99 is the 99th percentile of individual steps, with the two original percentiles shown separately. The table reports milliseconds. The plant period is in simulation ticks. Compare within a row. The earlier RTX 5090 measurements below used a different CPU and water backend.

| Case · plant period | Original means | New mean | Time saved | Original p99s | New p99 |
|---|---:|---:|---:|---:|---:|
| Dry · 40 | 52.68 / 52.58 | 41.31 | 21.5% | 71.41 / 70.62 | 49.09 |
| Dry · 120 | 50.49 / 50.31 | 36.57 | 27.4% | 84.60 / 82.50 | 47.96 |
| Four colonists digging · 40 | 104.05 / 104.10 | 48.02 | 53.9% | 1605.90 / 1606.90 | 111.10 |
| Downpour to clear · 40 | 56.48 / 56.80 | 43.70 | 22.9% | 94.13 / 96.42 | 55.29 |
| Downpour to clear · 120 | 52.99 / 52.87 | 38.41 | 27.4% | 91.90 / 91.70 | 49.60 |

At period 40, the grown dry world now runs at **24.2 ticks/s** in the standalone probe. The first step after load fell from 2.25 s to 0.72 s. The colony averaged **20.8 ticks/s**. Its median improved from 56.2 to 43.9 ms. Most of the larger change in the mean came from cutting the long pauses. Each run dug eight cells and dumped three.

The simulation still exceeds the 25 ms budget for 2× at period 40 and the 16.67 ms budget for 3× at period 120. The 36.57 ms dry result at period 120 would need another 54% reduction to sustain 3× before presentation. An earlier check (`1212-122958-sl-proof-fdd9`, `0ac3be728` to `1ae598b58`) saw essentially no change on a small, newly founded ring at 6.1 ms. None of the animals moved or ate in that window.

### What paid off

- **Local terrain changes.** [The drinking map](../../crates/cubarium-voxel-fauna/src/maps/drinking.rs#L490) can patch a bank from nearby edits and repair connectivity. Several species can share a temporary terrain update without consuming a walker's scheduled turn. The colony still had six ticks with terrain changes. A separate trace (`1212-122730-sl-hitches-291b`) put about 26 ms of each dig into refreshing walking routes. The drinkers' next walking update arrived four ticks later in that test, which limits how much work they could share at once.
- **Plant changes.** [The seed bank](../../crates/cubarium-voxel-flora/src/seeds.rs#L683) groups births until a later draw could observe the changed shade or occupancy. It reads extra germination conditions after rain in parallel, then applies the draws in order. The [sight grid](../../crates/cubarium-voxel-fauna/src/live_grid.rs#L1150) repairs replacements and promotions locally, including deaths between observations. Across the two 360-step weather cases, full plant comparisons fell from 31 in the first controls and 31 in the repeats to 0 in the new build. The first 40 steps after rain at period 40 averaged 49.0 ms, down from 80.6 ms.
- **Routine reads.** Light, root and substrate results now follow the active plants. Fungal searches use nearby ground, scent sources combine in stand order, and water checks skip empty bands. With 6,480 of 257,575 plants active, the three temporary arrays changed in `10ebd696f` use 0.62 MB in place of 24.73 MB. The 11 bellwings in the storm profiles used 0.511 and 0.529 worker-ms/tick at periods 40 and 120 respectively. Those sums equal 3.1% and 3.5% of `FaunaStep` wall time. Worker time can overlap.

Fallen logs can add ground rows. Seeds now keep their next scheduled check when that happens. Animals drop cached routes through gaps they can no longer fit through. Germination no longer queues a second repair for a column it just repaired. The save layout and game settings are unchanged. Two failing food-web fixtures also failed on the old code. The tests now allow for the configured drought budget and feeding schedule. No live feeding or drought rule changed.

### Where the time went

In the downpour-to-clear test at period 40, elapsed time for the parallel plant and animal reads fell from 19.68 to 13.28 ms. The later plant update fell from 23.3 to 17.21 ms. At period 120 those stages fell from 18.32 to 10.22 ms and from 21.84 to 14.00 ms. The two reads overlap, so their individual times cannot be added.

At period 120, **animals took longer to read than plants on 336 of 360 ticks**. Shortening just the plant read to the animal time on the other ticks would save only 0.05 ms on average if contention stayed unchanged. For fast play, look at the ordered plant update and animal observation first. [Observation and decisions](../../crates/cubarium-voxel-fauna/src/step/windows.rs#L227) still took 6.95 ms per tick in this case.

A few stages got slower in all five cases. `Crowns` rose by roughly 0.2–0.5 ms and `FaunaSync` by 0.06–0.13 ms per tick. `Propagate` fell by 2.6–3.3 ms. In the dry case at period 40, `WaterLeg` averaged 31.58 ms before and after. That overlaps the biological work. The observed speedup came with the water backend held fixed.

### Session and remaining work

**Preparing a scene still takes the session over 50 ms.** With the app's [usual reserve](../../crates/cubarium/src/sink/gpu/voxel.rs#L197) and one snapshot every tick, the headless session rose from 14.96 / 14.92 to **18.34 ticks/s**. The simulation step fell from 61.0 to 48.6 ms. Preparing the scene stayed near 5.2 ms. The whole loop took 54.5 ms. With scene preparation disabled, throughput rose from 16.01 / 16.00 to 19.84 ticks/s. This measures a single reusable snapshot buffer without Godot, drawing, queue pressure or a GPU. The real renderer can keep several buffers in flight.

The new snapshot still copied about **195,300 of 259,300 plant records** per tick, against 8,800 of 269,760 ground records. A plant can shift position in the sorted list while looking exactly the same. Track both records recopied and records whose visible data actually changed in the next test.

**CPU allocation matters.** [The session](../../crates/cubarium-session/src/placement.rs#L12) keeps sibling threads together. Of the six physical cores available here, reserving four logical CPUs leaves four physical cores for simulation. Reserving two left five, giving 16.13 / 16.12 → 17.81 ticks/s with snapshots. Reserving none left six, giving 16.81 / 16.59 → 20.07. The intermediate result cautions against assuming a steady gain per core. The session paces toward 20 ticks/s at 1× and can catch up after a delay. Leave the app's reservation in place until the cost to drawing is measured.

**What prompted the storage work.** In separate matched dry profiles (`1212-113530-sl-parts-ef31` and `1212-120828-sl-scans-624e`, identical input, 120 warm-up and 240 measured ticks), batching reduced logical row movement from 174 to 63 MiB/tick at period 40 and from 382 to 105 at period 120. These are shifted rows times 256 bytes. They do not measure DRAM traffic. These earlier storm profiles still averaged 2.6 and 3.9 ms in seed insertion. Even eliminating that time would leave most of the 3× gap.

### Reproducing these measurements

- Labd `1212-131237-sl-finish-ad79` used [the grown fixture below](#scope-and-reproduction), checked before and after. Use the same diagnostic version of `crates/cubarium/examples/gpu_water_probe.rs` from `953e541b2` on both commits through labd. Run on slot 0 with `CUBARIUM_WATER_GPU=off`, `backend=cpu threads=8 warm_ticks=120 ticks=360 window=120` and both `flora.step_every` and `flora.plant_slices` set to the row's period. Dry runs use `rain=dry`. For the rain cases use `rain=steady start_weather=downpour dry_after=240 fine=1 per_tick=1`. Clearing follows the first 120 measured ticks. Fine timers add overhead.
- `crates/cubarium-session/examples/settlement_fixture.rs` from `c91ca29ef` adds four colonists and digging jobs to a private copy at tick 146401. Use `warm_ticks=40 ticks=200 window=100`. Activity and resource comparisons include warm-up. Settings, activity totals, ending resource checks, and water totals and residuals at every window matched within each of the five cases. All 4,920 measured steps used CPU water. Absolute reported water residuals at window boundaries stayed below 10⁻⁷ m³. These short comparisons leave seasonal stability and active Veilhound hunts open.
- Labd `1212-131446-sl-reserve-2d22` used `app_tick.rs` from `959c385b5` on both versions with the same CPU group and water settings. Use `--no-hook --weather clear --speed 1 --threads 8 --warm 0 --start-tick 146521 --ticks 240`. Add `--hold snapshot` to prepare and consume one reusable scene snapshot per tick. Test `--reserve 4`, `2` and `0` separately with snapshots and `4` and `0` without. Every arm advanced the same 240 ticks. One control at reserve 2 counted 241 snapshots in that interval. All other snapshot runs counted 240.

For routine comparisons [sim-bench](../../scripts/sim-bench/README.md) now defaults to a checked copy of this world in `runs/sim-bench/fixtures/day12-midday-146401` outside Git. Use `--save DIR` for a different compatible input. The runner checks the CPU route and worker count and records binary hashes. Eidolon's RX 5600 XT [passed a 300-tick GPU water test on a small world in November](../handoffs/gpu-water-d-device-2026-11-02.md#the-amd-data-point-eidolon-navi-10-radv). The [current labd lane](../../config/lab/hosts.toml#L133) permits basic rendering only. No GPU timing from that host enters these results.

A short check of the regular command in labd job `1212-132639-sim-bench-7b4a31db-ad715-952b` took 55.35, 41.72 and 54.76 ms per step in run order. Both revisions used their own release probes, with distinct binaries and the same fixture as the longer comparison. For this check, run `python3 scripts/sim-bench/submit.py --base 7b4a31dba --tip ad715ae06 --warm 40 --ticks 80 --window 40 --rain dry` from the checkout. This shorter run covers a different interval.

---

## Original diagnosis on the desktop

The rest of this audit describes revision `3551fb5da` before these changes. Code line numbers in the original investigation refer to that revision. The recommendations record the priorities at that time.

**Keep the tick architecture. Change how local edits travel through the engine.** Plants grow and die in one place. A new plant can move a long stretch of the world's plant array, make consumers repair positions, and cause the renderer to copy unchanged plants. Separately, animal sight sometimes compares the entire plant population. Those are the two clearest signs of avoidable work.

On a grown 512 × 256 × 512 jungle, the simulation alone sustained **25–26 ticks/s** in the main release runs. The [20 Hz world](../sim-speed.md) fits on average with limited headroom. A same-save Godot capture on the same revision recorded **12.0–12.3 ticks/s**. That capture has a reporting caveat below. The integrated game deserves first priority. For the simulation itself, I'd start with plant establishment and the sight fallback, then the two sides of the parallel read.

**3× needs a substantial reduction in work.** Even the best longer diagnostic averaged 29.52 ms per step against 16.67 ms, before the app. The main fast-clock run averaged 38.02 ms. Those leave gaps of 12.85 and 21.35 ms respectively, or 44% and 56% of their step times. A faster water kernel, more workers or a different ECS alone is a poor bet for closing that gap.

## What fits

One tick advances 0.05 simulated seconds. Sustained 1×, 2× and 3× allow 50, 25 and 16.67 ms per tick respectively, including host costs that delay the next tick. The mean determines sustained pace. Slow individual ticks matter for responsiveness even when the game catches up.

### Release probe, simulation alone

Each row starts from the same save with 120 warm-up ticks and 600 measured ticks. Times in ms. The mean includes the probe's outer loop. Percentiles and maxima refer to individual steps. The rows below omit the fine diagnostic pass between the shower and the repeat.

| Plant period / slices | Weather | Mean | Median | p95 | p99 | Max | Ticks/s |
|---|---|---:|---:|---:|---:|---:|---:|
| 40 / 40 | Dry, first | 39.53 | 38.56 | 51.92 | 58.49 | 66.08 | 25.30 |
| 120 / 120 | Dry | 38.02 | 35.42 | 64.22 | 74.29 | 92.45 | 26.31 |
| 40 / 40 | Shower | 38.44 | 37.05 | 51.15 | 61.91 | 75.79 | 26.01 |
| 40 / 40 | Dry, repeat | 38.35 | 37.91 | 49.55 | 57.50 | 65.62 | 26.08 |

- **1× has about 11 ms left on average** for integration on the dry runs. The p95 straddles 50 ms. Both dry runs got faster over their three 200-tick windows, from 42.28 to 36.19 and from 40.58 to 35.49 ms. A short sample from a different part of the same world could change the conclusion about a small optimisation.
- **2× uses the same plant clock as 1×.** Reaching 25 ms needs about 36% less time on the average of the two dry controls, before rendering.
- **120 / 120 approximates the steady plant schedule at 3×.** It wins 0.92 ms over the mean of the dry controls, within their 1.18 ms spread, and its p95 is worse. The probe runs unpaced with two plant settings changed. Live speed switches and 3× gameplay need separate measurement. See [plant schedule](../../crates/cubarium-voxel-flora/src/spread.rs#L45) and [speed handling](../../crates/cubarium-session/src/console.rs#L515).
- **Water does get more expensive in rain.** The water leg goes from 1.58–1.61 to 2.71 ms, GPU time from 2.49–2.60 to 3.47 ms. Seed bank work drops from 5.29–5.59 to 2.72 ms, enough to mask the difference. All three wet windows reported a shower. The [probe](../../crates/cubarium/examples/gpu_water_probe.rs#L61) retains existing precipitation. A shower ending, a flood and a sustained downpour remain different cases.

### Longer check, fine timers enabled

A second lab job ran the two dry settings in reverse order, 1,200 measured ticks each. Both ran on the 96 MiB L3 group of the same Ryzen 9 9950X3D. The first job ran on its 32 MiB group. Compare settings **within each job**. Cache capacity, placement, load, run order, detailed instrumentation and sample length prevent attributing the cross-job difference to any one cause.

| Period | Mean step | First 600 | Last 600 | p95 | p99 | Over 50 ms | Over 25 ms |
|---|---:|---:|---:|---:|---:|---:|---:|
| 40 | 32.55 | 33.94 | 31.16 | 41.85 | 49.01 | 10 | 1,154 |
| 120 | 29.52 | 29.88 | 29.15 | 43.28 | 49.42 | 12 | 841 |

Here the longer plant clock saves 3.03 ms (9.3%). The gain narrows from 4.06 to 2.00 ms between halves. **1,186 of 1,200** fast-clock steps still exceed the 3× budget. Timings exclude printing each tick's record. Fine timers remain inside the step.

| What the clock changes | 40 | 120 |
|---|---:|---:|
| Plant light receivers per tick | 6,516 | 2,202 |
| Site/species results computed ahead per tick | 326 | 323 |
| Of which rejected as stale | 18 (5.5%) | 73 (22.5%) |
| Plant read, ms | 9.44 | 4.69 |
| Animal read, ms | 10.49 | 9.79 |
| Elapsed time for both reads together, ms | 11.49 | 9.88 |
| Seed bank, ms | 2.59 | 5.22 |
| Of which establishment and index repair, ms | 1.50 | 3.52 |
| Whole plant finish, ms | 10.26 | 10.59 |

The clock works for growth and light. The [seed bank](../../crates/cubarium-voxel-flora/src/seeds.rs#L423) still visits the intervening ticks' due slots. A smaller slice with a longer elapsed interval carries almost the same number of speculative checks. More [results are invalidated](../../crates/cubarium-voxel-flora/src/seeds.rs#L480) before use. Count local plant changes, ground changes and whole-pass invalidations separately before narrowing any guard. Meanwhile the animal read sets much of the duration of the parallel phase. This explains why tripling the number of slices buys so little. In the first job the 120-period seed bank alone averaged 10.75 ms.

### What happens in the app

I checked two existing renderer captures against the same save. They address different parts of the gap.

| Godot, main at 2560 × 1440 | Tick increase | Seconds | Ticks/s | Mean timed step |
|---|---:|---:|---:|---:|
| Dry, still camera | 126 | 10.255 | 12.29 | 53.86 ms |
| Dry, orbit | 126 | 10.257 | 12.28 | 69.33 ms |
| Downpour, orbit | 123 | 10.254 | 12.00 | 70.73 ms |

The Godot job `1212-100841-rp-appbase-a377` failed during the summary script's lookup of a missing `flood_m3` field. All three capture windows exist. I recomputed tick rates from the frame counters and step times from differences of cumulative step time and count. The [session timer](../../crates/cubarium-session/src/session.rs#L2158) surrounds the step, before observer, hook and publication. Treat this as strong diagnostic evidence from one instrumented run. Camera movement, world age and weather changed in sequence. A controlled repeat is needed to separate their effects.

At 12.28 ticks/s the dry orbit spent about **81 ms of wall time per tick**, including about **69 ms inside the step itself**. Even eliminating every cost outside that timer would leave that trace over 50 ms. Measure competition during the step for CPU time, memory bandwidth and the graphics queue alongside publication. The simulation-only probe has no drawing load.

A separate successful hosted renderer trace (`1212-095935-rp-firstwave-1595`, revision `92d2475af`, 7 s warm, 9 s measured) recorded 15.0 ticks/s, 7.82 ms per snapshot and about **99,858 stand copies per snapshot** against 257,684 stands, versus 8,804 of 269,751 ground records. At 256 bytes a stand that is 24.38 MiB of logical stand copies per snapshot. Repeats count. Measuring DRAM traffic and isolating copy time would require separate counters. The trace used the same simulation and stand-copy routine with other renderer changes. Its timings cannot be subtracted from the Godot run.

[Snapshot construction](../../crates/cubarium/src/sink/gpu/snapshot.rs#L916) already reuses buffers and splits work. [Stand copying](../../crates/cubarium/src/sink/gpu/snapshot.rs#L1166) also copies retained stretches whose indices shifted. A renderer that consumes changed plant IDs or immutable local blocks could keep a local change local. Count copies due to shifted runs, actual stock changes, full refreshes and repeats separately. The [session hook](../../crates/cubarium-session/src/session.rs#L2211) runs once per period, which can include multiple ticks. Compare bytes per published update as well as per simulated second.

**A concurrent renderer experiment supports this diagnosis.** The later hosted trace at `51a994362` (job `1212-102559-rp-full-16e2`, fine-traced arm) moves the buffer's starting offset to keep more unchanged runs in place. Its own counter recorded 38,540 avoided stand copies per snapshot against a fixed offset on those same edits, with 59,834 still copied. This demonstrates real waste from changes of position. Other code changed too, so the 17.22 ticks/s in that trace cannot be credited to that technique alone. Use the improved copy path as the starting point for further renderer work.

## Where the time goes

The [simulation schedule](../../crates/cubarium-voxel-sim/src/lib.rs#L605) separates a stable view for decisions from changes to the world. Water can proceed while biology reads the starting state. [Plant and animal reads](../../crates/cubarium-voxel-sim/src/lib.rs#L1755) run together. Ordered work then applies plans, resolves conflicting claims and bounds withdrawals by the water actually available. Plant finish precedes animal finish, which can take plant stock. This is a good fit for a world where two creatures can want the last bite.

In the first job's separate 40-period fine profile, 62 of 600 ticks exceeded 50 ms. All exceeded 25 ms. These are means over all ticks and over the slowest 30, in ms. Indented work is included in the parent.

| Elapsed scope | All 600 | Slowest 30 |
|---|---:|---:|
| Whole timed step | 40.45 | 59.44 |
| Parallel plant and animal reads | 12.79 | 17.91 |
| Plant finish | 15.61 | 27.29 |
| ↳ Propagation | 5.15 | 7.31 |
| ↳ ↳ Spore site suitability | 2.76 | 4.34 |
| ↳ Seed bank | 5.80 | 14.56 |
| ↳ ↳ Establishment, edits, settling and index repair | 4.12 | 11.70 |

Plant begin added 3.03 ms, animal begin 1.22 and animal finish 2.66 on average. The two largest elapsed stages above account for about 70% of the step. The plant finish is on the critical path even though some of its internal work runs in parallel.

The inclusive `FloraStep` and `FaunaStep` averages were 29.62 and 15.62 ms. Adding them overstates wall time. The 26.51 ms reported across spore workers corresponds to 2.76 ms elapsed. A useful check on a proposed optimisation is how often its branch actually finishes last. In this sample the positive animal-minus-plant read difference averaged 2.02 ms across all ticks, and the reverse averaged 1.03 ms. Those are the idealised savings from shortening just one branch down to its peer, holding scheduling and contention fixed.

### 1. Plant births have world-sized consequences

**Highest leverage structural change.** A stand is a rooted plant. The 257,575 initial stands occupy 62.9 MiB inline. Their global order makes sequential reads pleasant and births expensive.

- [Each due slot](../../crates/cubarium-voxel-flora/src/seeds.rs#L704) can lead to [establishment](../../crates/cubarium-voxel-flora/src/seeds.rs#L1072). A single birth uses a sorted vector insertion. A group uses an efficient [backward merge](../../crates/cubarium-voxel-flora/src/step.rs#L1515) within that call. A later slot can move the same suffix again. Removals also compact the list.
- [Spread edits](../../crates/cubarium-voxel-flora/src/spread.rs#L408), [column repair](../../crates/cubarium-voxel-flora/src/columns.rs#L227), [journal remapping](../../crates/cubarium-voxel-flora/src/touched.rs#L199) and render copies all deal with changing positions. The measured establishment scope includes several of these operations. It peaked at 21.11 ms. How much is movement alone remains unknown.
- **First experiment** — count nonempty merges, rows shifted per slot, compactions, remapped references and repaired columns. Split the establishment timer. If movement dominates, prototype locally ordered blocks within the existing x slabs. Keep [stable stand IDs](../../crates/cubarium-voxel-flora/src/lib.rs#L398), local positions and an ordered iterator. Give readers stable block versions and a compact change list. Check the price on scans, lookup, drawing and saving before changing the primary store.
- Preserve the order of competing recruits, cover displacement, visibility to subsequent slots, the rain-end lottery, draw order and stock accounting. Combining every birth at the end of a tick without accounting for intervening changes could change which plants survive.

**Ground cover matters to the layout.** Springturf and velvetpad account for 167,017 stands (64.8%). The [simulated carpet direction](../sim-speed.md#plant-and-water-stepping) and the [default on this revision](../../crates/cubarium-voxel-flora/src/lib.rs#L4282) differ. The field defaults off. An [earlier optimised comparison](sim-3x-speed-second-opinion-2026-12-03.md) measured 27.06 ms for stands and 26.94 for carpet. Also, the current [nonempty-field snapshot path](../../crates/cubarium/src/sink/gpu/snapshot.rs#L919) merges tufts into a full output list. Evaluate the approved carpet on a freshly founded world and include snapshot time. Assign it no assumed speed dividend.

### 2. Sight has a repeatable hitch

**Best first fix for slow ticks.** The [animal sight grid](../../crates/cubarium-voxel-fauna/src/live_grid.rs#L713) normally patches from plant edits. Its fallback compares every stand. That can stop at a comparison or require more rebuilding.

| Fine run | Whole comparisons | Mean when invoked | Among slowest 5% | Among ticks over 50 ms |
|---|---:|---:|---:|---:|
| 40, first job | 29 / 600 | 15.46 ms | 10 / 30 | 19 / 62 |
| 40, longer job | 53 / 1,200 | 13.94 ms | 36 / 60 | 9 / 10 |
| 120, longer job | 56 / 1,200 | 12.07 ms | 30 / 60 | 9 / 12 |

The two 40-period samples hit **the same 29 tick offsets** in their common first 600 ticks. The first is tick 146541, 20 steps into the measured window. This gives a small reproduction. In the longer 40-period run the scope itself averaged only 0.62 ms across all ticks. Its value is mainly in the tail.

Record the first rejected condition, the cursor ages and affected slab. Distinguish [expired or reset journals](../../crates/cubarium-voxel-flora/src/touched.rs#L199), unavailable ground history, [splice length or index mismatches](../../crates/cubarium-voxel-fauna/src/live_grid.rs#L1066) and [changed site, place or species](../../crates/cubarium-voxel-fauna/src/live_grid.rs#L385). Fix the producer or repair the affected slab when the bounds are known. Keep the safe whole comparison for missing history. Compare patched sight with a full rebuild around growth, replacement, harvest, terrain edits and world seams. The counters show when the fallback runs, without identifying the trigger yet.

### 3. Fungi repeatedly ask which ground is nearby

**Best bounded data-structure experiment.** [Spore suitability](../../crates/cubarium-voxel-flora/src/seeds.rs#L1573) averaged 234 candidate faces per tick in the first detailed run. [Substrate lookup](../../crates/cubarium-voxel-flora/src/step.rs#L3609) gathers and orders ground within a mycelium box. Its [sorted path](../../crates/cubarium-voxel-flora/src/step.rs#L3508) can scan an x range far wider than the relevant columns. Meanwhile the [feed plan](../../crates/cubarium-voxel-flora/src/step.rs#L3710) constructs an index of requested columns for the current slice. Its setup, including allocation and collection, averaged 3.41 ms within the parallel plant read.

Try the existing indexed lookup for both, backed by a persistent (x,z) to ordered heights index repaired where ground changes. Cache membership and geometry. Read live litter, wood, light, water and availability at decision time. Count examined records per accepted site, repairs and temporary allocations. Check small wrapping maps where a box repeats sites, newly deposited ground, and a site changed earlier in the step. The 2.76 ms spore scope and 3.41 ms feed setup sit in different stages and each contains work that must remain.

### 4. Work arrays still scale with the whole world

- The sliced path has [near flags](../../crates/cubarium-voxel-flora/src/step.rs#L1709), [light values](../../crates/cubarium-voxel-flora/src/step.rs#L1948) and a [substrate output](../../crates/cubarium-voxel-flora/src/step.rs#L3710) dimensioned by the full stand count. [Five doubles per substrate entry](../../crates/cubarium-voxel-flora/src/step.rs#L4132) give 9.83 MiB of logical output for a tick with roughly 6,500 light receivers at 40 or 2,200 at 120. Allocation length alone does not establish how many pages the processor touches. Measure stores and reuse buffers with a touched list, or keep compact slice outputs through application.
- [Root water requests](../../crates/cubarium-voxel-flora/src/step.rs#L2803) retain per-slice worker scratch for locality. At this size there are 4,096 bands of 16,384 cells. Each band examines chunk lists and prepares a 2 KiB key bitmap, 8 MiB of logical bitmap initialisation across the world. Count nonempty bands and retained capacities. Try a sorted active-band list and clear previously used bands, accounting for vine and field requests too. Keep the existing summation order and verify receipts.
- The important question for both is whether work scales with the active slice or total world size. Reuse is valuable only if it saves enough writes to offset more bookkeeping and retained memory.

## Animals, water and scale

**Animals.** Keep the [frozen roster and ordered claims](../../crates/cubarium-voxel-fauna/src/ecs.rs#L1). The unusual part is combining a whole 3,224-byte animal component with a second, ID-ordered representation for readers. A full roster at this population has about 3.13 MiB of inline body data. A gather is conditional on writes. The 8,027 lane rows visited per tick measure visits. The copy count is unknown. In the first detailed run `FaunaSync` was 0.71 ms versus 11.18 ms for sensing. Count actual gathers and changed rows before splitting frequently read pose, ID and sense data from the rest of the body. A wholesale ECS migration has little evidence behind it.

- [Drinking map source checks](../../crates/cubarium-voxel-fauna/src/maps/drinking.rs#L286) averaged 2.44 ms and 19,585 face rechecks per tick. Distance repairs occurred on 184 of 600 ticks. Inspect which water changes could cross an actual source eligibility threshold. Filter only where the answer is provably unchanged, including reach, protected cisterns and terrain. Preserve the live check before drinking.
- [Light and nectar cues](../../crates/cubarium-voxel-fauna/src/light.rs#L748) averaged 2.16 ms after warm-up, almost all in the listed/spliced update. Count affected columns and entries rewritten per actual cue change. Sharing plant edit information with sight is preferable to another broad poll.
- [Parent decisions](../../crates/cubarium-voxel-fauna/src/step/births.rs#L957) run eligibility clocks and locate a roster entry before the laying query can reject most animals. Try moving cheap, unconditional exclusions ahead of the lookup while preserving clocks, nesting and claim order. Small potential on this world.
- [Hunter routing](../../crates/cubarium-voxel-fauna/src/lib.rs#L7694) already checks goal, distance limit and graph versions. A moving goal can defeat the cache. Measure visited nodes per decision and reuse by goal before designing another cache. Investigate stopping a bounded search once all candidate distances and tie breaks are known. The [colony dispatcher](../../crates/cubarium-voxel-colony/src/assign.rs#L567) can scan loose items and open orders for each idle worker. If that dominates an active settlement, index unclaimed work by region and kind and keep final reachability and priority checks. Both are scaling risks outside this save's coverage.

**Bellwings.** All three detailed runs had 11 flying bellwings. In the first, observe, decide, motion and serial-body timers averaged 0.101, 0.263, 0.131 and 0.009 worker-ms/tick, or 0.503 together using unrounded values. This is 4.15% of those four scopes across species and numerically 3.22% of the 15.62 ms FaunaStep. Corresponding longer-run ratios to FaunaStep were 2.99% at 40 and 3.16% at 120. [Species clocks](../../crates/cubarium-voxel-fauna/src/act_profile.rs#L1) sum across workers and omit shared maps, so these ratios cannot assign a wall-time share. Ripple-snails, lanternjaws and littershredders led the same four scopes at 5.26, 2.95 and 2.00 worker-ms/tick. The [older boom](../handoffs/bellwing-boom-profile-2026-12-07.md) involved 8,121 bellwings and predates the [current nesting rules](../../crates/cubarium-voxel-fauna/src/body.rs#L3170). This sample says little about another swarm. Keep reaction timing intact.

**Water and scheduling.** Keep GPU water and the [CPU fallback](../../crates/cubarium-voxel/src/lend.rs#L1). The normal overlap avoids cloning the whole world per tick. On the dry 120-period release run all 600 steps had overlapped reads. The [GPU leg](../../crates/cubarium-water-gpu/src/leg.rs#L228) averaged 2.60 ms of device time, 1.92 MB of readback and only 0.050 ms of readback wait. CPU preparation, submission and scatter still cost time. This is good overlap under the probe's conditions. Profile the same waits with Godot drawing before changing kernels or reducing fidelity.

Three implementation choices deserve scrutiny.

1. [Overlap](../../crates/cubarium-voxel/src/water/gpu.rs#L532) starts a scoped OS thread for water submission on each overlapped step. A permanent worker could avoid thread startup but complicates borrowing and handoff. Measure launch and wake latency first.
2. [Simulation pools](../../crates/cubarium-voxel-sim/src/lib.rs#L474) combine a process-wide Bevy compute pool, whose first creator matters, with a separate water pool. Log effective worker counts, CPU group, runnable time and GPU queue waits in the app and probe. Avoid a blind thread-count increase.
3. [Session settings](../../crates/cubarium-session/src/params.rs#L56) expose `fast_forward_water_every` with a default of 20. I found no active speed-switch reader in this revision. The [load path](../../crates/cubarium-session/src/session.rs#L2571) sets `water_every`, and speed changes adjust the plant schedule. Clarify or retire the misleading setting. The slower soil work every 20 ticks is a different mechanism.

**Memory and saves.** [World storage](../../crates/cubarium-voxel/src/world.rs#L1240) has 67,108,864 cells. A dense f64 free-water array represents 512 MiB even with only about 430,000 wet cells (0.64%). One byte of material per cell adds 64 MiB. These figures describe logical sizes. Sparse physical pages, shared terrain and other allocations make resident memory different. Doubling both horizontal dimensions quadruples those arrays. Dense direct access is defensible while local access remains cheap. Before switching representations, measure peak resident memory and page faults through loading, terrain edits, floods and saving. The [asynchronous save path](../../crates/cubarium-session/src/session.rs#L2676) still takes the layer copies on the simulation thread. [Water cloning](../../crates/cubarium-voxel/src/water_journal.rs#L595) scans the source and avoids writing zero blocks. A terrain edit while materials are shared can also trigger a copy. Neither pause was measured by this probe.

**Startup.** The first step after loading took 2.58–3.97 s in the first job and 2.00–2.07 s in the second, separately from save preparation. The first detailed run spent 1.87 s in the [initial cue build](../../crates/cubarium-voxel-fauna/src/step/controllers.rs#L333). Split cold time into enumeration, light queries, indexing and GPU setup. Check for redundant preparation and build independent columns in parallel if possible. Moving this work behind a loading screen alone would leave the same wait.

## How this compares with other engines

These are comparisons of engineering choices. No common map, rule set or hardware benchmark establishes a cross-game speed ranking.

| Reference | Evidence and implication for Cubarium |
|---|---|
| [Factorio, Friday Facts 421](https://www.factorio.com/blog/post/fff-421) | Parallel electric network updates used much more CPU without speeding up the overall save because memory throughput limited the pass. Cubarium already sleeps quiet water. Count bytes moved by plant changes and avoid unnecessary passes before adding workers. Cache sensitivity here is a hypothesis pending hardware counters. |
| [Eco, update 9.7](https://store.steampowered.com/news/posts/?appids=382310&enddate=1671791806&feed=steam_community_announcements) | The developers cut repeated animal path calculations and cached plants by cell. This is the closest ecological comparison. Shared routes and maps are sound. Apply the same locality to ground lookups and plant storage. |
| [Box2D, multithreaded determinism](https://box2d.org/posts/2024/08/determinism/) and [body events](https://box2d.org/documentation/md_simulation.html) | Worker-local bit sets can merge changed membership in stable order. Compact movement events let clients consume changes directly. Use such sets for dirty columns or blocks. Keep ordered claims for two creatures competing for the same stock. |
| [LAMMPS, neighbour lists](https://docs.lammps.org/stable/Developer_par_neigh.html) | Spatial bins and explicit rebuild criteria amortise repeated neighbour searches. Rooted plants are especially favourable for reusing spatial membership. Light, nutrients, mortality and terrain still need their own validity checks. |

The strongest shared practice is to make the unit of storage, invalidation and work agree. Cubarium already does much of this for water. The original plant list moved by global rank even as the plant clock worked on small tiles. The [storage change](#plant-storage-on-main) localizes those moves and preserves the ranks the readers expect.

## Original priorities

| Priority | Next experiment | How to judge it |
|---|---|---|
| 1. Restore 1× in play | Same revision, save, warm-up, L3 group, thread budget and water backend. Compare session alone, snapshot consumer only, then Godot still and orbit. Record step, hook, snapshot, CPU scheduling and queue waits together. | Actual ticks/s at 1×, p95 and longest pause. Separate extra time inside the step from extra time between steps. |
| 2. Remove avoidable sight comparisons | Trace the first rejection around tick 146541, then measure the common cause across the save. | Fewer whole comparisons and fewer 50 ms misses with equivalent occlusion. |
| 3. Contain plant edits | Measure bytes moved and stale checks per establishment. Try one local block implementation only if movement accounts for the cost. | Fewer shifted and copied rows in both simulation and host, better plant finish and whole-step time at both clocks. |
| 4. Reduce repeated work | Trial the ground index, slice-local buffers and water-source filtering separately. | Fewer candidates, cleared bytes and rechecks. Re-time both parallel branches together after each change. |
| 5. Reassess 2× and 3× | Repeat on a live settlement with hauling, a moving hunt, a rain-end flush, a dig and a save. Include a fresh ground-cover world and a slower target machine. | Achieved world ticks/s, p95 and p99, peak memory and ecosystem statistics. Keep the 20 Hz world, sight and reaction rules unless a separate design choice changes them. |

For each experiment, alternate control and change on the same CPU group. Check a small case against a full reference, then check stock transfers, mass and energy ledgers, and comparable population and flow statistics over equal game time. Preserve ecology regardless of camera position. This review provides no basis for reducing reaction frequency or for promising 3× after any single change.

## Scope and reproduction

- Audited main `3551fb5daa9b9cb8d801cf8c5c78133cf5de6ea2`. Release [gpu_water_probe](../../crates/cubarium/examples/gpu_water_probe.rs#L262) in an isolated worktree through labd. Ryzen 9 9950X3D, 12 threads reserved on one L3 group, 10 simulation threads, RTX 5090, overlap enabled, four water substeps, water every tick, slow water every 20. The desktop is shared. No hardware performance counters were collected.
- Copied fixture `/build/scratch/GROWN-104/day12-midday`, seed `4009029148522639350`, tick 146401, noon, 0.125 m voxels, planned tropical jungle. World, flora and fauna schemas 30, 49 and 104. The SHA-256 of the checksum manifest was `de292831ca308b54a08cfb518a2307b9c45161c90df897e70e4bee9b0dc71f33`. Both jobs verified the copied files before and after. Loading applies current replacements for retired defaults. The probe opens the closed outlet and enables water sleep if necessary.
- Initial population from save metadata was 257,575 plants including 57,795 glowcaps, and 1,019 animal entries including 56 anchored insect colonies, 11 bellwings, zero player colonists and zero Veilhounds. These observations do not price an active colony, a large pack, a swarm, CPU-only water or a full seasonal cycle.
- Lab job `1212-100720-sim-audit-3551-24dd` ran dry 40, dry 120, steady rain 40, detailed dry 40, dry 40. Per fresh process, use a copy of the save with probe arguments `backend=gpu threads=10 warm_ticks=120 ticks=600 window=200 rain=dry set=flora.step_every=N set=flora.plant_slices=N`. Set N to the period. Use `rain=steady` for the shower and `fine=1 per_tick=1` for detailed records. Job `1212-101514-sim-audit-clocks-5cfc` ran dry 120 then dry 40, both detailed with `ticks=1200`. Caps were four and three minutes of GPU time. Actual timing phases took about 3 min and 1 min 38 s. Layout check `1212-101100-sim-audit-row-bytes-2784` measured inline Rust sizes on this build.
- All 5,400 measured steps used GPU water. Absolute reported water residual stayed below 0.0000001 m³ at the 200-tick boundaries. Detailed percentiles use nearest rank, with mean and median computed from timed step records. These short trials address performance and leave long-term ecological outcomes open.
