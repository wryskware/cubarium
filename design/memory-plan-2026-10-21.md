# Memory plan: 512² under 4 GB, 1024² under 8 GB (2026-10-21)

A proposal (CHUNK-PLAN), not a decision. Targets are Wrysk's to veto: 512×128×512 under 4 GB
resident, 1024² under 8 GB, VRAM under ~6 GB at 512². Sizes are area at fixed height 128,
voxel 0.125 m: 768² is 2.25× the cells and columns of 512², 1024² is 4×. GB here is 10⁹ B.

## One page

**Today, 512², seed 1** (labd 1021-080052-mem-audit-512, sim layers only, just founded):

| | GB |
|---|---|
| Accounted (every retained container's capacity) | 3.78 |
| RSS after founding + 0.1 sim min | 4.72 |
| **Peak (VmHWM), set during founding** | **10.5** |
| A 60-min headless 512 run's peak (scale spike, `/usr/bin/time`) | 12.1 |
| Renderer CPU side (dense per-voxel grids, ~30 B/voxel; estimate) | ~1.0 |

Everything scales with area, so today's code would need about **27 GB at 768² and 48 GB at
1024²** at peak, and 13 / 23 GB resident with the renderer.

**Where it goes.** 90 % of the accounted bytes (3.41 of 3.78 GB) are ten dense per-cell
arrays, 101.6 B for every cell of the world, holding data that lives on a few percent of the
cells: the water exchange's scratch (40.7 B/cell), the plants' drink totals (16), the sky
memo twice (8 + 8), free water twice (8 + 8), the flyers' open air (4), the animals' live grid
(3), material twice, soil buckets twice. The second copies are the overlapped tick's read copy
(`LaggedWorld`). The rest (0.37 GB) is per-face and per-animal data: route graphs, senses,
lists. The founding peak is a further ~5.8 GB on top of the resident set.

**The three biggest wins**

1. **Water into column segments** (exchange scratch, then free water): store the water arrays
   only for 16-row segments of wet columns and their neighbours. −1.8 GB at 512², −4.0 at 768²,
   −7.2 at 1024². The largest, and the riskiest: the hottest loop.
2. **Drink totals sparse**: the plants' per-cell `[asked, got]` is 537 MB for ~151 k touched
   cells. −0.54 / −1.2 / −2.1 GB. One struct in one file: the first package.
3. **The founding peak**: founding holds the settled world, its 1.37 GB water scratch and a
   placement clone at once (and the picker a probe clone besides). Freeing what founding no
   longer needs, and the dense cuts above shrinking every copy, bring the peak toward the
   resident set. Its exact split by phase is in flight (§2).

**After the plan** (capacity model, §5): the sim's accounted bytes fall from 3.78 to ~0.74 GB at
512², 1.7 at 768², 2.9 at 1024². With the renderer's dense grids cut too and the allocator's
residual halved, resident is ~1.8 GB at 512², ~3.5 at 768², ~5.9 at 1024²; the peak must come
down with it. **768² fits under 8 GB with the sim cuts alone. 1024² < 8 GB needs all three
of: the sim cuts, the renderer's dense grids, and the residual (allocator, founding
leftovers).** If any falls short, the scale direction's bigger sim voxels (§6) are what is left.

## 1. Today's numbers

Evidence: `runs/lab/1021-080052-mem-audit-512-33ee/run/stdout.log` (ROW lines: capacity, used,
slack, bytes per world cell) and `…-wide-b2db` (640×128×96, same shares). The renderer half of
both failed ("the renderer has not finished a frame yet"); fixed in this package (§7).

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

By system: world 2.00 GB, lagged world 0.64, flora 0.57, fauna 0.49, senses 0.06, lend 0.01.
Unaccounted (RSS − accounted) 0.94 GB: allocator retention, stacks, the binary, ECS and
controller heaps.

