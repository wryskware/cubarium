# Plants on fine models with levels of detail (started 2026-12-07)
Wrysk's words: design/direction.md "Art and models", bullet "More plants on fine models with levels of detail"
(uncommitted, the file holds other threads' edits). Routing (Wrysk 12-07): engine work and rebakes = Opus;
Astra only for creative 3D (stand-in pieces and placement recipes count as 3D); hard software design = Astra +
Neon competing proposals, synthesised by the parent.

## Decided, not shipped (never park these)
- SAVE-BACKDROP MERGED f3bc45708 (12-07; indep tests found 3 defects, fixed 42e87719c). Extension build of
  f3bc45708 INSTALLED 20:26. For Wrysk later: map-editor saves get a
  backdrop too?; old saves' upscaled thumb (soft, faint side bars) or the stand-in?
- PLANT-CAP (Wrysk go 12-07; branch plant-cap, unmerged): umbrellafronds vanished at fine detail (22k plant entries
  > 16,384 sample limit, cut in model order, coarse still hidden). Round 1 3515d5b7f fixed it (pictures SEEN).
  Indep tests 4e852c570: 2 fail (A plants lose place past 65,536 nearer instances; B budget-edge stand pulses).
  4K timing (5090, fine detail fine): low 42.6 -> 57.4 ms, b180p7 22.5 -> 58.4 ms: REGRESSION. PLANT-CAP-2
  RUNNING (renderer-worker, /build/scratch/PLANT-CAP/brief-2.md): A, B, the cost. Then merge + rebuild.
  ASKED Wrysk 12-07, no answer yet: draw only each plant's nearest map copy fine (~3x more plants fit).
  Base cost is itself 42 ms at 4K at fine detail "fine" (Wrysk's setting): worth raising after the merge.

## Shipped, waiting for Wrysk's play
- FINE PLANTS on main 2644db93b, INSTALLED (ext 1da36f448, 12-07 19:12): bloomcrown, umbrellafrond, siphonreed,
  glowcap fine near the camera; models assets/voxel-models/fine/*.fvp; load only at 125 mm worlds.
  Wrysk's World 6 was fauna 102 (refused since BELLWING-LIFE 7722f28f3): converted by a throwaway script into
  slot "World 6 kept" (load probe passed; script deleted). It has no animals but its colony.
- Known: hosted count::a_count_request_is_answered_once flaked 3/11 on the branch (0/2 main), cause unsettled;
  voxel::tests::load_or_create_world_resumes_saved_state overflows its stack on main too (came with d66b9d8e6).
  assets/fine-models/bloomcrown.fvx no longer loaded by the app (one main test reads it).

## Parked
- PIECEWISE VAULTTREE + LANTERNBERRY (Wrysk 12-07): "hold off on vaulttree until i can get decent models made for
  the pieces." No Astra rounds, no P3. Branches only: piece-plants 13cde348b (engine trial: blueprint, layout,
  FinePlace::Piece, 125 mm stamp; cut from fine-plants 34709ea77, needs porting over rounds 3-9), piece-models
  c8bb2c0a4 (Astra's rejected 33 pieces). Plan /build/scratch/PIECE-PLANTS/plan.md; piece contract = Decision 7
  (FVX1, 7.8125 mm, every piece under 512 a side, sockets, pieces.json). P1 numbers: layout 0.01 ms, stamp 2.6 ms
  mean / 8.4 worst per change, 41 pieces a tree. Far look = stamped own coarse cells (Wrysk).

## Open with Wrysk (one at a time, after they play)
- Hand-over dither look: art/gen/runs/fine-plants-2026-12-07/round-6/handover-at-play-distance.mp4.
- Glowcap magenta speckles keep/remove (authored #F607FC; coarse bake drops them).
- Fine glowcap light pool smaller than coarse; unlit fine lip brighter (196 vs 111).
- Coarse ripe-fruit glow fades over 4 s, fine over emit_fade_s 2 s: which.
- Quad merging (keeps 49-67% of face records) build or not; 15.6 mm umbrellafrond comparison.
- Designed models (Astra xhigh, measured fit) for bloomcrown/lanternberry (signed-off art); concept art "in
  reverse" for vaulttree, umbrellafrond, glowcap.
