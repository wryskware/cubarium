# Colonist bodies

The tool that makes the colonists' two base bodies (the man's and the woman's, BODY-ART round 4, accepted by
Wrysk 2026-12-08) and installs them, dressed, as game rigs: each build's rig is its body wearing the cartographer's
shirt, trousers, coat and boots (the boots: BOOTS, Wrysk's pick 2026-12-09, card 20261209-jzg24 C), fitted to it by the colonist-fit tool (DRESS-INSTALL, Wrysk's go 2026-12-09, card
20261209-jzg24). `bodies-round-4.md` is round 4's record of what was judged.

```sh
# from the checkout root, as two labd jobs (about a minute each); RUN is a scratch folder
lab quick --name colonist-body --threads 4 --mem-gb 6 -- \
  sh art/gen/tools/colonist-body/rebuild.sh /build/scratch/<label>/run bodies
lab quick --name colonist-dress --threads 4 --mem-gb 10 -- \
  sh art/gen/tools/colonist-body/rebuild.sh /build/scratch/<label>/run dress
```

- `make.py <build> RUN`: (rebuild.sh's `bodies`, into RUN/bodies) sculpts the body (`lib/sculpt4.py` `BUILDS`, on `skeleton-<build>.json`), joins its head
  and hair into it (`lib/heads.py`), writes `RUN/colonist-body-<build>.glb` (skinned, rest and walk, one primitive
  a colour) and `.bones.npz`, and verifies them (`lib/verify.py`: every face, the weights, the head wholly the head
  bone's, the walk's feet planted at 1.000 m/s).
- `heads/`: the heads and hair the bodies were accepted with (round 4's sheet), as voxels: the man's short-haired
  stand-in head and its hair, the woman's drawn botanist head and its hair. `heads/import.py` made them once from
  their scratch GLBs (BODY-ART round 2, COLONIST-HEAD); its docstring says how each colour got its role. One joined
  model a colonist (design/colonist-pieces-plan-2026-12-07.md, section 8): `lib/heads.py` puts each build's pieces
  in as the sheet placed them (the woman's unmoved; the man's at its height and 2 cells to his right), every cell
  the head bone's and every vertex of it weighted wholly to that bone, so a colonist stands 1.00 m to the crown.
  Hair covers the head and the head the body where they meet. Every man wears the stand-in head, every woman the
  botanist head, until there are more.
- rebuild.sh's `dress`: the colonist-fit tool's `game` stage (its README) dresses both bodies, `RUN/glb/<build>-gen.glb`,
  and checks that the hands clear the clothes at rest and through the walk.
- `install.py RUN [DEST]`: the last step. Each dressed GLB becomes a FRIG1 folder in `assets/fine-rigs/colonist/<build>/`
  (`FineRig::colonist()` in `crates/cubarium-voxel/src/registry.rs`) with `skin.json`; commit them. It checks that the
  dressed rig's skeleton and clips are the bare body's (which make.py verified), that every mesh colour is a skin key or
  kept, and that every garment colour shows; skin.json lists only the keys and kept colours the mesh shows.
- The rest pose hangs each build's arms out by `lib/rig.py` `HANG` (the man's less than the woman's, whose hips and
  skirt are wider), just far enough that the hands clear the coat; the hands keep the shape they were sculpted with.
- `skin-palette.json`: the skin (SKIN-TONE option C, Wrysk's pick 2026-12-08): five tones as CIELAB and the
  variation rules (regional colour at the face, cheeks, nose, ears, hands, knuckles, elbows, knees, palms, soles
  and creases, and per-voxel jitter: `lib/paint.py`), and the undergarments' colour. `lib/skin.py` paints every
  tone, the head's skin by the same rules as the head part (its drawn shading kept as a ratio to its main skin
  colour), puts each skin voxel in a colour class (its colours in the five tones) and gives the mesh one key colour
  a class; `skin.json` holds each tone's colour of every key, and the game draws each colonist in one tone. The
  head's features (eyes, brows, mouth and lips) and hair, the undergarments, and the clothes (`clothes`, which must be
  the colonist-fit tool's palette) keep their colours in every tone (`skin.json` `kept`; no key shares their palette
  bin, which `lib/verify.py` checks). A tone change is this file and the
  tool again: data, no code. (The mesh's own colours are keys, near the drawn tone's but never shown in the game.)
- `skeleton.py`: how the two skeletons were made (it needs round 1's and round 3's workshop files).

The two skeletons have the same bones but not the same joints, so each body carries its own clips.