Capacity is not residency: a zeroed `Vec` is mapped lazily, so the water scratch and the drink
totals are resident only on the pages their wet or touched cells fall on, while the sky memo
(filled with its empty mark), the open air (filled with `u32::MAX`) and every cloned array are
resident in full. The per-allocation resident reading is in flight (§7). **The plan budgets
capacity**, because a big rain wets most of the surface and touches those pages: capacity is
what a player's machine must be able to hold.

## 2. The founding peak

The game founds in-process (`cubarium-session::founding`: `draw_terrain` for each picker card,
then `found_terrain`), so the peak is part of what the game needs. 512²: VmHWM 10.5 GB against
4.72 resident; wide 2.36 against 0.82. Phases (stderr): generation 19 s, settle 6, shower 56,
drain 6, lake rest 47, stream watch 5, placing 66, acceptance 19.

What the code holds at once:

- **The pre-roll** steps the world itself (`habitat.rs:607-728`): its water scratch is built
  (1.37 GB capacity) and stays with the world.
- **Placement** (`found.rs:834-905`) keeps that settled world, scratch and all, for retries, and
  places on `settled.clone()` (`found.rs:861`): a second world (material, free, soil and masks
  copied in full, ~0.4 GB resident), its own sky memo filled on first read (268 MB), the new
  flora and fauna, and placing's own scans. The settled world drops only when placement returns.
- **The picker** (`found.rs:647`) settles and runs the feasibility check on `world.clone()`: a
  probe with its own scratch and its own founders, per card.
- **The first tick** makes the read copy (`lib.rs:772`, a full clone), the drink totals
  (537 MB) and a fresh water scratch (the founded world is a clone, and a clone starts without one).

That accounts for ~4–5 GB at once, not 10.5. The rest is transient inside a phase (parallel
scratch, graph builds) and allocator retention afterwards (the 0.94 GB residual is what stays).
**Which phase sets the peak is measured, not guessed**, by the fixed audit: each founding phase
prints its own peak (VmHWM reset between phases), on the picker's path (§7, jobs in §8).

Cuts (FOUND-PEAK, §4), whichever phase it turns out to be:
- drop the settled world's water scratch before the placement tries (`ExchangeScratch` is a
  cache; nothing steps the settled world again): −1.37 GB at 512²;
- place the last try on the settled world itself instead of a clone: −0.4 GB;
- the picker: drop the probe's scratch and founders as soon as its verdict is read, and draw
  cards one after another, not side by side;
- after founding, the allocator's freed pages back to the system (§3.10).

The dense cuts shrink every copy as well: after WATER-SEGMENTS, FREE-SEGMENTS and SKY a world
copy is ~0.2 GB at 512², so holding two during placement stops mattering.

## 3. Structure by structure

Each: what it holds, who touches it, whether it must be dense, the cut, bytes saved at
512² / 768² / 1024² (capacity), cost and risk. Conservation must hold; determinism is not
required, but most cuts change only where bytes live, so the water stays bit-identical.

### 3.1 Water exchange scratch: 40.7 B/cell, 1.37 / 3.08 / 5.47 GB

`cubarium-rules/src/water/host.rs` `Scratch` (`head`, `drive[2]`, `proposed`, `delta`: f64
per cell, `ensure` at host.rs:142; `full`, `confined`, `touched`: u128 per column word), owned
by the world (`cubarium-voxel/src/water.rs:1447`). Every substep reads and writes it only for
wet columns (`layout.column(wet, col)` skips dry ones) and the cells their proposals land in;
a sleeping column keeps its heads. Dense only because it is indexed by cell. The layout is
plane-major (`y·plane + col`), so one column's cells are 2 MB apart at 512²: the cache misses
are paid today.

**Cut, WATER-SEGMENTS:** a segment table per column (8 × u32 for 16-row segments) and a pool of
16-row segments of the five buffers, made for wet columns and for the rows of their four
neighbours a proposal can reach, before each exchange (so the parallel phases never allocate).
Freed after a column has been dry for a while. Planning density: 30 % of columns wet after a
rain (films), 1.3 segments each counting the halo and deep lakes, 4.9 % of the cells: ~86 MB at
512². Saves **1.28 / 2.88 / 5.12 GB**. Cost: one table read per column per phase, against a
column-contiguous layout that is kinder to the cache than today's; the arithmetic and its order
are unchanged, so results match bit for bit (the test). Risk: high, the hottest loop, serial
and parallel drivers both; the bounded package is the scratch only, `free` untouched.

