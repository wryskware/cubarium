# Play fixes (thread cubarium-76, started 2026-12-01): Wrysk's play session on the desktop 5080 (pruned 12-08)
Pruned 2026-12-08 by LEDGER-SPLIT; untouched since 12-07 14:12. Merged work is in git log.
Moved out: bird art, bellwing pigment proposal, pest review, eco-balance ownership, stonecushion assessment ->
design/bird-art-and-eco-balance-plan-2026-12-08.md. Bellwing boom profile -> design/handoffs/bellwing-boom-profile-2026-12-07.md.

## Facts current work depends on
- Fixtures meaning the old picture ask for four samples by name (CoreLook::four_samples()); under Smooth every
  frame redraws. A vine has up to half a voxel of depth; flat marks need light.vine_fine = false. Default
  camera Collide is Clear; fixtures needing the old camera select Lift/Off.
- App extension: one build at a time, never while the app runs. Recipe: copy
  /build/scratch/PLAY-FIXES/app-ext-build-1a0a1d701.json with the new sha, `lab submit`, `lab wait --job ID`.
- Played save copy: /build/scratch/PLAY-FIXES/save/World 5 (autosave) (tick 168841).
- Hidden captures: the 5080 cannot present to Xvfb; name the 5090.
- Ecology balance is this thread's to orchestrate (Wrysk 12-03; quotes and method in the plan doc above).

## Decided, not shipped (never park these)
- QUIT-COMPILE 6ff4b3d77 is in the app but never tried: Wrysk to try a quit mid cold compile; no independent test.

## Open with Wrysk (look/feel, one at a time)
- CAM-ZOOM (603e3de62): is the 139-voxel World 5 opening too close? (/build/scratch/CAM-ZOOM/*.png; delete once answered)
- CAM-COLLIDE (a41ab99da): (b) does a 4-voxel clearance feel right? (c) rise vs tilt-steeper.
- CAM-ANCHOR (00f917319, ANCHOR_GLYPH in game/world/world_view.gd): keep/drop/size after play
  (/build/scratch/CAM-ANCHOR-PICS, delete after). Real pointer capture under Hyprland not verified headless.
- TOP BAR (8f8b48d5d + 3273ea42e): words vs icons on the speed buttons, the Paused label, the bar in plan view /
  screensaver.
- FONT: full Gridlite at game/fonts/gridlite-pe-vf-all.ttf (4e3aa1637); Wrysk curious about Punctum + a
  home-made grid (not started).
- The 5080 at 4K is unmeasured.
- How a year is shown (asked 12-02): now with thread cubarium-8f (bird-year-stonecushion.md).
- The lanternjaw's niche and the bellwing pigment proposal (plan doc above).
- SIM-3X study's six questions (design/7_Research/sim-3x-structural-2026-12-02.md): the first (may the plant
  clock slow?) is answered in direction.md; the others are unconfirmed; its 8-arm measurement needs Wrysk's go.

## Owed / small open (12-07)
- `graft build`; regenerate design/parameters.md against main to confirm the hand-merged row count; full merge
  checks not rerun after the 12-07 night merges (tip 9807b2e53).
- `prey_of` still counts prey refused for juveniles-only / ashore-only; riders grow slower than free hatchlings
  (11 vs 3 days to shedding); cover plants and ripe bloomcrowns are not nameable by click; between a load and
  the first frame a click still says sky; leftover test folders in Wrysk's real app folder (ask before clearing).
- ECO-C2/C3 reviews: design/handoffs/ecology-tuning-audit-review-2026-12-02.md (untracked, not this ledger's to commit).
- LABD: lab-idle merged 6cfbf3a18; WRYSK TO RESTART labd (see labd-fixes.md).
- Scratch to delete once Wrysk is done with the save: /build/scratch/{BONDS,ECO-READ,LJ-GROW,PICK-SKY}
  (the other five listed earlier are already gone).
