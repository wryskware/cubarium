---
design_status: leaning
last_reviewed: 2026-12-08
decision_refs: []
---

# World and terrain

Wrysk's direction for the shape of the world, its map types, how terrain is made, founding and scale, moved from
`design/archive/direction-2026-12-08.md`; a leaning, like the rest of this page. Nothing here is decided by the ledger.

Earlier plans this page rests on: `design/terrain-generation-plan-2026-09-21.md`,
`design/caves-and-hollows-plan-2026-09-21.md`, `design/wrap-both-ways-plan-2026-10-23.md`.

## The shape of the world

- **The map is the whole world.** There is nowhere to leave to; for the animals: `design/fauna.md`, "Nothing
  leaves the world".
- **Square worlds wrap both ways.** A square world (512²) is a torus, wrapping in x and in z. The plan:
  `design/wrap-both-ways-plan-2026-10-23.md`.
- **The strip keeps its ring and back wall**: it wraps in x only. For the strip's fixed view (a 30° tilt) the
  terrain tries not to occlude anything: the height peaks or plateaus at the far edge.
- **Ring maps are most likely not going to be a thing any more** (Wrysk, 2026-12-07). It is not an order to
  remove them; no work is spent on faults only ring maps have.
- Which camera a world opens with (the orbit camera always; the fixed camera is a setting):
  `design/ui/in-play.md`, "The camera".

## Map types

- **A growing roster**, each type first-class. The target looks are the six Flux 3 concepts
  (`art/gen/runs/terrain-concepts-2026-10-23/flux3/overview.png`), and all six are wanted. The build order: stacked
  masses round a lake, karst, caldera, mesas, fjords, valley lakes. Research:
  `design/7_Research/terrain-creative-{opus,astra}-2026-10-23.md`.
- **The terrarium generator is the bar**: the designed-terrarium look of the concept art (see the handoff), with
  Kowloon and Hong Kong massing. Mostly open levels plus some chambers. Terraces are not flat, and levels are not all one
  storey high; plants top out like earth trees. The cat tree inspires terraces and spaciousness only. Background:
  `design/handoffs/landscape-generation-rethink-2026-09-22.md`.
- **The rolled scarp is for tests only.** Ridge, massif and crater are rejected: everything in them was flat and
  sparse.
- **Stacked masses round a lake** (round 5, approved). Landmarks can be on the lake's shores. It goes in the New
  World picker and the Map Editor.
- **Karst.** Round 1 is the right direction. Round 2 (uneven setbacks, rubbly soft towers, no stripes, broader
  channels, fewer slimmer towers) came out flat, its karsts tiny and sparse, so that nothing could use them. The
  Flux illustrations are taken for their general idea, not literally. The next round stays close to round 1:
  raise the islands, rough the towers, and "keep the number of karsts but make them bigger".
- **Caldera.**
  - The crater lake on top is the spring source, and a waterfall out of the caldera feeds a river that runs
    through the valley around it.
  - A big fall: about 200 L/s, against the terrarium spring's 1.6–8 L/s. Wrysk likes the idea of a massive flow,
    if it can be made to happen. The water cost is to be worried about later.
  - A flat shore bench just above the lake, inside the rim, and the outer cliff kept, so the top stays a safe
    habitat that needs stairs: once the colony's tech can build stairs up to it, there is room there for homes
    and workshops. Softening the outer slope was not chosen.

## How terrain is made

- **Method**: compose, then a layered height stack, then water, then the voxel carve.
- **Natural terrain, not vector shapes** (a leaning): natural fractal land algorithms, in their many variants,
  for the base terrain, then features added, then a blending step, as one pipeline shared by the map types.
  Waterways must not look drawn in a vector tool. The review and proposal:
  `design/7_Research/astra-terrain-pipeline-2026-10-28.md`.
- **Rules from the stack rounds**: always erode after generation; features whole or none; outlines shaped by
  geology and water, never spline blobs; routes up look like geology (talus, ledges), never stairs; coverage
  over "fewer, taller, narrower"; vary softness and height.
- **Lakes are big and irregular.**
- **Headroom.** Leave room above the map's tallest point so that plants and animals still fit; just enough height
  for colonists and maybe some of their buildings is all right. Open: letting life go above the grid locally.
- **Map views**: full-size 2D topographic maps (a height heat map, water shaded), from a small tool or library
  that reads a map file.

## Exposed rock

- **The terrain gets exposed rock**, which it barely had: the generator exposed rock only as pool beds and their
  rims. The first need is the stonecushion, a succulent that lives on dry rock (`design/flora.md`, "Stonecushion's
  ground"). Where and how much rock goes by default is still Wrysk's to pick; the trial and the look are below.
- **Four kinds sit behind new-world settings**: bare crests, cliff-top ledges, scree at cliff feet, and outcrops
  (`/build/scratch/ROCK-TERRAIN/rock-terrain-sheet.png`). Crests plus ledges, at the middle amount, are a trial
  with the stonecushion, not a default; the trial runs on the terrarium map, which works as a test though Wrysk
  no longer uses it.
- **The look of bare rock**: a toned-down pale cap with some grain (from the seven looks in
  `/build/scratch/ROCK-LOOK/rock-look-stack-sheet.png`: lift, lift more, pale cap, slate, rose, grain, strata).
  Strata may come in only if it stops being uniform stripes: drawn as one flat tone per whole voxel face, it may
  be confused with the face colours that already mean wetness and the like.
- **Later: the vine as a rock-seep drinker.**

## Founding

- **Founding does not simulate water into place.** Lakes and moisture are set directly (basins filled to their
  spill level), some checks run, and the world moves on. A fix that changes how a founded world looks is still
  Wrysk's call.

## Scale

- **Bigger maps for the colony.** The water table should vary per column. Pathfinding is chunked HPA*.
- **Things that are not visible are optimised, but the camera decides drawing only**: ecology runs the same
  watched or not. `design/sim-speed.md`, "What may change for speed".
- **Bigger sim voxels**, with organisms still drawn at today's resolution, are an idea, not chosen:
  `design/sim-speed.md`, "A coarser sim voxel".
- **Wardian's display world is wide and deep**: twice as deep as its old 640 × 128 × 96 world, or at least 128
  deep.

## Pointers to direction that lives elsewhere

- Each map is one asteroid of a belt round a red dwarf: `design/game-pillars.md`, "The setting".
- The torus is meant to stand for the whole planetoid, so why the whole world shares one season and weather at
  once is unexplained so far: `design/weather-and-year.md`, "The Core's dry and wet cycle over the game".
- The Map Editor (generated terrain stays primary; terrain, then water, then populate; founding checks):
  `design/map-editor-plan-2026-10-24.md`, and `design/backlog.md`, "Ideas from Wrysk's direction log (not decided)", "The Map Editor".
- An automatic ambient camera (drone sweeps) for torus worlds, and worlds that warp back into a sphere when zoomed
  far out: `design/backlog.md`, "Ideas from Wrysk's direction log (not decided)", "Ambient mode and the camera" and "The world".
- The spring and the water cycle: `design/water.md`.