### 3.2 Free water: 8 B/cell, twice

`World::free` (`world.rs:1021`), exposed as `VoxelView::free: &[f64]` (`world.rs:155`); zero in
every dry cell. The read copy holds the other buffer of the swap (`lend.rs:123`). Readers:
~170 indexed reads and ~30 iterations of a `.free` in 39 files, 20 of them inside
`cubarium-voxel` (a few are the renderer's own mirror).

**Cut, FREE-SEGMENTS:** free water in WATER-SEGMENTS's segments; a `FreeView` with `at(i)` and
an iterator over wet cells replaces the slice; the lend swaps segment pools, not arrays. Saves
**0.51 / 1.15 / 2.04 GB** (both copies). Cost: an accessor in every reader; risk medium
(mechanical, wide; saves and the renderer's snapshot read through it; the snapshot already
carries free water sparse, `snapshot.rs:85`).

### 3.3 Sky memo: 8 B/cell, twice

`SkyMemo` (`world.rs:1138`), a `Box<[AtomicU64]>` over every cell, filled with the empty mark
on first use (`world.rs:1190`): fully resident. A clone starts empty, so the read copy fills its
own as the plants and animals ask through it. Readers ask only near surfaces: plant gates and
light, the animals' light receptor, vines, the renderer's sky plane.

**Cuts:** SKY-SHARE, one memo behind an `Arc` for the live world and its read copy (same terrain,
same version after every lend; the cone `follow` runs once): **−0.27 / −0.60 / −1.07 GB**, risk
low (the memo's version reset under its lock is already per memo). SKY-PAGED, 16-row column
segments allocated on first query: ~50 MB at 512² for 1.5 segments per column; **−0.22 /
−0.49 / −0.87 GB** more. Storing u16 instead of f64 bits would quarter it again, but changes
values by up to 1.5·10⁻⁵: not needed for the targets.

### 3.4 The read copy (`LaggedWorld`): 0.64 GB

`cubarium-voxel-sim/src/lib.rs:131-147`, made at lib.rs:772 by cloning the world on the first
overlapped tick; `take_readable_from` (`lend.rs:65`) swaps free water and soil in and copies the
terrain when it moved. It is what lets the water leg run beside the plants and animals; dropping
it would put the water back in series (47 ms per tick at 512²). **Keep it**, shrink what it
holds: FREE-SEGMENTS and SKY-SHARE take 0.52 of its 0.64 GB; MATERIAL-SHARE (an `Arc` material,
copied on a terrain edit only) another 34 MB / 76 / 134. What stays: the soil buffer of the swap
(39 MB) and masks.

### 3.5 Drink totals: 16 B/cell, 0.54 / 1.21 / 2.16 GB

`cubarium-voxel-flora/src/step.rs:1493` `DrinkScratch::cell: Vec<[f64; 2]>` over every cell
(sized at step.rs:1750) plus a touched bit per cell; written only where a root's demand lands:
~151 k cells at 512² (`drink.0.batch` used 2.42 MB at 16 B). The wants are already filed by
band (`bands`).

**Cut, DRINK-SPARSE:** per-band totals keyed by cell (a sorted run per band, or a small map),
same summation order, so the drink and the ledger come out to the bit. ~6 MB. Saves **0.54 /
1.20 / 2.14 GB**. Risk low; one file.

### 3.6 The flyers' open air: 4 B/cell, 0.13 / 0.30 / 0.54 GB

`cubarium-voxel-fauna/src/flight.rs:1417-1505`: a component id per cell from a flood fill,
rebuilt every `egg_air_refresh_s` (`lib.rs:6302`), read only as "is this cell in the largest
component" (`cell_is_open`, flight.rs:1498). **Cut, OPEN-AIR-BITS:** keep one bit per cell for
the largest component; flood with a visited bitset and per-component cell lists instead of a
dense label array. Saves **0.13 / 0.29 / 0.52 GB** and the same again transiently at each
rebuild. Risk low.

### 3.7 The animals' live grid: 3 B/cell, 0.10 / 0.23 / 0.40 GB

`live_grid.rs:126-140, 267-289`: an occupancy byte per cell (stand classes, pools, body bits)
and two body counts per cell, for ~750 animals. **Cut, GRID-COUNTS:** the counts as maps from
cell to count (they hold a few thousand entries). Saves **0.07 / 0.15 / 0.27 GB**. The occupancy
byte stays dense for the cone's sampling; a later segment store like 3.1 would take most of
it.

### 3.8 Terrain, soil, masks: keep

Material (1 B/cell) is the terrain; soil buckets (1.16 B/cell) are the water table's state;
the bit masks are 0.125 B/cell each. Together ~0.2 GB per copy at 512². Kept.

### 3.9 Per-face data: 0.37 GB at 512², 1.5 at 1024²

Route graphs (`encounter.rs:595-620`: terrain shape, adjacency and line CSRs of u32, ~150 MB),
route L0, senses (three detritus fields sharing a graph, 57 MB), flora and fauna lists. They
scale with surface, not volume, and are not the problem at 512². At 1024² they are 1.5 GB, a
fifth of the budget: ROUTE-NARROW (edge codes of a byte instead of u32 targets, lines shared
with the adjacency where equal) would take ~0.3 GB there. Later.

### 3.10 The residual: 0.94 GB at 512²

RSS minus accounted. Mostly glibc keeping freed founding transients in its arenas (dozens of
1–32 MB buffers freed by pool threads), plus the binary, stacks, ECS and controller heaps. No
code is needed to test it: the 512 audit runs again under `MALLOC_ARENA_MAX=2`,
`MALLOC_MMAP_THRESHOLD_=1048576`, `MALLOC_TRIM_THRESHOLD_=32 MiB` (job in §8). If that cuts it,
ALLOC sets them in the game's launcher; if not, a safe global allocator (`mimalloc` or
`tikv-jemallocator` as `#[global_allocator]`, no `unsafe` of ours) that returns pages.
`malloc_trim` would need FFI `unsafe`: not on the table.

### 3.11 The renderer's CPU side: ~30 B/voxel, ~1.0 / 2.3 / 4.1 GB (estimate)

Dense per-voxel grids in the packer (the audit's DENSE line): the free-water mirror (8,
`snapshot.rs:563`), the volume's CPU texels (`Delta::master`, 4), the stand grid (`Part`, 4,
`stand.rs:379`), the animal grid (`AnimalPart`, 6, `animal.rs:730`), the lit stand owner (4),
roof, roof materials, sky light and pose bytes (4), bits. The stand and animal grids already
keep the list of cells each rebuild wrote (`stamped`); the packer walks that list. **Cut,
RENDER-SPARSE:** stand, animal and owner grids as maps over the stamped cells (−14 B/voxel), the
free mirror on FREE-SEGMENTS (−8), uniform 8³ bricks of the CPU texels stored once (−~3).
~−0.84 / −1.9 / −3.4 GB. The camera decides drawing only (Wrysk, 2026-10-18), so the renderer,
unlike the sim, may also stream: far chunks need no CPU texels until drawn. Measured numbers
replace these when the fixed audit lands (§7). Picture unchanged; the parity captures prove it.

