# Veilhound voxel model (round 5)

The parametric build of the Veilhound's high-detail voxel model (7.8125 mm voxels, 62 bones): `build.py`
with `voxkit.py`, headless Blender renders through `run.sh`, fit and check tools beside them, and the
worker's `notes.md`. Round 5 is round 3's head on round 4's body; Wrysk's words on every round are in
`design/archive/direction-2026-12-08.md` (Art and models, the Veilhound bullet). The fur is unsolved and parked.

- Outputs of every round (models, bone side files, sheets, briefs): `art/gen/runs/veilhound-model-2026-12-07/`
  (untracked). Concept art rounds: `art/gen/runs/veilhound-art-2026-12-06/`.
- Model folder to engine rig and Blender glTF: `art/gen/tools/veilhound_rig.py` (`VEILHOUND-RIG.md`); the game
  reads `assets/fine-rigs/veilhound/young` and `old`.
- Run from a scratch copy under `/build/scratch/<label>/`, never in the repo; Blender only as `blender -b`.
