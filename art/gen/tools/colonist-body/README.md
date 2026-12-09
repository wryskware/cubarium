# Colonist bodies

The tool that makes the colonists' two base bodies (the man's and the woman's, BODY-ART round 4, accepted by
Wrysk 2026-12-08) and installs them as game rigs. `bodies-round-4.md` is round 4's record of what was judged.

```sh
# from the checkout root, as a labd job (about a minute); RUN is a scratch folder
lab quick --name colonist-body --threads 4 --mem-gb 6 -- \
  sh art/gen/tools/colonist-body/rebuild.sh /build/scratch/<label>/run
```

- `make.py <build> RUN`: sculpts the body (`lib/sculpt4.py` `BUILDS`, on `skeleton-<build>.json`), writes
  `RUN/colonist-body-<build>.glb` (skinned, rest and walk, the skin tones as material variants) and `.bones.npz`,
  and verifies them (`lib/verify.py`: every face, the weights, the walk's feet planted at 1.000 m/s).
- `install.py RUN [DEST]`: the last step. Each GLB becomes a FRIG1 folder in `assets/fine-rigs/colonist/<build>/`
  (`FineRig::colonist()` in `crates/cubarium-voxel/src/registry.rs`) with `skin.json`; commit them.
- `skin-palette.json`: the skin tones and the undergarments' colour. The mesh is painted in the `drawn` tone; the
  game draws each colonist in one of `tones` (by `skin.json`), so a tone change needs no code change: edit this
  and run `install.py` again, or edit the installed `skin.json` files.
- `skeleton.py`: how the two skeletons were made (it needs round 1's and round 3's workshop files).

The bodies end at the neck: heads and hair are separate pieces (design/colonist-pieces-plan-2026-12-07.md).
The two skeletons have the same bones but not the same joints, so each body carries its own clips.
