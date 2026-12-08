# PARKED (Wrysk, 2026-12-07): until Wrysk has decent models made for the pieces

Wrysk, 2026-12-07, on Astra's piece sheets: "the vault tree sheets are still super bad. the existing models are way
better." Then: "we're gonna have to hold off on vaulttree until i can get decent models made for the pieces."
Lanternberry groves are parked with it (same piece system).

## What exists (branches only, nothing on main)
- `piece-plants` 13cde348b: engine trial. Blueprint, layout, `FinePlace::Piece`, a 125 mm stamp. Cut from
  fine-plants 34709ea77; it needs porting over the later fine-plant rounds (3-9) before it builds on main.
- `piece-models` c8bb2c0a4: Astra's 33 pieces, rejected by Wrysk.
- Plan: /build/scratch/PIECE-PLANTS/plan.md (scratch, may be gone). The piece contract is its Decision 7:
  FVX1 files at 7.8125 mm, every piece under 512 voxels a side, sockets, a pieces.json.

## Numbers from the trial (P1)
- Layout 0.01 ms; stamp 2.6 ms mean, 8.4 ms worst per change; 41 pieces a tree.
- Far look: the tree's own stamped coarse cells (Wrysk's call).

## When it restarts
- No Astra rounds and no P3 until Wrysk brings piece models they are happy with.
- Fine plant models live in `assets/voxel-models/fine/` (the game loads nothing from `art/`).
