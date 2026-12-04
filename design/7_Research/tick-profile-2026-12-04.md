---
design_status: exploration
---

# PROFILE-1204: where the 3x tick goes, measured (2026-12-04)

Main at 7e3866d2a plus the probe clock 53b3a8944 (`timeline=`). Fixture
/build/scratch/AA-TIMING/world5-48 (tick 162129, 1,217 animals), `gpu_water_probe ... rain=dry
warm_ticks=60 ticks=300 set=flora.step_every=120 set=flora.plant_slices=120`, one L3 group
(`scripts/run-study.py --slot 0`, 16 CPUs), GPU water on the RTX 5090. Raw output and scripts:
/build/scratch/PROFILE-1204/ (`runs/*.jsonl|.err|.timeline`, `reduce.py`, `compare.py`,
`timeline_serial.py`, `tl_parent.py`, `libc_owner.py`).

**The desktop was loaded (load average 35-136 on 32 CPUs).** Ticks ran about 2x the 18.1 ms the
bench measured unloaded. Read shares, orders and one-thread walls, not milliseconds.

**How "serial" was measured.** `timeline=FILE` (new, profile feature only) marks every phase and
named spot on the tick's thread on `CLOCK_MONOTONIC`. A `perf record -k mono -e cpu-clock:u -F 2000`
of the same run gives each sim thread's samples (main, `TaskPool`, `water-*`; the driver's own
threads left out). Per 1 ms bin: how many sim threads ran. A "one-thread" ms is a bin where exactly
one ran; it goes to the innermost mark on the tick thread. The load can preempt a worker and make a
bin look serial, but the bins found serial are the code that is serial by construction (the act's
id-order lane, `groundcover_spread::step` with no thread count, `queue.submit`), in the same order
at 8 and 10 threads.

## 1. Runs (ms per tick)

| arm | threads | fine | mean | p50 | p95 |
|---|---:|---:|---:|---:|---:|
| GPU water | 10 | 0 | 37.60 / 34.67 (repeat) / 32.58 (perf) | 36.10 / 33.47 | 52.07 / 49.94 |
| GPU water | 10 | 1 | 37.70 (per_tick) / 39.70 (timeline+perf) | 35.81 / 37.94 | 52.16 / 57.32 |
| GPU water | 8 | 0 | 35.16 | 33.21 | 50.21 |
| GPU water | 8 | 1 | 33.09 / 34.17 (timeline+perf) | 31.93 / 33.26 | 48.04 / 48.72 |
| GPU water | 1 | 1 | 74.00 | 70.88 | 107.13 |
| CPU water | 10 | 0 | 58.32 / 55.06 / 60.05 | 58.72 | 74.42 |
| CPU water | 10 | 1 | 60.62 | 60.23 | 78.40 |
| CPU water | 8 | 0 | 44.09 | 45.89 | 62.37 |
| CPU water | 8 | 1 | 49.75 | 49.82 | 65.75 |

The same arm varies by ±8 % from one run to the next, more than fine=1 costs. On 10 threads the
GPU tick is 2.0x the 1-thread tick. 8 threads is no slower than 10. On CPU water, 8 threads is
faster: the water pool and the bio pool each take `threads` workers on 16 CPUs.

## 2. The GPU tick (the desktop's), stage by stage

All of the bio runs inside the water leg's reader callback on the tick's thread
(`crates/cubarium-voxel-sim/src/lib.rs:1474-1494`, `BioStage` 1719-1748). Timeline runs, ms/tick:

