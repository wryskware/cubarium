---
design_status: exploration
last_reviewed: 2026-12-15
---

# Renderer performance handoff · 13 December 2026

**Start with vegetation on the RTX 3070.** The [target](../renderer-look.md#frame-rate-and-target-cards)
is 60 new pictures/s at 1440p with the world running at 20 ticks/s. Each picture has 16.67 ms.
The 3070 still spends about 30 ms on GPU work alone. Small CPU savings on the 5090 have tapered off.

The December 12 renderer landed on `main` at `20ad560e7`. The Godot extension was rebuilt there.
The only changes from there to `672fa2f46` were task notes and a test. Start from current main in a
fresh worktree. This pass has no open jobs or worktrees. Saves, settings and defaults stayed intact.
Wrysk prefers four samples and traced sunlight. Fresh settings still use Smooth, 100% scale and Map.

## What changed

The audit found that the CPU kept rebuilding draw data even when the GPU already had it. Keep Godot
as the app, Rust/wgpu as the renderer and the simulation on its own clock. The biggest win came from
keeping the world and draw records around and updating the parts that changed. The comparisons
that informed this work were [Unreal's cached draws](https://dev.epicgames.com/documentation/unreal-engine/mesh-drawing-pipeline-in-unreal-engine)
and [Unity's persistent instance data](https://docs.unity3d.com/6000.0/Documentation/Manual/dots-instancing-shaders.html).

| Area | Work merged and where to look |
| --- | --- |
| World updates | Kept plant records and ground-cover addresses stable through edits and fades. Updated sparse marks and glow sources from changes. Glow preparation fell from about 2.5 to 0.23 ms. `0ac3be728`, `0c96181cf`, `422adcdaa`. |
| Memory and drawing | Packed terrain, bounded animal layers, shared fine geometry, reused sky and shadow resources and paired adjacent draws. Four-sample lighting storage fell from 225 to 112.5 MiB and steady upload allocation from 109 to 36 MiB in separate measurements. `7688bec6e`, `0c96181cf`, `b1a25912e`, `bc5db2371`, `ae758a304`. |
| Vines | Scanned alongside model preparation. Fixed a budget loop that kept replacing meshes in a stationary view. Reserved detail while baking. The view now settles with all 1,651 patches. `717849842`, `422adcdaa`, `19f9251db`. |
| Trees, grass and weather | Shared tree projections across existing workers. Culled hidden plants conservatively across wind motion. Combined settled leaf faces into rectangles while preserving separate faces during growth. Deferred hidden cloud work while retaining ground shade. `4dc9f8cf9`, `2522ea171`, `86d06ab17`, `3c2f38ced`, `20ad560e7`. |
| Delivery and profiling | Delivered completed pictures earlier. Split Godot acceptance, renderer completions, world versions and loop rate. Counted GPU world updates and detailed trees, and added probes to isolate plant draws. `0ac3be728`, `ad5d34390`, `f0abdc4ca`, `0a63740aa`, `2bd844673`. |

### Shadows

The [ray tracing review](https://dev.epicgames.com/documentation/unreal-engine/ray-tracing-performance-guide-in-unreal-engine)
focused on what has to be rebuilt when vegetation moves. For [cached maps](https://docs.unity3d.com/Packages/com.unity.render-pipelines.high-definition@17.0/manual/Shadows-in-HDRP.html),
the main question was how quickly moving casters and sunlight reach the visible map.

- **Traced.** Grouped 2,145 terrain chunks into 349 acceleration structures. A dig can now rebuild up
  to 16 chunks. Cached plant occupancy in 4×4×4 blocks and reused sunlight at grass roots where valid.
  Fixed water receiving the wrong sunlight. The first traced frame used to stop for 5.47 s to compile
  shaders. We now compile in the background and keep drawing. With empty caches the first camera
  submission still took 24.6 s and hardware shadows started at 41.1 s from startup on the 5090.
  See `b3473b87a`, `ac7b1de4b`, `cdaec0ea1`, `b948844fc` and `f3c294cd6`.
- **Mapped.** Fixed cutaway roofs casting into the exposed layer. Painted ready rows while indexing
  the rest and reused the caster index across small sun movements. At 4K the replacement took 85–98
  frames versus 107–116 in the paired test. A later change reduced mean drift from 10.5–11.2 to 8.3
  texels. Waiting for a whole new projection still lets plant shadows lag the sun. See `9756f9886`,
  `eced9fb92` and `f0abdc4ca`. The [remaining sunset work](../tasks/look-and-render.md) is separate.

## Measurements to compare against

The camera orbited the day-12 forest at noon at 12°/s with the simulation at 1×. Times below are **ms per
fresh picture accepted by Godot** on the 5090. The hidden window displayed a reduced copy of the
full-resolution viewport. Each weather window was about six seconds. These are short runs.

| Build and settings | Dry | Downpour |
| --- | ---: | ---: |
| Morning control, 1440p, four samples, traced, two runs | 109.38–113.52 | 117.97–122.78 |
| Merged renderer, 1440p, four samples, traced | **17.85** | **18.92** |
| Merged renderer, 4K, four samples, traced | 23.68 | 21.80 |
| Before the last leaf change, 1440p, four samples, Map | 19.10 | 19.66 |
| Before the last leaf change, 1440p, Smooth, Map | 19.73 | 20.26 |

At 1440p traced that is **56.0 / 52.9 pictures/s** and **19.95 / 19.78 ticks/s** dry / wet.
The 95th percentile gap was still 33 ms in both. Presenter CPU time fell from 101–113 to 12–13 ms.
Tracing cost 12.8 / 12.2 GPU ms versus about 9.5 / 9.4 for four-sample Map in the earlier run.
CPU and GPU work overlap. Similar delivery rates do not establish that tracing is cheaper.

The old control `51eb612e0` is local to `rp-equal`. It pairs the `3551fb5da` renderer with matched
simulation, plant storage and meters. It is a comparison build only. The timed trees `667b9db59`
and `27be6f0dc` match `20ad560e7` and `f3c294cd6` respectively. See `git show -s de7936adc` for the
paired run IDs and `1212-232425-rp-crownview-c2c6` for Map. Temporary captures and logs were cleared.

**3070, GPU only.** At 1440p Smooth with Map, leaf merging cut detailed plant primitives from
4.52–4.54M to 3.39–3.40M. Two runs in opposite orders gave 30.70 → 29.80 and 33.23 → 30.19 ms of
total GPU work, including world updates. Plant visibility still cost 7.35–7.74 ms. The figure pass
got a little slower. This was a headless readback test. We have no equivalent 3070 app FPS measurement.
The 5090's 4K delivery barely moved with this change. The 5080 was never timed.

## How to pick it up

1. **Recheck the current bottleneck.** Follow [AGENTS.md](../../AGENTS.md), [policy](../../WORKING_POLICY.md)
   and [the labd and renderer instructions](../../WORKING_REFERENCE.md). Copy the same mature fixture
   into private job storage for each build. The main checkout's
   `runs/sim-bench/fixtures/day12-midday-146401/` and `/build/scratch/GROWN-104/day12-midday`
   had matching checksum manifests. It is 512×256×512, seed `4009029148522639350`, tick 146401.
   For the 3070 [hosted_pace](../../crates/cubarium/examples/hosted_pace.rs) probe use
   `CUBARIUM_RTX=0` and the arguments below in a labd timing job.

   ```text
   --root <checkout> --config <checkout>/config/desktop/terrarium-512.toml --save <private-copy>
   --view game --width 2560 --height 1440 --speed 1 --orbit-dps 12
   --aa smooth --shadows map --vine-fine on --first-frame-s 124 --warm 29 --seconds 6
   ```

   Verify the detailed models loaded. Repeat in reverse order if the difference is small.
2. **Find what distance costs.** Compare near and wide turns. Isolate detailed trees, ground cover
   and figures before choosing a new representation. The [plant probes](../../scripts/render-bench/step4-light-world5.py)
   `pw_no_fine`, `pw_no_coarse` and `pw_no_draw` suppress grown models, cells plus far blocks, and both.
   They start from the traced `lit` preset. Match the 3070 settings explicitly for that comparison.
   Check [fine plant selection](../../crates/cubarium/src/voxel/fine_plants.rs) and
   [GPU draws](../../crates/cubarium-gpu/src/wgpu_backend/render_core/fine.rs). Far blocks remain off.
   Show movement, silhouettes, shade and picking side by side before changing the look.
3. **Verify delivery in the real app.** Use the [lab driver](../../scripts/render-bench/driver.py) and
   [Godot meter](../../game/tests/render_meter.gd) as starting points. The short comparison used a
   private meter with a 60 Hz loop, full viewport, quarter-size window on each axis and warm dry and
   downpour turns. The stock driver defaults to 160×90 and includes a flood. Set `RENDER_BENCH_SAVE`
   to the copy and `RENDER_BENCH_SIZE=2560x1440`. Set AA and shadows explicitly in private settings.
   Check hardware tracing is active throughout a traced window. Use
   `fresh_pictures_s` or the [view's](../../game/world/world_view.gd) `frames_shown` delta.
   For 5090 pacing, correlate 33 ms gaps with queue waits, CPU scheduling and texture delivery.
4. **Lower priority.** Of 11,792 vine builds, 3,111 had a comparable prior mesh and 2,817 matched.
   Measure worker time before changing [vine admission](../../crates/cubarium/src/voxel/vine_fine/draw.rs)
   again. A six-bit face scan (`8df1e7c4c`) timed worse on the CPU and stayed out. Unmerged `rp-*`
   experiments are evidence only.

## Verification at handoff

Workspace, RTX and release checks passed. The full CPU run passed 9,502 of 9,503 tests. The layout
check used a missing build checkout. After the test-only fix in `672fa2f46`, all 175 surface tests
passed. The full suite was not repeated. The leaf change passed 137 CPU and seven GPU checks,
including picking during growth. Reviewed matching 1440p traced stills and a 720p moving mapped view.
The earlier mixed device batch was incorrectly marked CPU-only. Both failures passed separately
with a reserved GPU. No outstanding failure is known from these checks.

## State at 15 December (paused)

Wrysk paused this work on 14 December: each cut left is under 1 ms of card time. The target is not reached.

**Where it stands.** RTX 3070 machine (Ryzen 5 5600), 2560x1440, the day-12 forest at the app's opening view
(`config/desktop/terrarium.toml`: zoom 165, pitch 33.7), Smooth, mapped shadows, world at 1x. The real app on
main of the afternoon of 14 December: 44 pictures/s at 67 % render scale, 31.5 at 100 %, 12.7 ticks/s of 20.
Smooth is now AMD's FSR 3.1 upscaler, with the old resolve as the fallback.

| Card time at 67 %, ms a picture | Total | Does not shrink with scale | Shrinks |
| --- | ---: | ---: | ---: |
| Plants passes (`free_plants`: cells, grown models, cull, shade) | 6.3 | 2.8 | 3.5 |
| Terrain (`free_primary`: raster and shade) | 3.35 | 1.8 | 1.6 |
| FSR | 3.34 | 2.4 | 0.9 |
| Figures pass (`free_figures`) | 2.25 | 1.6 | 0.6 |
| Water and its shade | 2.76 | 0.5 | 2.3 |
| Sky and haze (after the upscale) | 1.27 | 1.27 | 0 |
| World feed: glow, compose, expand | 1.9 | 1.9 | 0 |
| Bloom | 0.68 | 0.68 | 0 |
| Whole picture as measured (the rows overlap a little) | 21.1 | about 13 | about 8 |

**The picture thread is the second limit.** On the 5600 it took 19.6 ms a picture in the probe (3 ms of that is
the probe's own frame copy). At 50 % render scale the card falls to 17.5 ms and the thread becomes the limit, so
render scale alone does not reach 60. Its command-buffer finishes run on two helper threads since `1f1aacfe5`
(`CUBARIUM_FINISH_ASIDE=0` puts them back): 13.3 to 10.9 ms a picture on the 5090; on the 3070 machine two runs
gave 0 and 6 %, so no gain is established there. The renderer's helpers (vine bakers, cover builders, feed pool,
listers) share six cores with the sim: with all of them off the world runs 15.2 ticks/s, so 20 needs a shorter sim
step as well.

**Main got slower on this forest on the evening of 14 December.** Back to back on the 3070 machine, the
afternoon's main (`bf0b73ead`) reads 44.2 pictures/s and 13.2 ticks/s; main just before the helper-thread merge
(`ed640b2d7`) reads 36.9 and 11.7. Card time is the same. The picture thread's lap went from 19.6 to 25.5 ms, the
per-tick encode for the renderer from 13.6 to 20.8 ms, the sim step from 64.6 to 72.9 ms (fauna sensing 14.2 to
22.8). The code merged between the two is the vine slope rule (`c8c759366`) and root-water tracking
(`c2f26ace6`). The window measured is 110 to 140 s after the save loads; whether the cost fades once dropped
vines have settled is not measured. Until it is, timings on this fixture do not compare with earlier ones.

**First to measure on pickup.** The app on the 3070 after the plant-spacing light rule merges (it thins the
uprights, and plants are the largest card pass), and whether the slowdown above is still there.

**Built and switched off.** `[light] life_step = "tick"`: plants change with the world's ticks, not with every
picture. It saves about 1 ms of card and 1 ms of picture thread. Wrysk left it off; the film shown had no plant
growing in it, so a new ask needs a film of plants visibly growing and fading.

**Sized, not built.** A second cull of hidden models against the plants' depth: 0.6 to 0.8 ms of card (87 % of
ground-cover faces and 57 % of grown-model faces are hidden at this view, but hidden faces are cheap). The sky pass
moved before the upscale: 0.7 to 0.95 ms, a look risk, so behind a switch. The sun-shadow page bookkeeping for
fading plants made incremental: 0.4 to 0.5 ms of picture thread.

**Tried without gain.** Drawing plants front to back (plant pass 4.79 against 4.87 ms). Skipping vine bakes whose
input did not change: 4 % of baker time (branch `vine-bake`, unmerged); the larger store of spare vine meshes
(256 MB, merged) removed every asked-again bake instead, a quarter of baker time. Overdraw of plant cells: their
fragments cost about 0.9 ms, their vertices 0.7.

**Measuring.** Use the app's own config for the opening view; `terrarium-512.toml` frames a closer, cheaper view.
Warm 110 s: the load's sky bake runs about 93 s. The frame log costs the picture thread about 4 ms a picture on
the 5600, so time without it. NVIDIA's `[vkrt] Analysis` thread appears in some runs and not others, and a run
with it reads about 3 % fewer pictures: check for it before comparing two arms, and repeat an outlier.
