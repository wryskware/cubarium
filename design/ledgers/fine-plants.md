# Plants on fine models with levels of detail (started 2026-12-07)
Wrysk's words: design/direction.md "Art and models", bullet "More plants on fine models with levels of detail".
Routing (Wrysk 12-07): engine work and rebakes = Opus; Astra only for creative 3D.

## Decided, not shipped (never park these)
- Nothing. Everything decided is merged and installed (extension c5068ef8e, 12-08 05:20).

## Shipped, waiting for Wrysk's play
- FINE PLANTS (main 2644db93b): bloomcrown, umbrellafrond, siphonreed, glowcap fine near the camera; models
  assets/voxel-models/fine/*.fvp; load only at 125 mm worlds.
- SAVE-BACKDROP (main f3bc45708, fixes 42e87719c): the save's picture behind loading and Continue.
- PLANT-CAP (main c5068ef8e): plants past the fine budget draw coarse, never vanish; nearest that fit drawn fine.
  4K 5090 fine detail fine: low 42.9 -> 26.6 ms, high 35.5 -> 19.4, b180p7 22.6 -> 26.8 (draws plants that vanished).
  Known: when a map copy is in view all fine plants switch to coarse at once (pops, nothing vanishes); copies
  counted only +-1 lap; animals and buildings still draw every copy at the nearest level.
- Known: the cubarium-gpu device tests hang (all threads asleep, 0% card) when cargo runs them many at a time;
  --test-threads 2 runs plant_visibility + fine in 13 s. The desktop 5080 VRAM watchdog aborts desktop GPU jobs.
- Known: voxel::tests::load_or_create_world_resumes_saved_state overflows its stack on main (came with d66b9d8e6).

## Parked
- Piecewise vaulttree + lanternberry groves: design/parked-piecewise-vaulttree-2026-12-07.md.

## Open with Wrysk (one at a time)
- ASKED 12-07, no answer: draw only each plant's nearest map copy fine (~3-4x more stands fit the budget).
- NEXT to raise: fine detail "fine" base cost is ~42 ms at 4K low view, over the 16.7 ms budget.
- Map-editor saves get a backdrop too?; old saves' upscaled thumb (soft, faint side bars) or the stand-in?
- Hand-over dither look: art/gen/runs/fine-plants-2026-12-07/round-6/handover-at-play-distance.mp4.
- Glowcap magenta speckles keep/remove (authored #F607FC; coarse bake drops them).
- Fine glowcap light pool smaller than coarse; unlit fine lip brighter (196 vs 111).
- Coarse ripe-fruit glow fades over 4 s, fine over emit_fade_s 2 s: which.
- Quad merging (keeps 49-67% of face records) build or not; 15.6 mm umbrellafrond comparison.
- Designed models (Astra xhigh, measured fit) for bloomcrown/lanternberry (signed-off art); concept art "in
  reverse" for vaulttree, umbrellafrond, glowcap.
