# GPU water: what moving Cubarium's water onto the GPU would take

This is a research note for Wrysk. It scopes stage 4 of the sim-speed plan, "tiles or GPU water".
It recommends; it doesn't decide, and it isn't a plan.

Why now: Wrysk, 2026-10-31: "water moving to gpu might be something that could have a big payout,
even in game". The shared maps (stages 1–3) are built. On World 5 the water leg is 48 ms of a
71 ms tick on a dry day, so once the maps land, water sets the tick
(`sim-order-of-magnitude-2026-10-31.md` §6). The render split has merged (main 0ed3f195), and
that was the last thing this scoping waited on.

Conventions:
- A tick is 1/20 s.
- "Measured" means a run path is cited. Every other number is an estimate from the cited
  measurements.
- World 5 is 512 × 256 × 512 cells of 0.125 m: 67.1 M cells and 262,144 columns
  (`runs/sim-10x-probe-2026-10-31/run/worlds/world5/meta.json`).

## 0. What was already tried: the September CUDA trial

This matters more than anything else here. GPU water has been built once.

- **What it was:** the single-source trial (`design/handoffs/voxel-single-source-gpu-trial-2026-09-23.md`,
  branch `rules-trial`). It wrote the exchange once in Rust (`crates/cubarium-rules`), compiled
  it with rustc's nvptx target, and ran it as 5 CUDA kernels with one thread per column.
- **Measured** (commit 8d89ee18): terrarium 256 × 128 × 48, RTX 5080, exchange only, ms a tick.

| driver | steady | shower |
|---|---:|---:|
| reference serial | 7.4 | 12.3 |
| rules serial | 7.1 | 12.2 |
| rules rayon ×16 | 2.3 | 4.3 |
| rules GPU | 5.5 | 6.5 |

- **The GPU kernels took only 1.7 / 2.4 ms.** The copies took 3.7 ms pinned (about 6 pageable),
  because the whole grid went up and down every tick. 16 CPU threads beat the GPU.
- **Parity was statistical, and it held.** Over 1,200 ticks, standing volume, pooled cells and
  lake level agreed to 4 decimals across all four drivers. Falling cells were within 3, against
  a seed spread of ±10,028. Ledger residuals were ≤ 3.3e-8 m³.
- **What came of it:**
  - Main took the per-column rule and the rayon driver (fdeaa703, "Parallel water W1").
  - The CUDA driver stayed on the branch.
  - The rules crate's libdevice FFI was removed under the no-unsafe rule (947ac818). Bringing a
    CUDA driver back needs Wrysk's approval of that FFI. A cudarc kernel launch is `unsafe` too.
- **Lessons that carry over:**
  1. The water state has to live on the GPU. Copying it per tick loses.
  2. The 5 kernels plus host took about a day of agent time, because the rule was already
     restructured per column.
  3. CubeCL rejected `return`, `u128` and `Option`. The rules use `u128` row masks.

## 1. The water leg, phase by phase

