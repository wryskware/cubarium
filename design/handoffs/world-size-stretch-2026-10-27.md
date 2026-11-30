---
design_status: exploration
last_reviewed: 2026-10-27
---

# World size: candidate stretch goal

Wrysk asked to investigate useful techniques from Eco and other voxel simulation
worlds, and to discuss a physical size that feels good as Cubarium's stretch goal.
This note records evidence and an assistant proposal, not an accepted size or an
implementation plan. The companion research is
[voxel simulation performance](../7_Research/voxel-simulation-performance-2026-10-27.md).

## Existing evidence

- At 0.125 m per terrain voxel, 1024 by 1024 columns span **128 by 128 m**.
- The [October 23 simulation study](../../runs/sim-size-2026-10-23/summary.md),
  source commit `24c7d418d76e96310e20c9cceaf0ab69c07cc1ac`, actually exercised
  a populated 1024 by 128 by 1024 world for 20 simulation minutes. Its early
  5–15-minute window averaged 153.82 ms/tick, about 3,187 animals and 7.87 GiB
  RSS; peak RSS was 9.74 GiB. These are historical headless simulation results,
  not current performance or renderer measurements. A 20 Hz real-time target
  allowed 50 ms/tick in that study.
- A later, separate [founding-fast-D report](../../runs/founding-fast-d-2026-10-23/report.txt)
  measured 192.98 s for preparation at 1024², against its instrumented baseline
  of 2001.00 s. It ran zero live ticks and says nothing about later simulation
  speed. Both used the older terrain/founding pipeline.
- Searches of `art/gen/runs`, `captures` and `runs` found no confirmed 1024²-world
  screenshot. Numeric matches included image resolutions, particle counts and
  October 24 job names, which are not evidence of map dimensions. Existing
  512² terrain studies are available. This does not establish that a 1024²
  screenshot was never made; captures are disposable under WORKING_POLICY.md.

## Candidate sizes

These are horizontal footprints, including water, without extra area for
vertical surfaces. Terrain-cell counts assume 0.125 m detail throughout; future
coarse fields and chunk storage can use other representations.

| Side length | Fine terrain columns per side | Footprint | Area relative to 64 m |
| --- | ---: | ---: | ---: |
| 64 m | 512 | 0.41 ha | 1× |
| 128 m | 1024 | 1.64 ha | 4× |
| 256 m | 2048 | 6.55 ha | 16× |
| 512 m | 4096 | 26.21 ha | 64× |

**Assistant proposal:** use 128 m as the next visual/playable comparison, and
256 m square as a candidate game stretch goal. Treat 512 m as a larger-world
possibility to revisit after the desired experience and scaling approach are
proven. Wrysk has not selected among these.

256 m could give a principal settlement, outlying work sites, several distinct
habitat neighborhoods, and useful route choices enough separation while keeping
places and inhabitants recognizable. This is a design hypothesis, not a carrying
capacity result. A larger empty map or a repeated set of identical terrain motifs
would not prove it. Preserve local organism, ledge and building scale as area grows.

At 1 m ecological-field resolution, a 256 m world has 256² horizontal field cells.
That does not establish acceptable performance: entity density, vertical habitats,
water connectivity, navigation, edits, rendering and publication still matter.
Coarsening one field does not automatically coarsen all of those systems.

## What should establish the feel

Inspect a 128 m world from ordinary colony camera distances and its overview,
keeping organism/building size fixed. Assess whether distinct places, alternate
resource patches and routes are recognizable and useful, including across the
wrap. Use a genuinely larger composition, not a stretched 64 m landscape.
Compare with the intended colony footprint before committing to the stretch goal.

The [art direction](../art-direction/Cubarium_Art_Direction_v0.1.md) remains the
visual reference. Rendering LOD may change presentation; the camera must not
change ecological outcomes. No new capture or performance run was launched for
this note, and no visual direction was selected.
