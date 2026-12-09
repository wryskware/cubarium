# Colonist bodies

The tool that makes the colonists' two base bodies (the man's and the woman's, BODY-ART round 4, accepted by
Wrysk 2026-12-08) and installs them as game rigs. `bodies-round-4.md` is round 4's record of what was judged.

```sh
# from the checkout root, as a labd job (about a minute); RUN is a scratch folder
lab quick --name colonist-body --threads 4 --mem-gb 6 -- \
  sh art/gen/tools/colonist-body/rebuild.sh /build/scratch/<label>/run
```

- `make.py <build> RUN`: sculpts the body (`lib/sculpt4.py` `BUILDS`, on `skeleton-<build>.json`), joins its head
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
- `install.py RUN [DEST]`: the last step. Each GLB becomes a FRIG1 folder in `assets/fine-rigs/colonist/<build>/`
  (`FineRig::colonist()` in `crates/cubarium-voxel/src/registry.rs`) with `skin.json`; commit them.
- `skin-palette.json`: the skin (SKIN-TONE option C, Wrysk's pick 2026-12-08): five tones as CIELAB and the
  variation rules (regional colour at the face, cheeks, nose, ears, hands, knuckles, elbows, knees, palms, soles
  and creases, and per-voxel jitter: `lib/paint.py`), and the undergarments' colour. `lib/skin.py` paints every
  tone, the head's skin by the same rules as the head part (its drawn shading kept as a ratio to its main skin
  colour), puts each skin voxel in a colour class (its colours in the five tones) and gives the mesh one key colour
  a class; `skin.json` holds each tone's colour of every key, and the game draws each colonist in one tone. The
  head's features (eyes, brows, mouth and lips) and hair, and the undergarments, keep their colours in every tone
  (`skin.json` `kept`; no key shares their palette bin). A tone change is this file and the
  tool again: data, no code. (The mesh's own colours are keys, near the drawn tone's but never shown in the game.)
- `skeleton.py`: how the two skeletons were made (it needs round 1's and round 3's workshop files).

The two skeletons have the same bones but not the same joints, so each body carries its own clips.
