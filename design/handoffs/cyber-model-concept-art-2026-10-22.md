# Prompt: concept art for the AI's "cyber model" view (Wrysk's interactive thread, 2026-10-22)

Paste everything below the line into a fresh interactive session in /home/wrysk/wryskware/cubarium.

---

We're doing concept art together for one view in Cubarium's colony game: the AI's model of the world. This
is an interactive art-direction session with me (Wrysk). The look is my call. You generate options, show
them to me side by side, and ask me one question at a time. Never pick a look yourself and present it as
done.

## What the view is
- In the colony game the player is the colonists' AI. It has two views: the real world (today's renderer)
  and its own model of the world. The model is where you plan building and digging. You sculpt the future
  as ghosts, and the colonists' jobs are the difference between the plan and the world.
- The model shows only what the colony knows. On landing the AI knows the surface shape; rock underneath is
  unknown until dug or scanned by survey beacons; species nobody has studied show as unidentified shapes.
  Unknown and known must read differently at a glance.
- Things that appear in it: terrain, water, plants, animals, colonists (about 1 m humanoids), planned dig
  volumes and building ghosts, beacons with a radius, drone flight paths, priority dots on orders, and
  small marks where something is blocked or refused.
- Background and context: `design/colony-orders-brainstorm-2026-10-22.md` (Wrysk's reactions and the
  combined model), `design/ui/design-language.md` (the game UI's neon language), and
  `design/art-direction/` (the world's art direction).

## My direction so far
"a virtual cyber/synth model of the world, where like everything in the world is outlines in glowing cyber
colors blue/purple/etc. and have bloom and scanlines via post-processing shaders."

Everything else is open: how much fill versus pure outline, line weight, how terrain contours read, how
the unknown looks (static? blank? sparse dots?), how ghosts and plans differ from what exists, how
animals and colonists read, the transition between the two views.

## Reference screenshots of the normal view (today's renderer, smooth edges, free camera)
- `/home/wrysk/wryskware/cubarium/art/gen/runs/free-cam-2026-10-19/quick/panels/a-today-view-smooth-edges.png`
- `/home/wrysk/wryskware/cubarium/art/gen/runs/free-cam-2026-10-19/quick/panels/b-three-quarter-smooth-edges.png`
- `/home/wrysk/wryskware/cubarium/art/gen/runs/free-cam-2026-10-19/quick/panels/c-close-up-smooth-edges.png`
- `/home/wrysk/wryskware/cubarium/art/gen/runs/free-cam-2026-10-19/quick/panels/d-overview-smooth-edges.png`

Use these as the base for "same scene, model view" concepts, so I can compare world and model directly.

## How to work
- Generate with the local ComfyUI first (Qwen-Image 2.1 reference-edit on the screenshots), using the
  `generate-cubarium-assets` skill; GPT-image via codex only if local can't get there. Batch candidates
  in one latent batch and log seed and batch index.
- Start with 3–4 clearly different takes on one screenshot (b-three-quarter), shown side by side with the
  original, big readable labels. Once I pick a direction, carry it to the other three shots, then explore
  the open items above one at a time.
- If a quick shader-style mock (outline/edge-detect, bloom, scanlines over a render) is faster than image
  generation for a question, do that instead and say so.
- Outputs go in `art/gen/runs/cyber-model-2026-10-22/`. Give me absolute paths. Write my picks and my exact
  words into `design/art-direction/cyber-model.md` as we go.
- Never open a window on my screen: headless renders only, or `scripts/hidden.sh` if a window is truly
  needed. Keep replies short; one question per message.
