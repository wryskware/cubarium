---
design_status: proposal
last_reviewed: 2026-12-14
decision_refs: []
---

# Handoff: vines on the steps of a grassy slope

Written from Wrysk's note of 2026-12-14 (card 20261214-bx8w2). It is a plan, not a spec. Nothing is measured and
no approach is chosen. Wrysk gave it to the plant spacing topic (card 20261214-bt5x8;
`design/handoffs/plant-spacing-2026-12-14.md`).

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

On the two ways below, with A suggested first (card 20261214-bt5x8):

> okay do "spacing". but it feels hacky to me still.

My reading, not Wrysk's words: A gets the vines off the steps by a side effect, because grass happens to stand
in front, and the step is still treated as a wall. So A is not accepted as the answer. Work out B, and bring it
to Wrysk before building either as the fix for this.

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
  It needs the vine to have a real margin too: check its income against its upkeep first. It may fall out of
  the spacing work anyway, but by itself it felt hacky to Wrysk.
- **B. The world knows its real slope.** The land is a surface that the grid stores as steps. Each open face
  gets the real direction of the ground it is part of, taken over a few voxels or from the height field the
  terrain was made from. From that, with no threshold written for vines:
  - *How much real surface a face is.* A face counts for the part of the real surface that looks its way (the
    real direction times the face's own, never below zero). The treads and risers of a stair then add up to the
    slope's true area. A riser in a slope of one step in four is about a quarter of a face of gently tilted
    ground; a riser in a cliff is a whole face of wall.
  - *Who can live there.* Soil and litter hold on a slope and slide off a cliff, as in nature. Where soil
    holds, the ground is the grass's, and its carpet runs over the real surface, risers included, in the
    simulation and in the drawing (grass draped over the step edges, which would also soften how stepped a
    slope looks). Where it does not hold, nothing rooted in soil grows, and that is the vine's wall.
  This answers "an artifact of the resolution" directly, and light, water running off and footing could read
  the same real slope. It is the larger piece of work.
- **Not suggested:** vines on rock only, or on walls of a least height. These are the hard rules Wrysk does not
  want.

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