### 3.12 VRAM

The walk's volume is 162 MiB at 512² (`--sink gpu … (165906 KiB voxel buffers)`), the mesh pool
+356 MiB (`render-architecture-2026-10-20.md`). The fixed audit prints wgpu's allocator report
(every buffer and texture by label). No cut is planned until it says VRAM is near 6 GB.

## 4. Packages, in order

Each is one worker package with its own tests (a test-author pass for the water ones), a 512²
audit before and after through labd, and no look change.

| # | Package | Where | Saves at 512² / 768² / 1024² | Risk | Tests |
|---|---|---|---|---|---|
| 1 | DRINK-SPARSE | flora `step.rs` | 0.54 / 1.20 / 2.14 GB | low | drink totals and per-stand takes equal the dense version on hand-built worlds; ledger conserves |
| 2 | FOUND-PEAK | sim `found.rs`, session founding | peak: up to −1.8 GB at 512² (the settled scratch's resident share, the last clone), plus what the phase reading names | low | founding results unchanged; per-phase peak lines before/after |
| 3 | ALLOC | game launcher env, or a global allocator | residual 0.94 → ? (measured first) | low | RSS after founding, A/B |
| 4 | SKY-SHARE | voxel `world.rs`, `lend.rs` | 0.27 / 0.60 / 1.07 | low | a read copy's sky equals the live world's across digs and lends |
| 5 | OPEN-AIR-BITS | fauna `flight.rs` | 0.13 / 0.29 / 0.52 | low | `cell_is_open` equals the dense build on hand-built worlds |
| 6 | GRID-COUNTS | fauna `live_grid.rs` | 0.07 / 0.15 / 0.27 | low | live view readings equal `build_occupancy_as` (the existing oracle) |
| 7 | WATER-SEGMENTS | rules `water/host.rs` | 1.28 / 2.88 / 5.12 | **high** | serial and parallel exchange bit-identical to the dense scratch over showers, lakes, caves, sleep; segment growth at the edge of a spreading film |
| 8 | FREE-SEGMENTS | voxel `world.rs`, readers in 38 files | 0.51 / 1.15 / 2.04 | medium | every view read equal; lend partial restore equal; saves round-trip |
| 9 | SKY-PAGED | voxel `world.rs` | 0.22 / 0.49 / 0.87 | low | memo reads equal the direct call |
| 10 | RENDER-SPARSE | `cubarium` packer, `stand.rs`, `animal.rs` | ~0.84 / 1.9 / 3.4 | medium | parity panels 0 px differ |
| 11 | MATERIAL-SHARE | voxel `lend.rs` | 0.03 / 0.08 / 0.13 | low | read copy terrain equal after digs |
| 12 | ROUTE-NARROW | fauna `encounter.rs`, route L0 | ~0.07 / 0.17 / 0.3 | medium | every route answer equal (the S-series field checks) |

Order: the cheap, safe ones first (1–6 are each a day or less and take 1.0 GB of the resident
set at 512², and part of the peak), then the water pair, then the renderer. 7 and 8 can be one worker in sequence; 10 is
the renderer lane's.

## 5. Predictions

Capacity model: each package's new bytes at 512² from the audit rows and the planning densities
(§3.1, §3.3), scaled by area. Sim accounted GB after each step (cumulative):

| After | 512² | 768² | 1024² |
|---|---|---|---|
| today | 3.78 | 8.50 | 15.1 |
| 1 DRINK-SPARSE | 3.24 | 7.30 | 13.0 |
| 4 SKY-SHARE | 2.98 | 6.70 | 11.9 |
| 5 OPEN-AIR-BITS | 2.85 | 6.40 | 11.4 |
| 6 GRID-COUNTS | 2.78 | 6.25 | 11.1 |
| 7 WATER-SEGMENTS | 1.50 | 3.37 | 6.0 |
| 8 FREE-SEGMENTS | 0.99 | 2.22 | 3.95 |
| 9 SKY-PAGED | 0.77 | 1.73 | 3.08 |
| 11 MATERIAL-SHARE | 0.74 | 1.66 | 2.94 |

Resident = sim + renderer CPU + residual + a fixed ~0.4 GB (binary, driver, Godot):

| | 512² | 768² | 1024² |
|---|---|---|---|
| today | 3.78 + 1.0 + 0.94 + 0.4 ≈ **6.1** | ≈ 13.3 | ≈ 23.3 |
| sim cuts only | 0.74 + 1.0 + 0.94 + 0.4 ≈ **3.1** | ≈ 6.4 | ≈ 11.1 |
| + RENDER-SPARSE | 0.74 + 0.18 + 0.94 + 0.4 ≈ **2.3** | ≈ 4.6 | ≈ 7.8 |
| + residual halved | ≈ **1.8** | ≈ 3.5 | ≈ **5.9** |

Peak = resident + the founding transient (5.8 GB at 512² today, ×2.25 / ×4 if it scales):
**the peak, not the resident set, decides 1024²**. After FOUND-PEAK and the dense cuts every
world copy founding holds is ~0.2 GB at 512² (0.8 at 1024²), so two or three at once add
≲ 2.4 GB at 1024²; the unexplained transient is what the phase reading must name and a package
must cut. Planning density assumptions (30 % of columns wet, 1.3 segments each; 1.5 sky segments
per column) are checked against the audit's CENSUS line; a wetter world costs ~56 B more per
segment cell (scratch and both free copies), ~60 MB at 1024² for every further 5 % of columns wet.

## 6. Where 1024² < 8 GB is out of reach, and bigger sim voxels

Reachable at today's 0.125 m voxel if all of: the sim cuts (2.9 GB left), the renderer's dense
grids (else +3.3 GB), the residual (0.94 → ≲0.5 per 512²-worth), and a founding peak within
~2 GB of the resident set. Missing any one puts 1024² at 8–11 GB. The per-face data
(§3.9, 1.5 GB) and the soil and terrain (0.8 GB) are what remains and scale with area whatever
the stores.

Bigger sim voxels (memory `scale-direction.md`) cut every remaining sim row by the cell or face
ratio: a 0.25 m sim grid under a 0.125 m terrain and render is 1/8 the cells and 1/4 the faces,
so the sim at 1024² falls from ~2.9 GB to ~0.6 GB and founding with it. What it takes: material
kept at render resolution for drawing and digging, a coarse sim grid derived from it (water,
soil, sky, flora sites, route faces on the coarse grid), organism graphics at today's resolution,
the renderer reading water and plants from the coarse grid. That is the scale direction's large
package, and the terrain's look at a coarser voxel is Wrysk's call. It is not needed for 768²,
and for 1024² only if packages 3 or 10 fall short.

## 7. The audit, fixed (this package)

`crates/cubarium/examples/mem_audit.rs`, commits 9e02f9b5 and 44895658:
- the renderer half draws one app-look frame through `free_frame`, the app's path (an
  upload-only walk frame retires before the render core is built); VRAM from wgpu's allocator
  report, every buffer and texture by label (`VROW`, `VRAM`);
