---
design_status: proposal
last_reviewed: 2026-12-14
decision_refs: []
---

# Handoff: the drone's sensor view (an animal hidden by plants shows in the cyber look)

Written for a new builder thread, from Wrysk's direction of 2026-12-14. It is a plan, not a spec: where it is
silent, do the plain thing and say what you chose. The look choices in it are Wrysk's and are not made.

## What this is, plainly

In the drone's camera view, where plants hide an animal, that spot of the picture is drawn in the cyber look of
the plan view, as if the drone had switched to another sensor there, so the animal can be seen. An ordinary game
builds this the way it shows a unit behind a wall: a second draw of the hidden thing in a "sensor" style, shown
only where the normal picture hides it.

## Why

Wrysk watched a Veilhound make a kill and eat, and could not see it: it happened in a patch of reeds and
lanternberries. A grown siphonreed is 1.5 m tall and a lanternberry 1.1 m; the Veilhound stands 0.6 m. The
plants are also to be thinned (`design/handoffs/plant-spacing-2026-12-14.md`,
`design/handoffs/glowcap-troops-2026-12-14.md`), but a reed bed should still hide a hound, so thinning does not
replace this.

## Decided (Wrysk, 2026-12-14)

- Build it.
- Only in the drone camera mode. The orbit view and the plan view do not get it.
- It is styled as the drone using its other sensors: the cyber view, on the spots that are hidden.
- Not a thermal look: plants would block heat too.
- What shows in the spot (look question 1, from pictures of three options): **B**, a patch round the animal
  in the cyber look with the ground, the animal and the plants as outlines, but with the plants faded and the
  animal shaded a bit, and the patch fairly tight: "almost like A but without context A makes it look like
  its floating".
- The patch's edge (look question 4, from pictures of a fade, a rim and scanlines): **Scan**, the edge breaks
  into the cyber look's own horizontal scanlines, like a sensor feed at its border, "if it's done well and
  isn't expensive". The patch also eases in and out by the same rows.
- Which animals (look question 2, 2026-12-15, from pictures of three options): **A**, only the animal picked on
  the drone's screen. Every hidden animal within 20 m of the drone (B) is a dev panel switch for now; Wrysk sees
  B as a possible tech-tree upgrade later, and A itself might become an unlock.

## What exists to build on

- The drone view, first and third person (C toggles), and its screen: `design/ui/drone-hud-plan-2026-12-09.md`,
  `game/world/drone_screen.gd`, `game/world/drone_tape.gd`. The screen is watching only, on plates of black at
  85 % with pixels of the player's one colour. It already puts brackets round the picked animal, from the
  renderer call `free_animal_bounds` (`crates/cubarium-godot/src/renderer.rs`).
- The cyber look: the plan view is a view mode of the render core in three treatments (merge ea88de119;
  `crates/cubarium-gpu/shaders/rcore_plan.wgsl`, `crates/cubarium-gpu/src/wgpu_backend/render_core/plan*.rs`;
  `set_plan_mode`, `set_plan_treatment`; headless pictures with the example `plan_capture`). Wrysk picked C,
  dark solid forms with neon edges, at 50 % of B's shading, for the plan view. A (minimal outline) and B
  (volumetric) stay as settings, and Wrysk said they "might have different use cases": this may be one.
  Record: `design/art-direction/cyber-model.md`.
- A whole frame in the plan view cost 5.5 ms at 4K on the RTX 5090 (the normal picture 7.85 ms).

## Left to the builder thread: bring these to Wrysk as pictures, one at a time

1. **What shows in the spot.** (a) The animal alone, drawn in the cyber look through the leaves. (b) A patch
   around it where the plants turn to cyber outlines and the animal and the ground behind them are drawn in the
   cyber look. (c) The same patch with the plants left out. Wrysk's words, "the cyber view for spots that are
   occluded", read most like (b); show all three.
2. **Which animals.** Every hidden animal in view, only those within some distance of the drone, or only the
   picked one. A suggestion to show: all within a range, and the picked one at any range.
3. **Hidden by what.** Plants only, or rock and ground too. Seeing into caves is its own backlog item
   (`design/backlog.md`, "See into caves behind surface walls"); do not fold it in without asking.
4. **The spot's edge, and how it comes and goes.** Nothing pops: it eases on the frame clock. Marks drawn
   straight on the picture need a dark edge, because the world is itself blue and cyan (found in the drone HUD
   plan).
5. **Its colours.** The cyber palette, or the player's one colour. Amber, white and red are taken (pending,
   highlighted, blocked).

## Limits

- The drone's screen leaves out a scanner, a minimap and bars over animals on purpose (`design/game-pillars.md`:
  the world rewards watching). This is a way of seeing through the camera, not a dial; keep it that way.
- 60 pictures a second is a requirement and the RTX 3070 machine is short of it today
  (`design/tasks/performance.md`). Draw only the spots, not a second whole frame, and draw nothing extra while
  no animal is hidden. Time it on the 3070 with several animals hidden.
- No window on Wrysk's screen; pictures are taken headless, on a copy of a save.

## How to check

- A fixture of the scene that started this: a Veilhound standing and feeding inside a reed bed and inside
  lanternberries, on a copy of "World 6 kept" (the autosave of 2026-12-14 12:30 is the world Wrysk was
  watching). Pictures before and after, first and third person, by day and at night.
- The orbit view and the plan view are unchanged, pixel for pixel.

## Not in this work

The orbit view; seeing into caves; thinning the plants; what a species being "known" means to the AI.
