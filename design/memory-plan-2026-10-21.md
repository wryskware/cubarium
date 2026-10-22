# Memory plan: 512² under 4 GB, 1024² under 8 GB (2026-10-21)

A proposal (CHUNK-PLAN), not a decision. The targets are Wrysk's to veto:
- 512×128×512 under 4 GB resident;
- 1024² under 8 GB;
- VRAM under ~6 GB at 512².

Sizes are area at a fixed height of 128 and a voxel of 0.125 m. 768² has 2.25× the cells and
columns of 512², and 1024² has 4×. GB here means 10⁹ B. "Wide" is the 640×128×96 world
(7.9 M cells, 0.23× 512²).

## One page

**Today** (labd audits of 2026-10-21; §1, §8):

| | wide | 512² |
|---|---|---|
| Sim, accounted (every retained container's capacity) | 0.88 | 3.78 |
| Sim, RSS after founding and the first ticks | 1.09 | 5.26 |
| **Founding peak** (the picker's path: one terrain card drawn, then founded) | **2.77** | **12.87** |
| Renderer, CPU heap rows (59 B/voxel) | 0.47 | 1.98 |
| Outside every row after the first frame (driver, mapped upload memory, allocator) | 4.4 | ≥ 2.3 |
| Whole process after the first frame (RSS + swapped) | 5.8 | ≥ 8.1 |
| VRAM, wgpu's allocator (allocated / reserved) | 0.66 / 1.01 | 1.65 / 1.91 |

Two notes on the 512² figures:
- The 512² run's renderer half ran while the host swapped 4.1 GB of the sim out. Its RSS
  figures there understate the footprint, so the 512² rows are floors.
- **The founding peak alone is 12.9 GB at 512², 29 GB at 768² and 51 GB at 1024².** These
  are the numbers Wrysk quoted.

**Where the memory goes**
- **Founding's transient: 7.0 GB at 512²** (208 B per cell; 243 at wide). It comes from
  habitat seeding and judging:
  - placement and the acceptance check each run 7.0 GB over the 5.9 GB they start from;
  - the picker's terrain draw runs the same seeder on its probe world.

  Most of it is freed but kept by the allocator. After founding, RSS sits 1.5 GB over the
  accounted bytes.
- **Ten dense per-cell arrays in the sim.** Together they cost 101.6 B for every cell, though
  their data lives on a few percent of the cells. They hold 90 % of the accounted bytes:
  - water exchange scratch, 40.7 B/cell;
  - drink totals, 16;
  - sky memo, 8 + 8;
  - free water, 8 + 8;
  - open air, 4;
  - live grid, 3;
  - material and soil buckets, held twice.

  Each second copy belongs to the overlapped tick's read copy. **Capacity is resident**: 90 %
  of the big allocations' pages are in RAM at 512² (95 % at wide).
- **The renderer's CPU side.** Dense per-voxel grids take 59 B/voxel. A full-world upload ring
  takes another 25 B/voxel of mapped host memory (0.84 GB). On top of that, the first frame
  adds 2–4 GB that no row holds. Its size did not grow from wide to 512².

**The three biggest wins**
1. **Founding's transient** (FOUND-PEAK, with ALLOC). Bound the seeding step the probes name
   (§2) and return freed pages. This takes the peak from 12.9 GB to about the resident set. It
   is the machine requirement today.
2. **Water into column segments** (the exchange scratch, then free water). The water arrays
   are kept only for 16-row segments of wet columns and their neighbours. 22 % of the columns
   are wet at 512², with 5.6 wet cells each. This saves 1.8 GB at 512², 4.0 GB at 768² and
   7.2 GB at 1024². It is the largest steady cut and the riskiest one, because it touches the
   hottest loop.
3. **The renderer's world-sized memory.**
   - Sparse CPU grids (RENDER-SPARSE) take 59 → ~17 B/voxel, saving 1.4 / 3.2 / 5.7 GB.
   - An upload ring sized for one frame's dirty bricks (UPLOAD-RING) saves 0.8 / 1.8 / 3.3 GB.
   - Next to these, the first frame's 2–4 GB outside every row (DRIVER-MEM) has to be found
     and cut. It alone puts the 512² target out of reach.

**The first package** is DRINK-SPARSE. It saves 0.54 / 1.20 / 2.14 GB by changing one struct
in one file.

**After the plan** (§5):
- **The world-sized memory** falls to ~1.4 GB at 512², 2.3 at 768² and 3.6 at 1024². This is
  the sim plus the renderer heap plus the ring, with the renderer streaming at 1024².
- **The resident set** is that plus the fixed part. With today's ~3 GB fixed part it comes to
  4.4 / 5.3 / 6.6 GB; with 1 GB it comes to 2.4 / 3.3 / 4.6 GB.

**What each size needs**

| Size | Needs |
|---|---|
| **512² < 4 GB** | The sim and renderer cuts, plus a first-frame fixed part of at most 2.6 GB. |
| **768²** | Fits in 6 GB with the same cuts. |
| **1024² < 8 GB** | Either renderer streaming (CPU pack data only for chunks near the camera) or a fixed part of at most 2.7 GB, plus a founding transient of about 10 B/cell (1.3 GB) at most. Otherwise the scale direction's bigger sim voxels (§6). |

## 1. Today's numbers

Evidence: `runs/lab/<job>/run/stdout.log` for the jobs in §8. The audit prints three kinds of
lines:
- **ROW lines:** capacity, used, slack, bytes per world cell, field.
- **RES lines:** resident, swapped and capacity per allocation of 1 MiB or more.
- **MEM lines:** stage, seconds, RSS at the stage's end, and the stage's own peak.

| Row (512², capacity) | MB | B/cell | What it holds |
|---|---|---|---|
| `world.water_scratch` | 1367 | 40.7 | exchange heads, two drive buffers, proposals, deltas (5 × f64 per cell) + 3 row masks per column |
| `flora.drink.0.cell` | 537 | 16 | per cell `[asked, got]` of the plants' drink |
| `world.free`, `lagged_world.free` | 268 + 268 | 8 + 8 | free water per cell (f64) |
| `world.sky_memo`, `lagged_world.sky_memo` | 268 + 268 | 8 + 8 | each cell's sky visibility once asked (AtomicU64) |
| `fauna.open_air.comp` | 134 | 4 | flyers' air: a component id per cell |
| `fauna.grid_scratch` cells, flat, volume | 34 + 34 + 34 | 3 | live occupancy byte + two body counts per cell |
| `world.material`, `lagged_world.material` | 34 + 34 | 1 + 1 | terrain |
| `soil.slots` (both) | 39 + 39 | 2.3 | pore water buckets |
| masks (solid, void runs, wet columns, lend, touched) | 46 | 1.4 | bits per cell |
| everything else | 371 | — | route graphs ~150 (terrain shape, adjacency, lines), senses 57, route L0 ~25, lists |
| **accounted** | **3779** | **112.6** | |

**By system** (512², picker path, 1021-094545-…-512-f09a), each as capacity / resident GB:

| System | Capacity | Resident |
|---|---|---|
| world | 2.01 | 1.91 |
| lagged world | 0.64 | 0.64 |
| flora | 0.57 | 0.26 |
| fauna | 0.49 | 0.41 |
| senses | 0.06 | 0.06 |
| lend | 0.01 | 0.01 |

- **Resident against capacity.** Of 3.66 GB in allocations of 1 MiB or more, 3.28 GB is
  resident (90 %). Every water scratch buffer, both free arrays and both sky memos are
  resident in full. The flora gap is the drink totals. At wide it is 764 of 805 MB (95 %). So
  the plan budgets capacity.
- **Retained memory.** RSS after the first ticks is 5.26 GB against 3.78 GB accounted. The
  1.5 GB gap is founding's freed memory still held by the allocator, plus the binary and small
  heaps.

**The renderer at 512²: 1.98 GB of CPU heap rows, 59 B/voxel**

| Row | B/voxel |
|---|---|
| free-water mirror | 8 |
| upload staging's voxel copy | 8 |
| animal grid | 6 |
| CPU texels (`delta.master`) | 4 |
| stand grid | 4 |
| stand owner grid | 4 |
| glow light grids | 6.4 |
| roof and sky staging | 4 |
| three soil copies | 3.5 |
| material copy, mesh solid, pose, sky light, roof, roof materials | 1 each |

Wide measures the same per voxel (0.47 GB).

**VRAM at 512².** wgpu holds 1.65 GB allocated in 1.91 GB reserved, as 160 allocations.
- The **frame upload ring** is 0.84 GB: 2 slots, each sized for a whole-world upload, mapped
  for writing, so it lives in host memory.
- Device-local, world-sized:
  - voxel cells, 134 MB;
  - the core's sky cut cells, 134 MB;
  - plant depth and ids, 50 MB each;
  - roof, 34 MB;
  - sky visibility, 34 MB.
- Screen-sized: figure buffers ~0.16 GB.

VRAM at 1024² today would be about 4–5 GB, of which the ring is 3.3 GB. That is under the
6 GB line, so no VRAM cut is needed for its own sake.

**What the world holds** (512² CENSUS; wide is within a few points):
- **Air:** 86 % of the cells, nearly all above the column tops; under-roof air is 0.1 %.
- **Air touching a solid face:** 0.87 %.
- **Wet cells:** 0.96 % (321 k), in **22 % of the columns** (57.6 k of 262 k). That is 5.6 wet
  cells per wet column on average; the deepest wet column holds 29.

These are the densities the segment stores are sized by.

## 2. The founding peak

The game founds in-process. It runs `draw_terrain` for each picker card, then `found_terrain`
on the picked one (`cubarium-session/src/founding.rs`). So the founding peak is the game's
peak. The audit now founds the same way and prints each phase's own peak.

| Stage (MEM lines) | wide: s / RSS end / peak (GB) | 512²: s / RSS end / peak (GB) |
|---|---|---|
| terrain draw (generate, probe clone, 40-tick settle, feasibility) | 17 / 0.69 / **2.66** | 131 / 5.78 / **12.04** |
| founding start (layers, clone of the card) | 2 / 0.70 / 0.76 | 19 / 5.89 / 5.89 |
| settle, shower, drain, lake rest, stream watch | 21 / 0.80 / ≤ 0.80 | 130 / 5.85 / ≤ 6.00 |
| placing | 8 / 0.92 / **2.71** | 66 / 5.80 / **12.87** |
| acceptance | 3 / 0.97 / **2.77** | 17 / 5.83 / **12.76** |
| first ticks (read copy, drink totals) | 3 / 1.09 / 1.09 | 17 / 5.26 / 6.45 |
| renderer build | 22 / 2.14 / 3.88 | 31 / 3.59 / 6.14 (the host swaps the sim out) |
| first free-camera frame (pipelines compiled here: no warm cache) | 58 / 5.59 / **5.81** | 65 / 4.04 / 5.97 |

**The cause.** Three steps each run 7.0 GB over the RSS they start from at 512² (1.9 GB at
wide). That is 208–243 B per cell, linear in area:
- the picker's draw;
- placement;
- the acceptance check.

They share code. The draw's feasibility check (`cubarium-voxel-sim/src/found.rs:572`) *is* the
seeder, and the acceptance check runs on a probe world (`found.rs:647`). So the transient is
in **habitat seeding and judging**: `habitat.rs:743` `seed_pre_rolled_watched` and
`habitat.rs:2230` `accept`.

It is not in the water: the pre-roll stays inside what the draw left. It is not in the world
copies either: those are 0.4 GB each.

Candidates read in the code:
- **Route graphs and route maps.** Every lineage's route graph and route map is built afresh
  for placement and again for the check (`habitat.rs:1443, 2336`; `RouteGraph::build`,
  `cubarium-voxel-fauna/src/encounter.rs:1306`). Each exports usize CSRs.
- **The glowcap light gate.** It makes a hypothetical full glowcap stand on **every support
  face** and runs the light model over all of them, once per founder size
  (`habitat.rs:898-913`, `cubarium-voxel-flora/src/lib.rs:6384`).

The probes run (§8) builds each of these alone and names the one.

**What the allocator keeps.** At 512² the draw returns with RSS at 5.78 GB while it hands back
one bare world (~0.4 GB). About 5 GB is freed but kept, and the pre-roll reuses it (RSS does
not grow through the shower). 1.5 GB of it is still held after the first ticks. A second 512²
run, with glibc's arena and threshold knobs set, says how much of that comes back (§8).

**What the game adds**
- It draws its cards **in parallel**, a thread each
  (`cubarium-session/src/session.rs:575-621`). Two 512² cards run two such draws at once.
- It founds on a **clone** of the picked card (`session.rs:710`).
- It keeps every card until founding ends (`session.rs:761`).

LIVE-512 (§8) measures the app.

**Cuts (FOUND-PEAK)**
- **The step the probes name.** Build each lineage's graph once and hand it from placement to
  the check. Bound the glowcap gate to the sites that pass the cheaper gates first, or
  evaluate it in chunks of sites: it only asks "is this face dark enough at each size".
  Target: a transient of 10 B/cell or less (1.3 GB at 1024²).
- **The settled world.** Drop its water scratch before the placement tries, since nothing
  steps it again: −1.37 GB at 512². Place the last try on the settled world itself: −0.4 GB.
- **The picker:**
  - draw one card at a time;
  - drop the probe as soon as its verdict is read;
  - move the picked card's world out of its slot instead of cloning it;
  - drop the other cards when founding starts, and regenerate them from their seeds if the
    player goes back.
- **ALLOC** (§3.10): return freed pages after each phase.

## 3. Structure by structure

Each entry covers:
- what the structure holds and who touches it;
- whether it must be dense;
- the cut, with bytes saved at 512² / 768² / 1024² (capacity);
- its cost and risk.

Conservation must hold. Determinism is not required, but most cuts change only where bytes
live, so the water stays bit-identical.

### 3.1 Water exchange scratch: 40.7 B/cell, 1.37 / 3.08 / 5.47 GB

`cubarium-rules/src/water/host.rs` `Scratch`, owned by the world
(`cubarium-voxel/src/water.rs:1447`). It holds:
- `head`, `drive[2]`, `proposed` and `delta`, each an f64 per cell (`ensure` at host.rs:142);
- `full`, `confined` and `touched`, each a u128 per column word.

Each substep reads and writes it only for wet columns and the cells their proposals land in:
`layout.column(wet, col)` skips dry ones, and a sleeping column keeps its heads. It is dense
only because it is indexed by cell. The layout is plane-major (`y·plane + col`): one column's
cells are 2 MB apart at 512², so the cache misses are paid today.

**Cut, WATER-SEGMENTS**
- **Storage:** a segment table per column (8 × u32 for 16-row segments) and a pool of 16-row
  segments of the five buffers.
- **When segments are made:** for wet columns, and for the rows of their four neighbours that a
  proposal can reach, before each exchange, so the parallel phases never allocate. A segment is
  freed after its column has been dry a while.
- **Size:** planned at 30 % of columns wet with 1.3 segments each (512² measures 22 % at 5.6
  cells each), which is 4.9 % of the cells: ~86 MB at 512². Saves **1.28 / 2.88 / 5.12 GB**.
- **Cost:** one table read per column per phase. Against that, a column-contiguous layout is
  kinder to the cache than today's. The arithmetic and its order are unchanged, so results
  match bit for bit; the tests check this.
- **Risk:** high. It is the hottest loop, and both the serial and the parallel drivers change.
  The bounded package is the scratch only, with free water untouched.

### 3.2 Free water: 8 B/cell, twice

`World::free` (`world.rs:1021`) is exposed as `VoxelView::free: &[f64]` (`world.rs:155`). It is
zero in every dry cell. The read copy holds the other buffer of the swap (`lend.rs:123`).
Readers: ~170 indexed reads and ~30 iterations of a `.free`, in 39 files. 20 of those reads are
inside `cubarium-voxel`, and a few are the renderer's own mirror.

**Cut, FREE-SEGMENTS**
- Free water lives in the same segments.
- A `FreeView` with `at(i)` and an iterator over wet cells replaces the slice.
- The lend swaps segment pools, not arrays.

Saves **0.51 / 1.15 / 2.04 GB** (both copies). Risk is medium: the change is mechanical but
wide. Saves and the renderer's snapshot read through the new view (the snapshot already
carries free water sparse, `snapshot.rs:85`).

### 3.3 Sky memo: 8 B/cell, twice

`SkyMemo` (`world.rs:1138`) is a `Box<[AtomicU64]>` over every cell, filled with the empty mark
on first use (`world.rs:1190`), so it is resident in full. A clone starts empty, and the read
copy fills its own as the plants and animals ask through it.

Readers ask only near surfaces:
- plant gates and light;
- the animals' light receptor;
- vines;
- the renderer's sky plane.

Air touching a solid is 0.9 % of the cells.

**Cuts**
- **SKY-SHARE:** one memo behind an `Arc`, shared by the live world and its read copy. They
  have the same terrain and version after every lend, and the cone `follow` runs once. Saves
  **0.27 / 0.60 / 1.07 GB**; risk low.
- **SKY-PAGED:** 16-row column segments, allocated on first query: ~50 MB at 512² for 1.5
  segments per column. Saves **0.22 / 0.49 / 0.87 GB** more.

Storing u16 instead of f64 bits would quarter the memo again, but it changes values by up to
1.5·10⁻⁵. It is not needed.

### 3.4 The read copy (`LaggedWorld`): 0.64 GB

`cubarium-voxel-sim/src/lib.rs:131-147`. It is made at lib.rs:772 by cloning the world on the
first overlapped tick. `take_readable_from` (`lend.rs:65`) swaps free water and soil in, and
copies the terrain when it moved. It lets the water leg run beside the plants and animals;
dropping it would put the water back in series (47 ms per tick at 512²).

**Keep it, and shrink what it holds**
- FREE-SEGMENTS and SKY-SHARE take 0.52 GB of its 0.64 GB.
- MATERIAL-SHARE, an `Arc` material copied on a terrain edit only, takes 34 / 76 / 134 MB more.

What stays is the soil buffer of the swap.

### 3.5 Drink totals: 16 B/cell, 0.54 / 1.21 / 2.16 GB

`cubarium-voxel-flora/src/step.rs:1493` `DrinkScratch::cell` is a `Vec<[f64; 2]>` over every
cell (sized at step.rs:1750), plus a touched bit per cell. It is written only where a root's
demand lands: ~151 k cells at 512² (`drink.0.batch` used 2.42 MB at 16 B each). The wants are
already filed by band.

**Cut, DRINK-SPARSE:** per-band totals keyed by cell (a sorted run per band, or a small map),
summed in the same order, so the drink and the ledger come out to the bit. ~6 MB. Saves
**0.54 / 1.20 / 2.14 GB**. Risk low; one file.

### 3.6 The flyers' open air: 4 B/cell, 0.13 / 0.30 / 0.54 GB

`cubarium-voxel-fauna/src/flight.rs:1417-1505` keeps a component id per cell from a flood fill,
rebuilt every `egg_air_refresh_s` (`lib.rs:6302`). The only reader asks "is this cell in the
largest component" (`cell_is_open`, flight.rs:1498).

**Cut, OPEN-AIR-BITS:** one bit per cell for the largest component, flooded with a visited
bitset and per-component cell lists instead of a dense label array. Saves
**0.13 / 0.29 / 0.52 GB**, and as much again transiently at each rebuild. Risk low.

### 3.7 The animals' live grid: 3 B/cell, 0.10 / 0.23 / 0.40 GB

`live_grid.rs:126-140, 267-289` keeps, for ~750 animals:
- an occupancy byte per cell (stand classes, pools, body bits);
- two body counts per cell.

**Cut, GRID-COUNTS:** the counts become maps from cell to count. Saves
**0.07 / 0.15 / 0.27 GB**. The occupancy byte stays dense for the cone's sampling.

### 3.8 Terrain, soil, masks: keep

- Material, 1 B/cell, is the terrain.
- Soil buckets, 1.16 B/cell, are the water table's state.
- The bit masks are 0.125 B/cell each.

Together that is ~0.2 GB per world copy at 512².

### 3.9 Per-face data: 0.37 GB at 512², 1.5 at 1024²

- route graphs (`encounter.rs:595-620`: terrain shape, adjacency and line CSRs of u32),
  ~150 MB;
- route L0;
- senses: three detritus fields on one graph, 57 MB;
- flora and fauna lists.

These scale with surface, not volume. They are fine at 512² but a fifth of the budget at 1024².
ROUTE-NARROW takes ~0.3 GB there: byte edge codes in place of u32 targets, and lines shared
with the adjacency where they are equal. Later.

### 3.10 The allocator: retention and residual

After founding, RSS exceeds the accounted bytes by 1.5 GB at 512². That is glibc keeping freed
transients (pool threads' arenas, and buffers under its 32 MiB dynamic mmap threshold), plus
the binary, stacks and ECS heaps.

**ALLOC**
1. **Try the env knobs first,** measured in the §8 run: `MALLOC_ARENA_MAX=2`,
   `MALLOC_MMAP_THRESHOLD_=1048576`, `MALLOC_TRIM_THRESHOLD_=32 MiB`. If they help, set them in
   the game's launcher.
2. **Otherwise, swap the global allocator** for one that returns pages: `mimalloc` or
   `tikv-jemallocator` as `#[global_allocator]`, with no `unsafe` of ours.

`malloc_trim` would need FFI `unsafe`, so it is not on the table.

### 3.11 The renderer: 59 B/voxel of CPU grids, 25 B/voxel of upload ring, and the first frame

**CPU grids** (§1's renderer table): 1.98 GB at 512², 4.5 GB at 768², 7.9 GB at 1024².

**Cut, RENDER-SPARSE:**

| Change | Saves (B/voxel) |
|---|---|
| Stand, owner, animal and pose grids become maps over the cells each rebuild stamps (the `stamped` lists exist, and the packer walks them) | −15 |
| The mirror moves onto FREE-SEGMENTS | −8 |
| Staging holds only the dirty bricks, and the full upload is chunked | −8 |
| Glow grids are kept in bricks around the emitters | −6 |
| One shared soil copy | −2.5 |
| Uniform 8³ bricks of the CPU texels are stored once | −3 |

That takes ~59 → ~17 B/voxel: **−1.4 / −3.2 / −5.7 GB**.

The camera decides drawing only (Wrysk, 2026-10-18). So the renderer, unlike the sim, may also
keep CPU-side pack data only for chunks near the camera (RENDER-STREAM). At 1024² that is the
difference between 2.3 GB and ~0.6 GB. The picture is unchanged, and parity captures prove it.

**Upload ring** (`cubarium-gpu/src/wgpu_backend/voxel.rs:960-979`, `upload.rs:87`). Each of
`STAGING_RING` (2) slots holds a whole-world upload, mapped at creation: 0.84 GB at 512²,
3.3 GB at 1024², in host memory.

**Cut, UPLOAD-RING:** size the ring for one frame's dirty bricks (the `brick_capacity` term).
The rare full upload goes through it in pieces over several frames, or through a one-shot
buffer dropped after use. Saves **0.77 / 1.82 / 3.28 GB**. Risk is low to medium: the first
frame may take a few frames to fill.

**The first frame's fixed part (DRIVER-MEM).**
- At wide, the first free-camera frame adds 3.35 GB of RSS that no row holds, and takes 58 s.
- At 512² the gap outside the rows is at least 2.3 GB, measured under swap. It did not grow
  with the world.

The 58–65 s says the pipelines are compiled there, cold. The candidates:
- the driver's compiler memory, kept by the allocator;
- many pipeline variants;
- mapped buffers.

The probes run's SMAPS lines split it into heap, anonymous maps and device maps (§8). The cuts
the code supports: a wgpu `PipelineCache` kept on disk (it also removes the minute-long first
frame), pipelines compiled on fewer threads or before the world is founded, and ALLOC for the
compile threads' arenas. **This part, not the world-sized memory, decides the 512² < 4 GB
target**, and it belongs to the renderer lane.

### 3.12 VRAM

512² uses 1.65 GB, of which 0.84 GB is the ring. 1024² today would use ~4–5 GB, of which the
ring is 3.3 GB and the world textures ~1.3 GB. After UPLOAD-RING, 1024² would use ~1.5–2 GB.
Nothing else is planned.

## 4. Packages, in order

Every package follows the same rules:
- it is one worker package with its own tests;
- the water, founding and renderer packages get a separate test-author pass;
- there is a 512² audit through labd before and after;
- it makes no look change.

The two lanes touch different files, so they run side by side.

**Sim lane**

| # | Package | Where | Saves at 512² / 768² / 1024² | Risk | Tests |
|---|---|---|---|---|---|
| 1 | DRINK-SPARSE | flora `step.rs` | 0.54 / 1.20 / 2.14 GB | low | drink totals and per-stand takes equal the dense version on hand-built worlds; ledger conserves |
| 2 | FOUND-PEAK | sim `habitat.rs`, `found.rs`, session founding | peak: the probes' step, 7.0 / 15.7 / 27.9 GB of transient → ≤ 10 B/cell; plus 1.8 GB of held copies at 512² | medium | founding results unchanged on hand-built worlds; per-phase peak lines before/after |
| 3 | ALLOC | game launcher env, or a global allocator | the 1.5 GB retained after founding at 512² (measured first) | low | RSS after each phase, A/B |
| 4 | SKY-SHARE | voxel `world.rs`, `lend.rs` | 0.27 / 0.60 / 1.07 | low | a read copy's sky equals the live world's across digs and lends |
| 5 | OPEN-AIR-BITS | fauna `flight.rs` | 0.13 / 0.29 / 0.52 | low | `cell_is_open` equals the dense build on hand-built worlds |
| 6 | GRID-COUNTS | fauna `live_grid.rs` | 0.07 / 0.15 / 0.27 | low | live view readings equal `build_occupancy_as` (the existing oracle) |
| 7 | WATER-SEGMENTS | rules `water/host.rs` | 1.28 / 2.88 / 5.12 | **high** | serial and parallel exchange bit-identical to the dense scratch over showers, lakes, caves, sleep; segments grow at a spreading film's edge |
| 8 | FREE-SEGMENTS | voxel `world.rs`, readers in 39 files | 0.51 / 1.15 / 2.04 | medium | every view read equal; partial lend restore equal; saves round-trip |
| 9 | SKY-PAGED | voxel `world.rs` | 0.22 / 0.49 / 0.87 | low | memo reads equal the direct call |
| 10 | MATERIAL-SHARE | voxel `lend.rs` | 0.03 / 0.08 / 0.13 | low | read copy terrain equal after digs |
| 11 | ROUTE-NARROW | fauna `encounter.rs`, route L0 | ~0.07 / 0.17 / 0.3 | medium | every route answer equal (the S-series field checks) |

**Renderer lane**

| # | Package | Where | Saves at 512² / 768² / 1024² | Risk | Tests |
|---|---|---|---|---|---|
| R1 | DRIVER-MEM | gpu pipelines, app start | the first frame's 2–4 GB fixed part (after SMAPS names it) | medium | RSS after the first frame, A/B; parity |
| R2 | UPLOAD-RING | gpu `voxel.rs`, `upload.rs` | 0.77 / 1.82 / 3.28 | low–medium | parity after a full upload and after digs |
| R3 | RENDER-SPARSE | `cubarium` packer, `stand.rs`, `animal.rs`, gpu staging | ~1.4 / 3.2 / 5.7 | medium | parity panels 0 px differ |
| R4 | RENDER-STREAM | packer and staging by chunk | 1024²: ~1.7 GB of R3's remainder | medium | parity at every camera position |

Order:
1. Sim packages 1–6 (cheap and safe, plus the peak), with R1 measured beside them.
2. The water pair, 7 and 8: one worker can take them in sequence.
3. The renderer's world-sized cuts.

## 5. Predictions

The capacity model takes each package's new bytes at 512² from the audit rows and the planning
densities (§3.1, §3.3), then scales by area.

**World-sized memory, cumulative** (GB): sim accounted + renderer heap + upload ring.

| After | 512² | 768² | 1024² |
|---|---|---|---|
| today: 3.78 + 1.98 + 0.84 | 6.60 | 14.9 | 26.4 |
| 1 DRINK-SPARSE | 6.06 | 13.6 | 24.2 |
| 4–6 SKY-SHARE, OPEN-AIR-BITS, GRID-COUNTS | 5.59 | 12.6 | 22.3 |
| 7 WATER-SEGMENTS | 4.31 | 9.7 | 17.2 |
| 8–10 FREE-SEGMENTS, SKY-PAGED, MATERIAL-SHARE | 3.56 | 8.0 | 14.2 |
| R2 UPLOAD-RING | 2.79 | 6.2 | 10.9 |
| R3 RENDER-SPARSE | 1.38 | 3.0 | 5.3 |
| R4 RENDER-STREAM (renderer heap held at 512²'s 0.57) | 1.38 | 2.3 | 3.6 |

**Resident set** = world-sized + the fixed part F (the driver, allocator retention, the binary,
and Godot's own share, which LIVE-512 measures).
- F is ~3 GB today. The world-sized table counts the ring separately, but at 512² the ring may
  sit inside F's measurement too, so today's total may be overstated by up to 0.8 GB.
- Rows below are all packages done.

| F | 512² | 768² | 1024² (with R4) | 1024² (without R4) |
|---|---|---|---|---|
| 3 GB (today's) | 4.4 | 5.3 | 6.6 | 8.3 |
| 1 GB (R1 + ALLOC) | 2.4 | 3.3 | 4.6 | 6.3 |

**Peak** = the resident set while founding + founding's transient T.
- **Today:** T is 208 B/cell over a base the draw already inflated. The peak is 12.9 / 29 /
  51 GB.
- **After FOUND-PEAK:**
  - the base is the sim's founding-time share plus one card (a bare world, ~3.5 B/cell after
    the segment stores);
  - T is the bounded step, targeted at ≤ 10 B/cell.

  That gives 512² ≈ 0.74 + 0.12 + 0.34 = 1.2 GB, 768² ≈ 2.7 GB and 1024² ≈ 4.8 GB, plus F if
  the renderer is up during founding.
- **1024² < 8 GB** therefore needs T ≤ ~10 B/cell with F = 3, or founding done before the
  renderer starts.
- **A wetter world** costs ~56 B more per segment cell (the scratch and both free copies).
  That is ~60 MB at 1024² for each further 5 % of columns wet.

**The 4 GB target at 512² stands or falls on F.** The world-sized cuts bring 512² to ~1.4 GB.
With F at today's ~3 GB the process is ~4.4 GB. That is a renderer question, not a sim one:
the probes run's SMAPS lines and LIVE-512 say what F is.

## 6. Where 1024² < 8 GB is out of reach, and bigger sim voxels

At today's 0.125 m voxel, 1024² < 8 GB is reachable only with all of these:
- the sim cuts (2.9 GB left);
- UPLOAD-RING and RENDER-SPARSE;
- either RENDER-STREAM or F ≤ 2.7 GB;
- ALLOC;
- a founding transient of 10 B/cell or less.

Missing any one of the big ones puts 1024² at 8–14 GB. Whatever the stores, what remains after
the cuts scales with area: per-face data (§3.9, 1.5 GB) and soil and terrain (0.8 GB).

**Bigger sim voxels** (memory `scale-direction.md`) cut every remaining sim row by the cell or
face ratio. A 0.25 m sim grid under a 0.125 m terrain and render has 1/8 the cells and 1/4 the
faces. The sim at 1024² then falls from ~2.9 GB to ~0.6 GB, and founding's transient falls with
it, since it is per face and per site.

What it takes:
- material kept at render resolution, for drawing and digging;
- a coarse sim grid derived from it (water, soil, sky, flora sites, route faces);
- organism graphics at today's resolution;
- the renderer reading water and plants from the coarse grid.

That is the scale direction's large package, and the terrain's look at a coarser voxel is
Wrysk's call. It is not needed for 768². For 1024² it is needed only if the renderer packages
or the founding cut fall short.

## 7. The audit, fixed (this package)

`crates/cubarium/examples/mem_audit.rs`, commits 9e02f9b5, 44895658 and 7ef46904:
- **The renderer half** draws one app-look frame through `free_frame`, the app's path (an
  upload-only walk frame retires before the render core is built). VRAM comes from wgpu's
  allocator report, every buffer and texture by label (`VROW`, `VRAM`).
- **`founding=picker`** (default) founds the way the game's picker does. A watcher prints each
  stage's own peak RSS (`MEM` lines; VmHWM is reset through `/proc/self/clear_refs`).
- **`CENSUS`** counts air under and over the column tops, air touching solid, and wet cells and
  columns.
- **Resident pages.** Every allocation of 1 MiB or more carries its address range, and the
  audit reads `/proc/self/pagemap` for its resident pages (`RES` lines, by system). The water
  scratch reports its buffers separately. This is accounting only, in `memory.rs`, `water.rs`
  and `host.rs`.
- **`probes=on`** runs founding's big steps again one at a time, each its own `MEM` stage.
- **`SMAPS` lines** give resident bytes by mapping: heap, anonymous, device maps and libraries.

## 8. Readings

| labd job | What it answers | State |
|---|---|---|
| 1021-080052-mem-audit-{512-33ee,wide-b2db} | the first tables (unwatched loop; renderer half failed) | read |
| 1021-094545-chunk-plan-mem-audit-wid-bac9 | wide: phases, residency, CENSUS, renderer rows, VRAM | read |
| 1021-094545-chunk-plan-mem-audit-512-f09a | 512²: the same | read (renderer half under swap) |
| 1021-094653-chunk-plan-mem-audit-512-88f9 | 512² under the glibc knobs: retention and peak | running |
| 1021-095922-chunk-plan-mem-audit-wid-5887 | wide, probes and SMAPS: which step is founding's transient; what F is made of | queued (GPU) |
| 1021-085025-live-512-64a7 (LIVE-512) | the real app's RSS at 512² | queued |

Each writes `runs/lab/<job>/run/stdout.log`. To read one:
`grep -E '^(MEM|CENSUS|TOTAL|RESIDENT_TOTAL|VRAM |SMAPS)'`.