| stage | 10t mean | p95 | one-thread | threads running | 8t mean | p95 | one-thread |
|---|---:|---:|---:|---:|---:|---:|---:|
| water side of `tl.0` (GPU leg's CPU work) | 4.73 | | 3.22 | | 4.00 | | 2.55 |
| `tl.1` plant begin | 4.18 | 7.29 | 1.56 | 1.94 | 3.47 | 5.64 | 1.05 |
| `tl.2` animal begin | 2.73 | 4.60 | 0.92 | 2.54 | 2.49 | 4.38 | 0.66 |
| `tl.3` reads side by side | 12.49 | 25.48 | 3.47 | 3.49 | 11.10 | 22.77 | 3.01 |
| `tl.4` plan drink, `tl.6` colony | 0.29 | | 0.23 | | 0.27 | | 0.18 |
| `tl.7` plant finish | 6.41 | 10.00 | 2.98 | 2.09 | 5.64 | 8.77 | 2.49 |
| `tl.8` animal finish | 7.02 | 9.77 | 3.93 | 2.86 | 6.16 | 9.01 | 3.40 |
| `tl.9` water finish | 0.34 | 3.38 | 0.19 | | 0.31 | 2.90 | 0.14 |
| `tl.10` drink withdrawal | 1.15 | 2.68 | 0.29 (+0.26 none) | 1.52 | 0.52 | 1.43 | 0.19 |
| outside every clock (tick minus `tl.0`, `tl.9`-`tl.12`) | 0.33 | 1.00 | 0.19 | | 0.23 | 0.57 | 0.09 |
| **tick** | **39.70** | 57.32 | **16.98 (43 %)** | | **34.17** | 48.72 | **13.78 (40 %)** |

Threads running per 1 ms bin, 10t (ms/tick): 0: 0.92, 1: 16.98, 2: 7.75, 3: 4.58, 4: 3.01,
5: 1.94, 6+: 4.52. Mean threads running in `tl.0`: 2.63 (10t), 2.96 (8t).

`tl.3`: the plant reads (4.23 ms, per_tick run) are hidden beside the animal reads (11.69 ms). The
animal reads hold the p95: windows.observe_and_decide p95 17.0, and the detritus cue field (below).

### Inside the stages (per_tick run, 10t; walls; `1t` = the same spot on one thread)

| stage | parts, ms wall (1t) |
|---|---|
| water side | submit_map 0.97 (0.99), mirror 0.88 (1.09), rooms 0.58 (0.67), settle 0.44, seal 0.40, follow 0.35, unpack 0.19, infil_columns 0.16, journal 0.14, Outlet 0.15 |
| plant begin | prep.sky_cover 1.46 (2.01: cover.prep totals .58, roots .27, light .25, walks .22, eligible .11), prep.areas_field 1.20 (2.31), prep.film_vines 0.61, prune 0.27, pre_lists 0.11 |
| animal begin | FaunaMaintenance 2.10 (circadian 1.04, passes .45, lane .24, voids .08), sync |
| plant reads (hidden) | Light 1.64, drink.reads 1.23, drink.field_wants 0.69, plan.drink_split 0.66, plan.feed 0.42, plan.film 0.29 |
| animal reads | FaunaField 1.95 (3.12); FaunaWindows 2.80 (sense_pass 1.12, live_refresh 0.94, due_and_flags .20, blooms .13); FaunaObserve 1.17 (5.00); FaunaReflex 5.67 (15.44): warm 2.61 (maps.water 1.44, beacons .63, routes .32), decide pass ~2.4, applies 0.60 |
| plant finish | Propagate 2.23 (propagate.field 1.56 (1.88), of it gcs.establish 1.26; stands .67), cover.grow 1.44 (2.73), Crowns .86 (publish .59, field_shown .27), Grow .51, Decompose .49 (film .32), SeedBank .45 |
| animal finish | FaunaAct 4.79: motion pass 1.85 (8.84), **serial lane 2.68 (3.38)**, finish .24; Births 1.27; Deaths .18; Burrs .14; sync |

### Rules (write side, per_tick run 10t, ms/tick)

warm 2.61, patrol 1.47 (60 of 300 ticks), light 1.12, warm_beacons 0.63, larva_stand 0.62, apply
0.60, flee 0.50, lay_query 0.48, catch 0.47 (60/300), warm_deep 0.29, graze 0.28, glider_fruit
0.28, vine_nest 0.26, rest under 0.2 each.

## 3. What runs on one thread (one-thread wall, ms/tick: 10t / 8t)

| stage | serial part | 10t | 8t | where |
|---|---|---:|---:|---|
| animal finish | act serial lane (id order: claims, tails, gliders) | 3.00 | 2.69 | `fauna/src/step/act.rs:145-186` |
| | roster syncs | 0.48 | 0.36 | `fauna/src/ecs.rs:338-360` |
| animal reads | the other read task alone (not split) | 1.12 | 0.65 | `sim/src/lib.rs:1730` |
| | reflex applies and decide-pass tail | 0.69 | 0.71 | `fauna/src/step/controllers.rs:290-312` |
| | cue fields (detritus) | 0.56 | 0.56 | `fauna/src/step/field.rs:56-66` |
| | roster syncs | 0.33 | 0.36 | `ecs.rs` |
| water side | `gpu.submit_map` (queue.submit + map_async) | 0.93 | 0.88 | `cubarium-water-gpu/src/lib.rs:1419-1430` |
| | `gpu.rooms` (RoomCache::refresh, sparse patch) | 0.67 | 0.52 | `cubarium-voxel/src/water/gpu.rs:299` |
| | untimed (BeforeWater, weather, receipts) | 0.42 | 0.33 | `cubarium-water-gpu/src/leg.rs:206-275` |
| | settle / follow / mirror / seal / unpack | 1.02 | 0.66 | `leg.rs:217-273` |
| plant finish | `gcs.establish` | 1.18 | 1.05 | `flora/src/groundcover_spread.rs:112, 577` |
| | crowns.list_ground | 0.36 | 0.27 | `flora/src/step.rs:774` |
| | gcs.plan, grow.field, donors, seed bank ahead | 0.45 | 0.37 | |
| plant begin | latticevine prep (totals, light, walks, roots) | 0.80 | 0.62 | `flora/src/cover.rs:2151` |
| animal begin | maintenance passes, lane | 0.62 | 0.46 | `fauna/src/step/begin.rs:68-96` |
| drink withdrawal | `tl.10` | 0.29 | 0.19 | `sim/src/lib.rs:1772-1775` |

The withdrawal gets slower as threads are added: 0.70 ms on 1 thread, 0.52 / 0.55 on 8 and
1.02 / 1.15 on 10 (Settle with fine=0: 0.80 / 0.92 / 0.75 at 10t, 0.62 at 8t). At 10 threads,
splitting it costs more than it saves.

**perf, self time (whole tick, 10t, CPU ms/tick)**: libc on the tick thread 5.64 (memcpy 4.62,
malloc/free 1.43), in the pool 4.07 (memcpy 2.50, malloc/free 2.26); `sky_visibility_direct` 1.93
pool + 0.56 main; `standing_depth_m` 1.52; `lowest_support_in` 1.50; groundcover `ByX::range` 1.11;
`DetritusField::update_in` 1.11 main + 0.53 pool; `ground_moisture` 0.99; `litter_fragment_reach`
0.91; GPU mirror scatter 0.89 (water pool); `edible_film_at` 0.87; `light_per_stand` 0.86;
`water_within` 0.80; libnvidia-glcore 0.75 main; `WaterJournal::seal` 0.64 main.
**The tick thread's memcpy by stage**: FaunaSync 1.37 (7.9 syncs a tick, 0.21 ms each: whole
roster gathers), FaunaAct 0.58 (+ malloc 0.45), FaunaRemote 0.27, FaunaSense 0.24, FaunaReflex 0.21,
WaterLeg 0.21, maint.lane 0.19, gpu.unpack 0.18.