Measured on World 5, dry, 10 threads (`runs/sim-10x-probe-2026-10-31/run/arms/base_dry_t10.jsonl`,
the summary's `phases_ms_per_tick`). The phases sum to the 48.1 ms leg exactly. The downpour
and pulse columns are `rain_steady_t10` and `rain_pulse_t10`.

Order: rain, evaporate, then 4 substeps of (infiltrate, fall, exchange), then drain, table,
spring, outlet (`crates/cubarium-voxel-sim/src/lib.rs:1443-1464`, `crates/cubarium-voxel/src/water.rs:523-550`).

| phase | dry | downpour | pulse | reads → writes | shape |
|---|---:|---:|---:|---|---|
| ReadCopy (restore the lend) | 7.1 | 6.4 | 9.0 | read copy → live free (wet rows) and soil (whole, serial clone) | copy; vanishes on GPU (§2) |
| Rain (`deliver_sky`, `water.rs:678-743`) | 0.0 | **11.5** | 0.0 | atmosphere and cloud stores → every sky cell | regular per column, plus one global sum; serial today |
| Evaporate (`water.rs:578-619`) | 2.6 | 5.1 | 6.4 | sky tops → free, ledger | regular per column, plus a sum; serial today |
| Infiltrate (`water.rs:2523`) | 3.4 | 3.5 | 8.0 | free above soil → top soil bucket | per column; buckets in a run list |
| Fall (`water.rs:773-887`) | 5.2 | 3.4 | 8.4 | free → the cell below | column stencil, the easiest |
| Exchange: pipes (`water.rs:1799-1844`) | 10.0 | 8.1 | 52.1 | sky-open stacks, `qx`/`qz` → free, q | 4 column passes per pipe step; a 2-D stencil |
| Exchange: local rule (`water.rs:1668-1693`) | 9.5 | 9.4 | 44.6 | free, void runs, wet masks → free | per column, with neighbour reads; displacement up a neighbour's run is a scattered add |
| Exchange: share (LAKE-SLEEP pools) | 5.5 | 3.3 | 3.4 | sleeping pools → free | irregular (joined pools); exists only because of sleep |
| Exchange: sleep update | 1.0 | 0.6 | 1.4 | masks, free → sleep state | per column; exists only because of sleep |
| Exchange: spring share | 0.03 | 0.03 | 0.04 | aquifer → up to 9 pool columns, nearest first | tiny irregular search |
| Drain (`water.rs:2687-2826`) | 2.1 | 1.8 | 3.7 | soil buckets → lower bucket, aquifer, drip | per column over the run list |
| Water table (`water.rs:1021-1106`) | 0.3 | 0.3 | 0.7 | aquifer head ↔ rows crossed; seeps at a site list | per column, plus a seep site list |
| Spring | 0.0 | 0.0 | 0.0 | aquifer → spring cell | one cell |
| Outlet + lake drain (`water.rs:3215-3328`) | 1.3 | 1.4 | 1.7 | lake floor list ↔ aquifer; outlet cell → export | serial loop over a list, walking up each column |
| **water leg** | **48.1** | **54.8** | **139.5** | | |

Writes from outside the leg, all on the CPU:
- **The plants' drink.** `Settle` is 1.0 ms dry, outside the leg (`lib.rs:1558`,
  `world.rs:2463` `withdraw_pores`).
- **Terrain edits.** `set_material` displaces water (`water.rs:3509-3584`).
- **The ceiling spill.** `spill_to_nearest_void` is a search outward (`water.rs:3598`).
- **Console and map-editor water.**

**What suits a compute shader.** Fall, infiltrate, rain, evaporate, drain, the table and the
pipes are per-column work with fixed neighbours. That is about 70 % of today's leg.
- **Rain and evaporate need a global reduction.** The closed budget reserves a total and
  refunds what the ground refused.
- **The torus wrap and ring walls are arithmetic.** A neighbour index wraps, or the z wall has
  none (`cubarium_rules::wrap`).

**What's irregular:**
- **Displacement in the local rule.** `offer_up_the_run` puts water into the lowest room in a
  neighbour column's run, so incoming offers have to be atomic adds. The trial did this on CUDA.
- **Confined head.** A cell under a roof takes head across 4 local passes a substep
  (`HEAD_PASSES`).
- **Soil buckets.** Each column has a variable number of runs. That's fine on a GPU as a
  compressed list with offsets.
- **Small serial tails:** the lake-drain floor list, the seep sites, the spring pool, the
  outlet, and the ceiling spill (rare). They're small, and they can stay serial on the GPU or go
  to the CPU.
- **Sleep and pools.** On the GPU these would simply be dropped: a GPU runs every wet column for
  less than the bookkeeping costs.

**Data sizes** (from the field types; soil is an estimate, since `soil::MAX_LAYERS` = 8 slots a
run):

| field | 512² × 256 | 1024² × 256 |
|---|---:|---:|
| free, dense f64 (`FreeWater`, `water_journal.rs:502`) | 512 MiB | 2 GiB |
| same, as a u32 fixed-point fill | 256 MiB | 1 GiB |
| CPU today: live plus read copy | 1 GiB | 4 GiB |
| wet, void and soil column masks (2 u128 a column each) | 24 MiB | 96 MiB |
| pipe discharge `qx`, `qz` (f64) | 4 MiB | 16 MiB |
| soil buckets (1–2 runs × 8 slots × f64 a column) | ~16–32 MiB | ~64–128 MiB |
| journal marks (u32 a column) | 1 MiB | 4 MiB |
| the renderer's voxel volume (RGBA8, already on the GPU) | 256 MiB | 1 GiB |

Only 415,446 of 67.1 M cells are wet (0.6 %), in 72,732 columns. The dense free array is about
99 % zeros. At 1024² that is a problem even on the CPU, with or without a GPU.

## 2. What the CPU needs back, and when

