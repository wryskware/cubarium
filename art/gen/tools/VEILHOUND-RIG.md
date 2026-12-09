# Veilhound rig

From the worktree root, give the tool the model directory and a run directory.
Set TMPDIR to an existing scratch directory. The model input stays read-only.

```sh
export TMPDIR=/build/scratch/veilhound-rig   # make it first
MODEL=/home/wrysk/wryskware/cubarium/art/gen/runs/veilhound-model-2026-12-07/mane-steps/model
RUN=/home/wrysk/wryskware/cubarium/art/gen/runs/veilhound-rig-2026-12-06
tool=art/gen/tools/veilhound_rig.py
timeout 270 uv run "$tool" "$MODEL" "$RUN"
for clip in sheet rest walk run graze asleep lie-down get-up upright rise settle display howl
do
  timeout 270 uv run "$tool" --preview "$clip" "$RUN" || break
done
timeout 270 uv run "$tool" --verify "$RUN"
```

The build writes one rig per age, `<age>/rig` and `veilhound-<age>-rigged.glb`, and report.json. The ages are
the mane steps young (mane 0), mane-033, mane-066 and old (mane 1). Young and old are required; a mane step is
built when the model folder holds `veilhound-<age>-standing` and `-upright` (`.glb` and `.bones.npz`). The
round-5 folder holds young and old only; `mane-steps/model` holds round 5's young and old files and the two
steps, built with round 5's `build.py` `Body(pose, mane, 0, 2)` (its `mane-033-*` and `mane-066-*` variants).
Every age past young finds its mane voxels against young's and rigs them as fringe, as old's.

The game loads nothing from `art/` (AGENTS.md). Install a picked rig into its tracked game folders, `assets/fine-rigs/veilhound/young`, `mane-033`, `mane-066` and `old` (`FineRig::veilhound()`), and commit them with the change. The copy takes each rig.json and the files it names:

```sh
for age in young mane-033 mane-066 old
do
  python3 -c 'import sys, pathlib; sys.path.insert(0, "art/gen/tools"); import org_rig; org_rig.install_frig(pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2]))' \
    "$RUN/$age/rig" "assets/fine-rigs/veilhound/$age"
done
``` The report gives each clip’s extrema across every frame, joint stretch, the GLB round trip, Blender imports and encoded stream checks. Previews require ffmpeg with libx264 and headless EGL. The sheet shows three instants per clip. Each 60 fps film plays three times.

Import either GLB into Blender with the scene at 60 fps. Edit the armature, paint weights and edit the named actions. Keep a single skinned mesh object and preserve its vertex colours, flat normals and the folded geometry at the lip seam. Mesh cleanup that dissolves degenerate faces removes the folded lining. Keep up to 64 deform bones. Export uncompressed binary glTF with Y Up, Skinning, Actions, active vertex colours and Custom Properties enabled.

```sh
timeout 270 uv run "$tool" --from-glb veilhound-edited.glb "$RUN/edited/rig"
```

The mesh custom property `veilhound_clips` stores loop flags and gait speeds keyed by action name. Update it when renaming a gait or changing its stride. New actions without metadata loop when their endpoint poses match. Import samples at 60 Hz and quantises the four strongest influences to bytes summing to 255.

Rest, walk, run, graze, asleep, upright, display and howl loop. Lie-down/get-up and rise/settle are reversible pairs of one-shots. All motion is placeholder. Compare the alternating-tripod walk, paired bound, ground feeding, right-flank sleep and four-paw upright against the owner's intended motion.

FRIG1 uses metres, +X forward and +Y up. The existing pose driver takes walk, graze and a frozen rest sample. Playing the other actions and choosing the age mesh belong to the engine integration.
