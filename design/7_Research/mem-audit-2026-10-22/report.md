# Memory audits, 2026-10-21/22: what they say about 512² < 4 GB

Evidence, not a decision. Read by MEM-READ (Opus, medium). Sources are `runs/lab/<id>/run/…/stdout.log` lines (`MEM`,
`SMAPS`, `RESIDENT_TOTAL`, `PIPELINES`). "Footprint" = SMAPS resident + swapped, summed over every mapping.

## Confounds
- **zram swap.** The desktop has 91 GB RAM, a 91.8 GB zram swap at priority 100, and swappiness 150. The kernel swaps
  idle anonymous pages under page-cache pressure, so RSS undercounts by up to 2.3 GB here. Footprints are sound;
  timings are not.
- **No run on main.** fcd7cdaa and 8d832c0d lack FOUND-PEAK; ea71dd88 lacks MEM-A/B/SKY-MAT. Rerun
  `1022-013707-mem-read-main-512-5f4c` measures main.
- **cache-a/cache-b are cache folders, not arms.** Their `du`: wgpu 7.19 MB, NVIDIA 7.24 MB.

## 1. malloc-env at 512² (76a1 plain vs 436c with the knobs, both ea71dd88)
| footprint (GB) | founded | sim | first frame |
|---|---|---|---|
| plain 76a1 | 0.88 | 2.85 | 8.46 |
| malloc-env 436c | 0.54 | 1.95 | 5.27 |

- Accounted spans only: 3.92 vs 3.79. The saving lies outside the spans (freed heap, compile arenas).
- Time (unclean, different concurrent load): placing 54.3 → 74.3 s, ticks 15.4 → 18.3 s, terrain 151.7 → 134.9 s.
- Wide arena2 (arena cap alone, pre-FOUND-PEAK) grew the sim heap: founded 2.01 vs 0.81 GB. Use all three knobs
  together or none.
- Reader's verdict: on for the game launchers; off for studies until 5f4c measures placing.

## 2. The 512² warm HWM (~12 GB) is founding
- Driver-mem warm peaks: terrain_draw 12.23 GB (153.6 s, mostly feasibility; ends at 6.09 GB), placing 11.94 GB (78 s),
  acceptance 10.54 GB. Cold run: 11.66 / 12.91 / 12.09 GB. The renderer's warm first frame is only 7.13 GB footprint.
- On ea71dd88 (FOUND-PEAK) the same stages peak at 3.07 / 3.55 / 3.54 GB.
- What remains (wide probes, 40f5, above a 0.30 GB base): Loftstrider route map +0.28, accept +0.28, reachability +0.28,
  feasibility +0.41 GB. About 1.3–1.9 GB at 512².
- FOUND-PEAK also ended the retained `[heap]`: 5.75 GB at founded before (mem-int: 5.94 GB of heap against 0.58 GB of
  spans), 0.21 GB after.

## 3. Cold compile
| arm | pipelines stage | footprint before → after | at first frame |
|---|---|---|---|
| wide cold | 93.8 s | 1.17 → 6.01 GB | 6.35 GB |
| wide warm | 0.40 s | 1.29 → 1.49 GB | 1.81 GB |
| wide arena2 (cold) | 96.4 s | 2.20 → 3.05 GB | 3.12 GB |
| 512 cold | 95.3 s | 6.98 → 11.03 GB | 11.14 GB |
| 512 warm | 0.53 s | 6.79 → 6.99 GB | 7.13 GB |

- The cold compile's memory does not depend on world size and is never freed. It sits in ~64 MiB glibc per-thread
  arena heaps: 214 vs 143 bare `[anon]` maps.
- A warm cache saves about 4–4.6 GB and about 94 s. The arena cap gets about 4 GB even cold, at the same compile time.
  No concurrency limit is needed: `compile_turn` (`pipeline_cache.rs:229`) already serialises the first compile.
- Unmerged at the time of reading: 0434b291 (cache save in `VoxelGpuSink`'s Drop). Sinks on `warm::shared_gpu`, hosted
  ones included, never saved before it; whether the app's sink is dropped at exit (so the save runs) is unconfirmed.

## 4. Where 512² stands, and the cuts
- Estimate for main: sim ~0.7 GB (76a1's 2.85 minus 2.14 GB of resident spans cut by MEM-A/B: 3.05 → 0.58); renderer
  spans 1.50 GB (packer 1.04, mirror 0.31, snapshots 0.14); upload ring up to 0.84 GB; ~0.4 GB driver, libraries and
  warm compile.
- Warm steady: ~3.4–3.9 GB. Cold first launch: ~7.5–8 GB. Founding peak: ≤ 3.55 GB. To be confirmed by 5f4c.

| # | cut | saves | owner | cost / risk |
|---|---|---|---|---|
| 1 | merge the cache save; confirm the app saves | ~4 GB per warm launch | `sink/gpu/voxel.rs` Drop (0434b291) | small / low |
| 2 | malloc-env in the game launchers | 0.9 GB sim + 3–4 GB cold compile | `scripts/malloc-env.sh`, `scripts/run-game.sh` | one line / placing maybe slower (unclean timing) |
| 3 | R3 packer grids (animals.grid 201 MB, stands.grid + owner 268 MB, delta.master 134 MB, light/roof 4×33 MB, glow grids ~150 MB) | ≤ 0.9 GB | `voxel/animal.rs:730`, `voxel/stand.rs:379,399`, `sink/gpu/voxel.rs:1758` | sparse / medium |
| 4 | R2 bounded upload ring | ~0.7 GB | `wgpu_backend/upload.rs:82-91`, `wgpu_backend/voxel.rs:960-979` | medium / medium |
| 5 | R3 Mirror.free f64 + the two staging copies | ~0.65 GB | `sink/gpu/snapshot.rs:565`, `wgpu_backend/voxel.rs:928-937` | medium / medium |
| 6 | founding's remaining rebuilds | 1.3–1.9 GB of peak | the 40f5 probes | medium / low |

**Rerun.** `1022-013707-mem-read-main-512-5f4c` runs cold, warm and malloc arms on main 7065ef83 + the DRIVER-MEM
stages (measurement branch `mem-read`, e9acd585). Footprints need no swap-free host; a clean placing/tick timing does
(eidolon, or an idle desktop, one base/tip/base job on one L3 group).