**Spikes (p95).** The detritus cue field runs on 1 tick in 10 (`cadence.rs:22`): 11.9 ms on
10 threads, 22.8 on 1. Those ticks average 45.6 ms against 28.6-37.7 for the rest. Ticks ≡ 4 mod 10
add `gpu.follow` 2.2 and `gpu.rooms` 2.0 and the fungal field 2.5. Ticks ≡ 9 add
observe_and_decide 11.2 and maps.water 2.2.

## 4. The CPU-water tick (other machines)

| part (ms/tick) | 10t | 8t |
|---|---:|---:|
| water leg (critical) | 56.84 | 44.80 |
| of it Exchange (pipes 7.0, rule 6.3, share 12.0, sleep 2.0) | 27.40 | 19.19 |
| of it ReadCopy (does not scale: 11.5 at both) | 11.51 | 11.61 |
| of it Fall / Infiltrate / Evaporate / SkyTops | 6.90 / 6.34 / 4.37 / 1.41 | 5.38 / 4.71 / 3.62 / 1.23 |
| bio beside it (tl.1+2+3+4+7+8) | 36.6 | 35.2 |
| withdrawal | 0.63 | 0.50 |

With CPU water the bio sits beside the water leg and is not on the critical path, so the cuts
below do nothing there. ReadCopy is 11.5 ms flat. It copies the read copy's water back, and
`soil.clone_from` copies the whole soil every tick (`cubarium-voxel/src/lend.rs:211-215`). Its
parts were not clocked separately.

## 5. Three cuts, by measured wall (GPU tick; none needs a game change)

