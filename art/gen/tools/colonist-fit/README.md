# Colonist clothes: made once on the man, generated onto any body

The art-time generator of `design/colonist-pieces-plan-2026-12-07.md`, section 2 (package 3, FIT-LOOK), and the
cartographer's shirt, trousers, coat and boots (the boots BOOTS, Wrysk 2026-12-09, card 20261209-jzg24 C) (round 4 pictures, `art/gen/runs/colonist-look-2026-12-07/r4/cartographer-m-*`)
made on the man's base body to test it. It writes piece files. The game's colonists wear what its `game` stage makes
(the man and the woman alone, bodies to dressed GLBs), which the colonist-body tool installs (its rebuild.sh `dress`).

```sh
# from the checkout root, as labd jobs; RUN is a scratch folder (not under art/ or /tmp)
lab quick --name fit-make --threads 4 --mem-gb 10 -- sh art/gen/tools/colonist-fit/rebuild.sh RUN bodies make glb
lab quick --name fit-views --threads 6 --mem-gb 8 -- sh art/gen/tools/colonist-fit/rebuild.sh RUN views
lab quick --name fit-close --threads 6 --mem-gb 8 -- sh art/gen/tools/colonist-fit/rebuild.sh RUN close sheet
```

Stages (each one script; `rebuild.sh RUN STAGE ...` runs them; every one stays under four minutes):

- `bodies.py RUN`: the test bodies as grids (`lib/body.py`) in `RUN/bodies/`: the man and the woman (the colonist-body
  tool's `make.py`, run into `RUN/bodies` first), the heavy test body (that tool's own code with `lib/body.py heavy`
  added to its BUILDS: invented, not a game build), and the man and the woman at 0.92 and 1.08 height (choice 4 A: the
  body's signed distance scaled and sampled at the same voxel size; the head and hair keep their size and move with
  the head joint).
- `make.py RUN`: the garments made on the man (`lib/design.py`) written as pieces, `RUN/pieces/{shirt,boots,trousers,coat}.fvx`
  with `palette.json` and `garments.json` (made-on build, stacking order, free parts and their anchor addresses);
  lifted from those files and generated onto every body (`RUN/gen/<body>/`); made directly on the woman and the heavy
  body as hand-fitted references (`RUN/hand/<body>/`); stacked (`RUN/dressed/`); measured (`RUN/numbers.json`).
- `glb.py RUN [NAME ...]`: each dressed body as a skinned GLB (the colonist-body tool's writer; rest and walk, each body
  hanging its arms as its build does), and how far its hands and forearms sink into the rest of it at rest and through
  the walk (`lib/clear.py`); on man-gen and woman-gen a hand may not sink at all.
- The boots' sole is one row under the foot, sunk into the ground: the rig and clips stay the bare body's, so the
  feet stay planted and the colonist stands where it did (`lib/design.py` docstring); generated cells under that
  row are dropped (`design.on_ground`).
- `game` (rebuild.sh): `bodies.py RUN man woman`, `make.py RUN man woman`, `glb.py RUN man-gen woman-gen`. `make.py`
  checks that `lib/design.py` PALETTE is the colonist-body tool's `skin-palette.json` `clothes`.
- `render.sh RUN NAME[:views|close] ...`: background Blender, Cycles on the CPU (`studio.py`), into `RUN/renders/`.
- `sheet.py RUN OUT.png`: the review sheet.

## How it works

- **Body address** (`lib/address.py`): a skin voxel's bone, how far along it (a fraction of the bone's length, from
  its joint toward its child's), and which way round it (the angle from the skeleton's forward). Bone axes: joint to
  child joint; the hand to twice its hold socket; the head straight up; the shin to the physical ankle (where the walk
  turns the foot, 13.5 cells up on every build, not the skeleton's foot joint, whose height differs between builds);
  the foot straight forward through its middle (5 cells up) to its toe, so that the boots land on the same spot of
  every foot.
- **Layers**: a cell outside the body is in layer round(d), d its Euclidean distance to the nearest body cell (its skin
  voxel), up to 12 layers. Each grown cell is noted under its skin voxel's bone, its own place along and round that
  bone, and its layer, so no two cells share a key.
- **Lift** (`lib/fit.py Table`): every grown cell of the made-on body is a row, valued by what each garment's shell has
  there (a material or nothing). One nearest-neighbour tree per bone and layer; a step along a bone counts in the
  made-on bone's length, a step round it in that bone's median skin radius.
- **Generate**: grow the new body's skin the same way; each candidate takes the value of the nearest row with its bone
  and layer (none if that row is over 6 cells away), so thickness is in whole layers and every candidate asks. On the
  man it gives the garments back voxel for voxel.
- **Free parts** (the coat's skirt on the pelvis, its collar on the neck): carried in their bone's frame from the
  made-on skeleton to the new one, scaled across by the new girth over the old (forward-back and side to side apart:
  the hips at the hip joints for the skirt, the neck for the collar), the skirt also along its bone by the thigh's
  length, then moved so the anchor (the back of the body at the part's top) sits on the new body's skin there.
- **Stacking** (choice 6 A): shells in the order shirt, boots, trousers, coat (the trousers' cuff over the boots' top), each measured from the skin; a cell two claim
  goes to the outer; inside an outer garment's cover an inner one standing further out is cut; the free parts go over
  everything, and the skirt cuts shell cells on the hips and legs that would stand out through it.

## Piece files

FVX1 as `crates/cubarium/src/voxel/fine.rs` reads it: kind 1, voxel 1/256 m, 32 a world voxel, the five materials,
the skeleton's 23 bones with parents, cells (x, y, z in the skeleton's frame on the made-on body, material, tag,
bone). Tags: 0x00 a shell cell (bone: its skin voxel's), 0x20 + part a free part's cell (bone: the part's). Colours
are in `palette.json` (material name to `srgb`), as the buildings' files.