**Who reads water:**
- **Animals:**
  - free water by cell (`senses.rs:2326`, `flight.rs:260`, `encounter.rs:1047,1290`);
  - the wet and solid masks (`encounter.rs:979`);
  - pore fill (`body.rs:3970`);
  - the route-water teachers and wade masks (FAUNA-MAPS-3).
- **Plants:** pore by cell for drinking and wilting (`flora step.rs:1677,1799,2341-2380`,
  `cover.rs`, `groundcover.rs`), free water for the standing-support check (`cover.rs:233,1471`)
  and films (`film.rs:122`).
- **The colony:** `free_at` for digs, piles and wear (`colony/src/{pile,commit,wear}.rs`,
  `jobs/dig.rs:252`).
- **Weather and atmosphere:** scalars only (atmosphere, cloud, the evaporation total).
- **The ledger:** scalar in and out totals, and the closed budget's residual.
- **Saves:** the whole free array and the soil buckets, by field name.
- **The renderer:** the journal's changed bricks, then the texels' water and pore bytes.

All of it goes through `VoxelView`, which exposes `free: &[f64]` dense (`world.rs:162-200`). So
the CPU needs a **full mirror** of free and pore water. It can't make do with a list of what
changed.

**Readback per tick if only changed cells come back.** These are estimates, at 8 B a cell (u32
index plus u32 fill), or 12 B with an f64 fill:

| case | cells changed | bytes | PCIe 5 ×16 at ~25 GB/s effective |
|---|---:|---:|---:|
| dry: 29,453 awake columns × 5.7 wet cells a wet column | ~170 k | 1.4–2 MB | ~0.1 ms |
| downpour: rain touches every sky column, plus the top soil buckets | ~260 k + ~260 k buckets | 4–6 MB | ~0.2 ms |
| the bench's pulse: 650 k wet cells | ~650 k | 5–8 MB | ~0.3 ms |

On top of that come the wet masks (8 MiB whole, or deltas), the journal marks (1 MiB, or the
16 KiB brick bitset) and about 20 ledger scalars. **PCIe isn't the cost.** The cost is one
map-and-wait, about 50–100 µs, and scattering the cells into the mirror, about 0.5–2 ms
across threads.

**The sync points fit the overlapped tick naturally.**
- **Today:** at the tick's start, the live water is swapped into a read copy that the bio leg
  reads. The water leg then copies it back before it steps (`lend.rs:66-150`, the restore at
  `lend.rs:156-211`). The 7.1 ms ReadCopy is that restore. Its soil half is a serial whole
  clone (`lend.rs:159`).
- **With the GPU:**
  - The CPU mirror *is* the read copy. The GPU steps water from t to t+1 while the bio leg reads
    the mirror at t.
  - At the tick's end, the CPU waits for the GPU fence, copies the changed cells into the
    mirror, and runs the drink withdrawal (Settle) against the mirror, as it does today against
    the live world after both legs.
  - The CPU's writes (drink, edits, console) are queued as a small delta list that the GPU
    applies first thing next tick.
- **The GPU double buffer is implicit.** The mirror is the frozen copy, so one GPU state plus
  one CPU mirror does the job. ReadCopy disappears, and so do the swap and the restore.
- **A catch for the drink.** `withdraw_pores` returns what each bucket gave. The CPU can cap it
  against the mirror, which equals the GPU's state at the tick boundary, so the ledger stays
  exact.
- **A save** reads the whole state back once: 512 MiB at f64, or 256 MiB fixed point, in about
  20–40 ms per autosave.

## 3. Numerics

**Today.** Free water is an f64 fraction of a cell, and soil buckets are f64 m³. A transfer debits
exactly what it credits, and there is "no quantization term" correcting the ledger
(`water.rs:185-188`). The closed budget is checked to about 1e-9 m³.

Thresholds that any format has to resolve (`config.rs:434-436,493,512-514`, `water.rs:230`):

| threshold | in cells |
|---|---:|
| sleep `eps` | 1e-6 |
| still head | 1e-4 |
| wake (still head × wake factor 2) | 2e-4 |
| minimum spreading depth (1.25e-7 m) | 1e-6 |
| held film (0.5 mm) | 0.004 |
| film retention, rock / soil (2 / 4 mm) | 0.016 / 0.032 |