| # | what it attacks (measured, 10t / 8t) | change (file:line) | player | size |
|---|---|---|---|---|
| 1 | **The act's serial lane**: lane wall 2.68 / 2.44 by the act clock; 3.00 / 2.69 one-thread (7.6 / 7.9 % of the tick). Of it: lanternjaw feed tail 0.56 (8.9 meals a tick, 63 µs each, searched in the lane: `plan_tail` refuses active hunters, `act.rs:656`), seedporter `glider_act` 0.46 (`act.rs:291`), claims 0.30, eat 0.30, bellwing sip 0.15, other lineages' tails ~0.5; malloc 0.45 + memcpy 0.58 on the tick thread inside it | Plan the hunters' meals in the motion pass like the grazers' (`act.rs:650-680`; the `Fresh` check falls back to the lane search when stale). Move the glider's ground and climb search into the motion pass, with its takes as claims | Lanternjaw meals: none (a stale plan falls back). Gliders act on the positions as the act began, as walkers already do: sensible, not tick-identical | Lanternjaw: medium. Glider: medium-high |
| 2 | **GPU leg's CPU work on the tick thread before the bio**: `gpu.submit_map` 1.03 wall / 0.93 one-thread (0.88 at 8t), `gpu.rooms` 0.66 / 0.67 (0.52); together 1.60 / 1.40 (4.0 / 4.1 %) | Start the reader (`read()`, the whole bio) while another thread runs `queue.submit` + `map_async` (`cubarium-water-gpu/src/lib.rs:1419-1430`; the reader reads the world, the submission only its encoder). Split the rooms patch's brick columns over the pool (`cubarium-voxel/src/water/gpu.rs:299-340`) | Nothing: same results | Submit: low-medium. Rooms: low |
| 3 | **Ground-cover establishment**: `gcs.establish` 1.33 wall / 1.18 one-thread (1.19 / 1.05 at 8t), 3.0 / 3.1 %; all of `propagate.field` (1.56 wall, 1.88 on 1t) runs on one thread (`groundcover_spread::step` takes no thread count) | Plan per site on the pool (sites independent, draws keyed by site), apply in key order (`flora/src/groundcover_spread.rs:97-112, 577-`; called `flora/src/step.rs:755`) | Nothing if the draws stay keyed by site | Medium |

The next items: roster syncs (FaunaSync 1.65 wall, 0.91 one-thread, 1.37 of it memcpy; gather only
the rows a stage moved, `ecs.rs:338-360`), the latticevine prep (0.80 one-thread), and the
withdrawal's thread cap (1.15 → ≤0.70 at 10t, measured on 1 thread). Each upper bound is the
one-thread wall above; parallel parts will not reach 0.

Game-changing levers, for the record (not needed: the cuts above are each over 0.2 ms):
detritus field cadence (1.2 ms mean, 11.9 ms on its tick).

## 6. Not measured

- Unloaded milliseconds. The desktop ran 2x slow, so 18.1 → 16.67 cannot be checked here. Shares only.
- What runs inside the read task on a worker thread: the timeline marks only the tick's own thread.
  The tick thread ran `tl.3b` in about 70 % of ticks. `tl.3`'s 1.12 ms of one-thread time is the
  other task running alone, not split further.
- Who calls memcpy and malloc below the stage level. perf's DWARF unwinding returned 3-4 frames;
  no call graphs.
- Rain, other machines, the CPU arm's serial parts by timeline (there the bio runs on a pool
  thread, which the timeline does not mark), and ReadCopy's parts.
- In the first perf run (not the timeline runs), the NVIDIA shader-compiler thread
  (libnvidia-gpucomp) used a whole CPU for 7 s of the measured window. Whether the app sees this
  was not measured.

## Repro

```text
scripts/run-study.py --slot 0 -- perf record -k mono -e cpu-clock:u -F 2000 -o RUN.data -- \
  target/release/examples/gpu_water_probe save=/build/scratch/AA-TIMING/world5-48 arm=X backend=gpu \
  threads=10 rain=dry warm_ticks=60 ticks=300 window=300 fine=1 timeline=RUN.timeline \
  set=flora.step_every=120 set=flora.plant_slices=120      # CUBARIUM_GPU=5090, the 5090's selector
perf script -i RUN.data -F comm,tid,time,ip,sym,dso > RUN.script
timeline_serial.py RUN.timeline RUN.script MAIN_TID; tl_parent.py RUN.timeline RUN.script MAIN_TID
```
