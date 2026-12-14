---
design_status: proposal
last_reviewed: 2026-12-14
decision_refs: []
---

# Handoff: vines on the steps of a grassy slope

Written from Wrysk's note of 2026-12-14 (card 20261214-bx8w2). It is a plan, not a spec. Nothing is measured and
no approach is chosen.

## What this is, plainly

A rolling hillside is one sloped surface, and it is the grass's ground. The little vertical faces in it are only
how the grid draws a slope. A vine is a climber of walls: it lives where it can climb above the plants on the
ground, and loses where it would have to live behind them. So a grassy slope should carry grass, and a wall
should carry vines, without a rule that says so.

## Wrysk's words (2026-12-14)

> even in rolling slopes, we get vines growing on the vertical faces between the grassy z-levels. really dont
> know how we should handle this, just that it doesnt really make sense beacuse like the vertical face there is
> kinda more of an artifact of the simulation resolution rather than intentionally a vertical step. but in any
> case, i dont want to just create some hard rules to try to fix it.

## Why vines take the steps today

Read from the code on main, `crates/cubarium-voxel-flora/src/cover.rs`:

1. **Any side face is a wall.** A face can carry vine when its voxel is solid natural ground of any kind, soil
   included, and the voxel in front is air and not flooded (`face_eligible`, line 222). A riser one voxel tall
   between two turf treads qualifies.
2. **The vine is built to climb stairs.** A runner crosses a tread one voxel deep to the next riser up or down
   (`stair_up`, `stair_down`, lines 296 and 305), and a stepped slope's risers count toward a founder's wall.
3. **The grass in front does not shade it.** A side face's light is the sky seen from the voxel in front of it
   and nothing else: "Shading by stand crowns is not in it (v1)" (`face_light`, line 242). Grown springturf is
   12.5 to 19 cm tall and stands in exactly that voxel, in front of a riser 12.5 cm tall.
4. **Vines and ground plants do not compete for room.** They share a root site and compete only through its
   soil water, which a wet world does not run short of.

## Ways to handle it, for Wrysk to choose with pictures

- **A. The plant standing in front of a face shades it and holds its room.** A vine face's light and room come
  through the voxel in front of it, and whatever grows there takes its share first. A riser one voxel tall on
  a grassy slope sits wholly behind the grass, so a vine cannot pay its way there; on a wall, only the bottom
  row is behind the grass and the vine climbs out into the light; on bare rock steps nothing stands in front
  and the vine keeps them. No height or material is written anywhere. This is the same general rule as the
  plant spacing handoff's steps 2 and 3 (`design/handoffs/plant-spacing-2026-12-14.md`), applied to vine faces.
  It needs the vine to have a real margin too: check its income against its upkeep first. My suggestion to try
  first.
- **B. The world knows its real slope.** Each surface face gets the slope of the ground around it, taken over a
  few voxels or from the height field the terrain was made from. Ground gentler than a cliff is ground whatever
  its steps: the grass carpet covers it across the risers, in the simulation (a vine must beat the grass for
  that face as one plant beats another) and in the drawing (grass draped over the step edges, which would also
  soften how stepped a slope looks). This answers "an artifact of the resolution" most directly and other
  systems could use it, but it is the larger piece of work.
- **Not suggested:** vines on rock only, or on walls of a least height. These are the hard rules Wrysk does not
  want.

A and B do not exclude each other: A first, and B if slopes still read as stairs, or if vines still take bare
soil risers where the grass is thin.

## What it touches

- The plant spacing topic is changing how plants shade each other and take room; A belongs with it or right
  beside it. Tell that topic before touching the light code.
- Drawing and speed: the fine vines sit at their cap of 500,000 quads and their bakers hold more than one
  processor core (`design/tasks/performance.md`). Fewer vine faces on slopes eases both. Wrysk also guessed that
  the fine vine's repeating square comes from vines living in patches one to three faces across
  (`design/flora.md`, "Latticevine"); these risers are those patches.
- The vine's fruit and nectar feed bellwings and seedporters. Fewer vine faces is less of both: tell the ecology
  rebalance topic.

## First steps

1. **Measure on a copy of Wrysk's save**: covered vine faces by the height of the wall they are on (1, 2, 3 or
   more faces) and by what grows on the tread in front. The example `vine_wall_diag` groups faces into walls;
   it reads a census save, so it needs to take an app save. This says how much of the vine lives on slope steps.
2. **Pictures for Wrysk**: the same slope and the same cliff today, under A, and under B.

## How to check

On a grown world of the game's settings: a grassy slope carries no vine on its steps; walls and overhangs keep
theirs; bare rock steps keep theirs; vines still flower and fruit enough for the animals that eat from them.
