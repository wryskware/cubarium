---
design_status: exploration
last_reviewed: 2026-10-22
---

# AI world model — interactive art direction

Wrysk selects the look. These are concepts, not implemented rendering or a finished direction.

## Wrysk's starting direction (verbatim, 2026-10-22)

> a virtual cyber/synth model of the world, where like everything in the world is outlines in glowing cyber colors blue/purple/etc. and have bloom and scanlines via post-processing shaders.

> This is an interactive art-direction session with me (Wrysk). The look is my call. You generate options, show them to me side by side, and ask me one question at a time. Never pick a look yourself and present it as done.

> oh wait. ignore the comfyui line

## Scope supplied by Wrysk

The player is the colonists' AI. Its model view is used to sculpt building and digging plans as ghosts; jobs are the difference between the plan and the world. The model shows only colony knowledge. The surface is known on landing; underground rock stays unknown until dug or scanned. Unstudied species have unidentified shapes. Known and unknown must be distinguishable at a glance.

The view must eventually accommodate terrain, water, plants, animals, approximately 1 m humanoid colonists, digging and building plans, beacon radii, drone paths, priority dots, and small blocked/refused marks.

Context: [colony orders](../colony-orders-brainstorm-2026-10-22.md), [UI language](../ui/design-language.md), [world art direction](Cubarium_Art_Direction_v0.1.md).

## Round 1 — base visual treatment

Reference: `art/gen/runs/free-cam-2026-10-19/quick/panels/b-three-quarter-smooth-edges.png`.

Four proposed treatments: A pure outlines; B dark filled forms with neon edges; C terrain contours; D point cloud. Each uses the same reference composition, cyber blue/purple colours, bloom and scanlines. The first comparison concerns the overall visual treatment. Detailed knowledge states, plans, inhabitants and transitions remain open for later rounds.

Outputs and complete prompts: `art/gen/runs/cyber-model-2026-10-22/`.

**Outcome:** the agent rounds didn't land. Wrysk generated a batch himself with Google's model
(`art/gen/runs/cyber-model-2026-10-22/gemini/`, gitignored) and picked from that.

## Wrysk's picks from the Google batch (2026-10-22)

> google had the best batch of concept art. two that stand out are [...] with 1 being a more minimal
> outline view and 2 being a more volumetric variant. both are good and might have different use cases.
> i definitely like its ideas about various HUD and unit info

- **Minimal outline:** `art/gen/runs/cyber-model-2026-10-22/gemini/AI_model_of_colony_world_20261022051213.jpg`.
  Wireframe voxel edges in blue and purple on near-black; animals and plants keep close to their own
  colours, just as outlines (Wrysk: "in the minimal view, i think animals and plants kinda are sticking
  close to their orignal colors, just as outlines"); thin corner brackets on selected units; faint
  scanlines.
- **Volumetric:** `art/gen/runs/cyber-model-2026-10-22/gemini/AI_model_viewing_colony_world_20261022051210.jpg`.
  The same edges over translucent glowing volume and stronger bloom, with falling data streaks.
- **Both are good, likely for different uses** (which view gets which is open).
- **HUD and unit info he likes (from the volumetric one):** tags pinned to things ("FLORA SURVEY",
  "LIFE SIGN", "FAUNA DETECTED") with brackets round the unit; drone flight arcs; telemetry and scanner
  panels in the corners. The text in the images is generated filler; the ideas are the tags, brackets,
  arcs and corner panels.