- `founding=picker` (default) founds as the game's picker does, with a watcher that prints each
  phase's own peak RSS (`MEM` lines; VmHWM reset through `/proc/self/clear_refs`);
- a `CENSUS` line: air under and over the column tops, air touching solid, wet cells and columns;
- every allocation of 1 MiB or more carries its address range, and the audit reads
  `/proc/self/pagemap` for its resident pages (`RES` lines, by system); the water scratch reports
  its buffers separately. Accounting only (`memory.rs`, `water.rs`, `host.rs`).

## 8. Readings in flight

| labd job | What it answers |
|---|---|
| 1021-094545-chunk-plan-mem-audit-wid-bac9 | wide: the fixed audit end to end |
| 1021-094545-chunk-plan-mem-audit-512-f09a | 512²: phase peaks, resident per row, CENSUS, renderer CPU rows, VRAM |
| 1021-094653-chunk-plan-mem-audit-512-88f9 | 512² under the glibc knobs: the residual and the peak |
| 1021-085025-live-512-64a7 (LIVE-512) | the real app's RSS at 512² |

Each writes `runs/lab/<job>/run/stdout.log`. Read the MEM lines for the peak's phase, the RES
totals against capacity, RESIDENT_TOTAL against RSS, and the two 512 runs' TOTAL lines against
each other.