**f32 has been tried, and rejected.** PA's f32 heads stopped films thinner than about 4e-6 of a
cell from spreading, and cut shower wet cells by 35 %
(`design/handoffs/voxel-water-algorithms-2026-09-22.md:152-154`;
`terrain-generation-briefs-2026-09-21.md:1834`, "f32 heads rejected"). The cause is absolute
height: a head of 100–200 rows in f32 resolves only about 1e-5 cell, so micro-differences
between surfaces vanish.

| option | conservation | films and thresholds | GPU cost |
|---|---|---|---|
| **f32 fills, with compensated sums** | Debit and credit round differently: about 1e-10 m³ a transfer, random-walking to about 1e-7 m³ a tick. The 1e-9 check fails, and a correction term would be new. | Fills are fine (2^-24 ≈ 6e-8 cell). Heads must be built **relative**: integer row difference plus fill difference, never absolute f32 heights, or PA's failure returns. | Fastest. WGSL has no float atomics, so displacement needs a gather or a CAS loop. |
| **u32 fixed point** (1 cell = 2^30 units, headroom for 4 cells of incoming sums) | **Exact.** Every transfer is an integer, debited and credited identically. Ledger sums in u64 resolve 1.8e-12 m³. | Resolution 9e-10 cell, 1,000× under the smallest threshold (1e-6). Heads are an exact integer difference, then f32 for the flux. The pipes' `q` can stay f32: only the volume it moves is quantised. Moves under 1 unit vanish, far below `eps`. Deep soil buckets can exceed 2^32 units, so they need u64 (the `SHADER_INT64` feature) or a coarser unit. | WGSL's `atomicAdd` on u32 is core, so displacement just works. Half the memory of f64. |
| **f64 on the GPU** | Same as today. | Same as today. | Consumer cards run f64 at 1/64 of their f32 rate. Water is memory-bound, so this hurts less than it sounds (the trial's f64 CUDA kernels ran 1.7–2.4 ms on the 5080). Needs wgpu's `SHADER_F64`, which isn't enabled anywhere in `cubarium-gpu` today. As far as I know, SPIR-V's GLSL.std.450 `Pow` is 32-bit only, so Manning's `h^(7/3)` would be computed in f32 anyway. No f64 atomics. Double the memory. |

**Fixed point fits best**: exact conservation, native atomics, half the bytes. The CPU could adopt
it too, which would halve its memory and make the two paths closer. The risk is the same kind
of world shift PA found. A CPU-only experiment can settle that before any GPU code exists (§8).

## 4. Hosts and the CPU path

- **Desktop:** RTX 5090 (studies) and RTX 5080 (display, the game), both PCIe 5 ×16.
- **eidolon:** RTX 3070, driver 615.78. The render core's compute shaders crash its compiler
  (memory: hosts-and-deploy, CORE-3070). A water shader is different code and might compile;
  that's unknown. Studies there could run water on the CPU anyway.
- **EC2 Graviton:** no GPU.
- **voidrunner:** an AMD iGPU, which is weak at f64; fixed point helps there.
- **The Tachyon panel** keeps the CPU path.

So the CPU path stays, as it did on the trial branch.

**What "agree" means.** Bit-identical is never the requirement. Wrysk, 2026-09-23: "i do not care
about bit matching, ever"; GPU/CPU parity is statistical (memory: fast-iteration). It means
what the trial checked:
- both ledgers close;
- over seeds, standing volume, pooled cells, lake level, falling and wet cells, and film area
  agree within the seed spread;
- a picture pair shows the same ponds and falls;
- a paired ecology census reads comparable.

**Maintenance is the real cost.** Water is still changing fast: 46 commits touched
`cubarium-rules/src/water`, `water.rs` or `soil.rs` from 10-15 to 10-31, and 49 in September
(`git log`). With two implementations, every change is made twice. That is exactly what the
trial was meant to avoid (Wrysk, 2026-09-23: that coding time "counts against the speed-up").

Ways to share one source:
- **rust-gpu:** Rust compiled to SPIR-V, fed through wgpu's `spirv` feature, which
  `cubarium-gpu` already enables. Unverified. It probably lacks `u128`, so the masks would
  become u32 words.
- **CubeCL:** rejected the rules' style in the trial.
- **CUDA from Rust:** worked in the trial, but it's `unsafe` FFI and needs Wrysk's approval,
  and it's CUDA-only.
- **Hand-written WGSL beside the Rust rules:** realistic, at the cost of doing every change twice.

Tests:
- small fixtures run on both drivers (a still lake, a U-tube, a roofed passage, film retention
  on a slope, a spill, a dig opening a passage), each with its own tolerance;
- the ledger closing on each;
- a statistical parity run on the labd GPU lane;
- a test that **fails** when a device is present but the kernels don't load. The trial found
  that a skip had hidden a link error.

## 5. In game

- **One wgpu device, one queue.** The hosted renderers share one device (`warm.rs:82`
  `shared_gpu`; memory: renderer-direction). As far as I know, wgpu exposes a single queue, so
  water's dispatches would serialize with the frame's.
  - A 2–5 ms water tick on the 5090 is about 3–8 ms on the 5080. Spread over the 3 frames of a
    tick, that is 1–2.5 ms a frame, or 12–30 % of the 8 ms 4K budget (memory:
    render-performance).
  - A substep per frame is a natural split: 4 substeps a tick against 3 frames a tick.
  - Over a second, it is 8 % or less of the 5090's time, which runs 13–21 % busy in game.
- **Could the world picture read water straight from the GPU?** Yes in principle. The renderer
  already keeps water on the GPU:
  - water is the `g` byte (√fill) and pore the `b` byte of the RGBA8 texel
    (`cubarium-gpu/src/voxel.rs:710-720,836-841`);
  - RC-WATER builds the water surfaces on the GPU from a water volume, keyed by the chunks the
    water changed (`mesh_core/water.rs:1-10`).
  - A GPU water state on the same device could write those bytes, and the change marks, without
    a CPU pack or upload.
- **What the render split means for that** (`crates/cubarium/src/sink/gpu/prepared.rs:1-50`):
  - The presenter alone owns GPU state, and adopts one prepared version at a time, shown whole
    (RB-UNTANGLE-4). Texels and meshes flip in one frame.
  - A water sim on the device would be a second owner. It has to hand over versions the same
    way: water(t) frozen in a buffer the presenter derives texels from during its flip, while
    water(t+1) computes. The packet would say "water version v is in buffer k" instead of
    carrying water bytes.
  - Water would cleanly move into its own volume plane, as the roof and sky planes did, so it
    stops sharing texels with material and parts.
  - The payout: water changes stop forcing brick uploads. In rain the dense share passes ¼, and
    the 256 MiB volume goes up whole in 32 MiB slices (`wgpu_backend/voxel.rs:1680-1683`):
    eight frames at 512².
- **Order matters.** The picture-reads-GPU step is a second build after headless GPU water works,
  and it touches the renderer files RB-UNTANGLE just settled.
- **The camera stays out of the ecology.** Water steps the same whether drawn or not; only the
  picture's source changes.
- **A two-GPU desktop could keep the sim off the display card** (its own device on the 5090).
  That would lose the direct texel path but keep the frame budget whole.

## 6. Options

The baseline is World 5 at 10 threads: water 48 dry, 55 in a downpour, 140 in the bench's
pulse. After the shared maps, the bio leg is about 37–42 ms (55 less the plan's 13–18). The
tick is roughly the longer of water and bio.

The 1024² figures assume water scales with wet area (4×) and gains nothing past 6 threads
(§6 of the sibling note). They are estimates.

- **Sleep may not cost World 5 what it costs the terrarium.**
  - The WATER-AWAKE smoke (a terrarium save, 1 thread) found water 43.0 ms with sleep on
    against 30.8 off, only 9 % of column-substeps asleep, and 73 % of the awake time flicker.
    The flicker is push_own wakes, at 2e-4 cells of head, below the still speed.
  - An older ecology A/B had sleep-on water 13–23 % slower in 9 of 10 pairs.
  - But World 5 had 60 % of its wet columns asleep at the probe's end (29,453 awake of
    72,732), where the smoke had 9 %.
  - So the smoke's −28 % may not carry over. The WATER-AWAKE job hadn't reported when this was
    written (below).

| option | CPU water leg, dry / downpour (ms) | at 1024², dry | GPU time | build | risk |
|---|---:|---:|---:|---|---|
| today | 48 / 55 | ~150–200 | – | – | – |
| **C:** CPU fixes (sleep off or flicker fixed per WATER-AWAKE; parallel soil restore; rain and evaporate parallel or rain into the ground; drain, table and outlet on a 1 Hz clock) | ~30–40 / ~32–45 | ~120–160 | – | small, days | low; the gain depends on WATER-AWAKE |
| **C + tiles** (sibling idea 4) | ~18–30 / ~20–32 | ~60–100 | – | large; rewrites ownership for animals too | build bugs; unmeasured |
| **B:** exchange only on the GPU (pipes, local rule; share and sleep dropped) | ~27–35 / ~30–40 | ~90–130 | 1–3 | medium | 8 transfers and waits a tick (each substep up and down), and fall and infiltrate stay CPU between them; the trial's copy problem in a new form; two exchanges to keep alike |
| **D** (found here): the substep loop on the GPU (rain, evaporate, infiltrate, fall, pipes, local rule, spring share); soil buckets, drain, table, outlet and lake drain stay CPU once a tick, swapping per-column deltas | ~6–10 / ~7–12 | ~20–35 | 2–5 | medium-large, ~3–5 k lines of WGSL and host | infiltration needs the top bucket's room uploaded once a tick; the spring's share comes from the tick-start head (a small statistical change); two copies of the free-water rules |
| **A:** the full leg on the GPU, with the CPU fallback | ~2–5 / ~2–5 (fence, scatter, settle) | ~6–15 | 2–6 (8–20 at 1024²) | large, ~5–8 k lines; every special case twice (seeps, raised lakes, the Core's pump, the founding stream, lake drain, table rows) | the most to keep alike; u64 soil buckets |
| **E:** fixed-point fills on the CPU (u32, the same format D and A would use) | a few ms off memory traffic and ReadCopy | halves the 4 GiB | – | small-medium | the PA-style world shift; tested in §8 |

What it means for the tick:
- **At 512² headless,** if C brings water under about 37–42 ms, water is hidden behind the bio
  leg again, and D or A buy the headless tick little beyond freed cores. The probe says animals
  don't use extra cores yet.
- **At 1024²,** only D or A keep water off the critical path.
- **In game,** D or A free the cores the step fights the packer for, and with §5's second step
  they take water out of the pack and upload. Headless numbers can't measure that; the render
  meter after the RB fixes can.
- **D is most of A's gain for about half its code.** It is the honest version of B: one sync a
  tick, not eight. A can grow out of it, phase by phase.

## 7. Recommendation

1. **First, C's cheap fixes**, driven by WATER-AWAKE's classes: the sleep call (off, or fix the
   push_own flicker), the parallel or partial soil restore in ReadCopy, and the 1 Hz clock for
   drain, table and outlet. That's days, and it gives the honest CPU baseline.
2. **Then, if Wrysk wants 1024² worlds or relief for the game's cores, D in wgpu with u32 fixed
   point.**
   - Start with a spike: fall plus pipes as WGSL on World 5 headless, timed on the 5090 and
     compiled on the 3070.
   - Grow toward A only if the groundwater phases start to show.
   - Keep the CUDA route closed unless Wrysk approves its `unsafe`.
3. **Don't build B.**

**The single measurement that settles it: WATER-AWAKE's World 5 sleep-off arm at 10 threads**,
read against the post-maps bio leg (about 37–42 ms):
- If CPU water falls below the bio leg, C is enough at 512², and GPU water waits for the
  world-size call.
- If it stays above, D is the next build.

## 8. Unknowns, and the measurement for each

1. **CPU water with sleep off or the flicker fixed, on World 5.** Job
   `1031-071259-water-awake-65da` (arms on, off, on, plus classes) →
   `runs/water-awake-2026-10-31/run/`. When this note was written it was queued behind a full
   desktop ("waiting for 10 threads on desktop (reserved): host full") and its folder was empty.
   This note uses the smoke.
2. **GPU time per tick on World 5 under wgpu:** the dispatch count (about 60–70 a tick:
   4 substeps × (infiltrate, fall, pipe passes × CFL steps, local-rule passes)), dense against
   wet-column-list dispatch, and whether the 3070 compiles it. Measure with the spike in §7.2,
   timed by `TIMESTAMP_QUERY` on the labd GPU lane.
3. **Whether fixed point changes the world.** A CPU-only arm can test it with no GPU code:
   quantise every fill to 2^-30 of a cell after each phase (or store u32), then compare standing
   volume, pooled cells, lake level, film area, wet cells and falling cells over seeds against
   f64, within the seed spread, plus a picture pair. If it passes, E can ship on the CPU too.

Smaller unknowns:
- whether wgpu 30 offers a second queue, or a cheap way to interleave water and frame work;
- whether rust-gpu compiles `cubarium-rules` after the `u128` masks are split;
- the real soil bucket count on World 5 (`mem_audit`);
- whether the eidolon scaling arms (`runs/sim-10x-scaling-2026-10-31/`, not in yet) show water's
  6-thread stall on a quiet host.

## 9. Update, 2026-10-31 ~10:05: WATER-AWAKE's World 5 results

Source: `runs/water-awake-2026-10-31/run/report.txt` (job `1031-071259-water-awake-65da`, World 5,
dry, 10 threads, loaded desktop).

- **Sleep off does not help on World 5; it costs a little.** WaterLeg was 48.9 and 46.7 ms with
  sleep on (the arms before and after) against 51.3 ms off. The off arm also ran under heavier
  load: its animals were about 8 ms slower too.
  - Exchange: 25.0 / 24.2 on against 28.1 off. Sleep cuts the rule from 17.6 to 10.2 ms and pays
    6.3 ms for share and sleep.
  - Fall and evaporation cost about 1–1.6 ms more each with sleep on.
  - So the smoke's −28 % did not carry over, and option C's "sleep off" lever is gone.
- **What keeps columns awake** (count arm; 60 % of wet columns asleep):

  | class | share of awake column-substeps | Exchange cost |
  |---|---:|---:|
  | flicker: slow columns that wake on their own push and sleep again | 37 % | ~6.4 ms |
  | other: local-exchange and roofed water, loose columns, slow faces that still mark | 34 % | ~5.9 ms |
  | films that never sleep | 14 % | ~2.4 ms |
  | inside the still-to-wake band | 9 % | ~1.5 ms |
  | water that genuinely moves | 6 % | ~1.1 ms |
  | woken from outside (mostly the outlet) | 0.1 % | — |
  | pools that break up | 0.1 % | — |

  - About 125k sleepers are looked at each window as well.
- **World 5 was still draining from the downpour it was saved in.**
  - Awake columns fell from 34.9k to 26.2k over the 3-minute count.
  - push_own wakes per window fell from 98k to 23k.
  - So part of the flicker is transient. The settled cost will be lower, but a world after every
    rain looks like this.
- **ReadCopy: 7.4–8.0 ms**, of which soil is 3.1–3.3 ms (serial `clone_from`, `lend.rs:159`) and
  free water 4.3–4.7 ms.
  - A parallel, byte-identical soil restore is being built (WATER-RESTORE).
- **What this does to §7.**
  - C's levers are now: the restore (about 3 ms); flicker, films and the "other" class (together
    up to about 10–15 ms of Exchange and Fall, if they could sleep, which is a sleep-rule change
    to design and test); and the 1 Hz clock for drain, table and outlet (about 4 ms).
  - Realistically C reaches about 30–38 ms dry on World 5, close to the post-maps bio leg
    (about 37–42 ms). So at 512² C is roughly enough. GPU water (D) remains the route for 1024²,
    or for freeing the game's cores.

## 10. Update, 2026-11-02: GPU-WATER-SPIKE, fall and pipes in wgpu

Wrysk, 2026-11-02, choosing the GPU spike alongside the CPU fixes: "yeah do 2". This answers
§8.2. Branch `gpu-water-spike`, crate `crates/cubarium-water-gpu` (nothing in the game or the
sim calls it).

**What was built.**
- WGSL ports of fall and the pipes (`src/shaders/fall.wgsl`, `pipes.wgsl`), from
  `cubarium_rules::water::column::fall` and `cubarium_rules::water::pipes`. The CPU rules are
  unchanged, and the pipes read the CPU's own `PipeParams`.
- Fall is one thread a column, walking the wet-row snapshot bottom-up as `host::fall_free`
  does. The rule is sequential up a column and independent across columns, so it ports
  exactly.
- The pipes are already four barrier-separated column passes (scan, faces, limiter, apply)
  with no order dependence. Each pass is one dispatch.
- Sleep and LAKE-SLEEP's pools are dropped, as §1 proposed.
- The bench is `examples/gpu_water_spike.rs`. It runs fixtures, then World 5 on the GPU against
  the CPU rules' own drivers (`host::fall_free`, `pipes::step`, f64, sleep off, 10 threads) from
  the same start, then the timing table.

**Numerics (§3's option, with one change).**
- Fills are u32, 2^30 units to the cell.
- One change from §3: a face's step volume and a column's stack are **u64**, so the device needs
  `SHADER_INT64`. One pipe step can move a whole stack over a sill, and at 2^30 a cell u32
  overflows past 4 cells.
- Heads are exact integer differences of (row, fill) pairs, then f32. Discharges `q` are f32.
- The limiter floors each outflow to whole units and trims the column's total to its water over
  retention. The upstream column writes the one integer both sides read, so the ledger closes
  exactly, and a take can never come up short.
- `cubarium-gpu`'s shared device doesn't request `SHADER_INT64` today. For D it's a one-line
  addition there.

**No sync inside the tick.**
- Each substep's step count is planned on the GPU (`plan`), from atomic maxima: the first scan's
  deepest column and the last call's fastest face.
- Steps 1–15 are indirect dispatches. The ones past the count get zero workgroups.
- That costs dispatches. Dense mode records 266 a tick, and list mode (which gathers the columns
  that can move water each step) records 394. Most are empty at World 5's 1–2 steps a substep.
  The timing table measures what the empty ones cost (`dense-rec4` against `dense`).

**The one readback.**
- At the tick's end, every cell the tick wrote is compacted on the GPU into (cell, fill) pairs.
- That list is copied back and scattered into a CPU mirror.
- The agreement check verifies the mirror equals the GPU state at every checkpoint.

**Measured** (labd job `1102-022320-gpu-water-spike-7b65`, RTX 5090, World 5 dry from the
SIM-10X save, 4 substeps a tick; `runs/gpu-water-spike-2026-11-02/run/report.txt`, `time.txt`,
`agree.txt`):

| config | GPU ms a tick | wall ms a tick (incl. readback wait) | dispatches (live) |
|---|---:|---:|---:|
| dense | 0.32 | 0.78 | 266 (26) |
| list (wet-column lists) | 0.76 | 1.67 | 394 (94) |
| dense, indirect validation on | 1.48 | 2.45 | 266 |
| dense, only 4 recorded steps (`rec4`) | 0.23 | 0.42 | 74 |
| CPU fall + pipes, 10 threads | – | 5.67 | – |

- **Fall + pipes on the GPU cost 0.32 ms of GPU time a tick, against 5.7 ms on 10 CPU threads.**
  Dense beats the wet-column list on World 5. Most of the wall time is waiting for the readback
  (0.76 ms), not GPU work; scatter 0.013 ms, copy 0.025 ms, 512 KB and ~45k deltas a tick.
- By kernel (dense, profiled): faces 0.11, limit 0.11, apply 0.10, scan 0.06 (+0.03 first), fall
  0.05, plan 0.015, compact 0.011 ms. Empty indirect dispatches cost ~0.09 ms (dense vs rec4).
  Keep wgpu's indirect validation off (it costs ~1.2 ms a tick).
- **Agreement over 1,200 ticks:** the GPU ledger residual is exactly 0 units and the mirror
  matched at every checkpoint. Standing volume and pooled cells equal the CPU to the printed
  digits; lake level within 1e-5; wet cells within ±11 of ~416.6k; falling cells within ±15 of
  ~1.1k. Per-column head error max 0.0074 cell, RMS 0.0003; no column off by 0.01 cell or more.
  Fixed-point quantisation at the start: −9.8e-7 cells. Same picture in list mode.
- **Against §6:** D's 2–5 ms GPU estimate for the whole substep loop looks safe, likely low:
  fall + pipes, the bulk of the substep's work, take 0.3 ms. The sync, not the GPU, sets the cost;
  D should overlap the readback with the CPU's bio leg rather than wait on it.

**What's left for the full D.**
- Infiltration needs the top soil bucket's room uploaded once a tick.
- The local rule's displacement needs a u32 `atomicAdd` into a neighbour's run. That fits:
  fills sit at or under 2^30, with headroom to 4 cells.
- Also to port: confined head (`HEAD_PASSES`), the spring's share, and rain and evaporation
  with their reductions.
- The CPU's writes (the drink, edits, the console) come in as a delta list applied first thing
  each tick.
- The spill of water a full column couldn't take (`spill_to_nearest_void`) stays on the CPU,
  fed from the readback's unplaced count.
- Journal marks for the renderer, and §5's second build (the picture reads water on the GPU).
- If the empty dispatches show in the timing, the step plan needs a cheaper form.
- A compile check on a non-NVIDIA driver (eidolon's Navi 10, RADV) is worth one run before
  D, because of `SHADER_INT64` and the u64 arithmetic.
