"""FINE-VOXEL trial bake (2026-10-23): today's frondgrazer and bloomcrown, voxelised finer.

    blender -b --factory-startup -P scripts/blender/bake_fine_models.py -- --fine-out DIR [--only NAME[,NAME]]

The same Blender sources and the same voxel rule as `bake_voxel_models.py` (its builders,
`voxelize` and `voxelize_animal`, imported, not copied), at a finer grid that divides the
world's 125 mm voxel by a power of two, so each model's level chain (made by downsampling
in `cubarium_gpu::fine`) lands exactly on today's 125 mm grid:

- **frondgrazer**: the adult (bin 4, 0.75 x 0.375 x 0.375 m) at 125 mm / 32 = 3.906 mm,
  96 voxels tall. Each cell keeps its rig bone (`voxelize_animal`'s `bones`), numbered as the
  committed `assets/voxel-models/125/frondgrazer.rig` numbers them, so today's clips move
  the fine model's parts.
- **bloomcrown**: the adult size step (built at the 125 mm bake's t, its height and radius),
  variant 0, foliage state `full`, at 125 mm / 16 = 7.8125 mm, about 124 voxels tall. The
  fruit is not baked: the renderer dresses it on the model as it does today
  (`cubarium::voxel::fruit`).

Both are built where the 125 mm bake builds them (the centre of cell (0, 0), x = y = 62.5
mm), so a fine cell (i, j, k) covers metres [i v, (i + 1) v] of the same frame: 125 mm cell
(dx, dy, dz) holds fine cells dx·r .. (dx + 1)·r - 1 on each axis, r = 125 mm / v.

Writes `DIR/<name>.fvx` (little-endian):

    b"FVX1", u8 kind (0 plant, 1 animal), f32 voxel_m, u16 per_world (r),
    u8 n_materials, n x (u8 len, bytes) the bake's palette names,
    u8 n_bones, n x (u8 len, bytes, u8 parent or 255),
    u32 n_cells, n x (i16 x, i16 y, i16 z, u8 material, u8 tag, u8 bone)

x right (Blender x), y up (Blender z), z away (Blender y), as `cells_of` maps them; tags as
the `.cvm`'s. And `DIR/<name>.json`: what was built (sizes, t, cell counts, seconds).

**Install.** The game loads nothing from art/ (AGENTS.md): it reads `bloomcrown.fvx` from the
tracked game folder `assets/fine-models` (`FineConfig::models_dir`). Bake into a run folder,
then copy the model the game reads and commit it with the change:

    cp DIR/bloomcrown.fvx assets/fine-models/

(the frondgrazer's `.fvx` is not read by the game, which draws the frondgrazer from its rig in
`assets/fine-rigs/frondgrazer`; the `.json` is the bake's record.)
"""

import json
import math
import os
import random
import struct
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import bake_voxel_models as B  # noqa: E402  (import-safe: main() is guarded)

A, L = B.A, B.L
REPO = B.REPO
OUT = B.arg("--fine-out")
ONLY = set(filter(None, (B.arg("--only") or "").split(",")))
SOURCE = os.path.join(REPO, "assets", "voxel-models", "source.json")
WORLD_VOX = 0.125
# The fine grid per model: 125 mm divided by this.
PER_WORLD = {"frondgrazer": 32, "bloomcrown": 16}


def rig_bones(path):
    """The bone names and parents of a committed CRG2/CRG3 rig, in its order."""
    with open(path, "rb") as fh:
        b = fh.read()
    assert b[:4] in (b"CRG2", b"CRG3"), path
    n, at = b[4], 5
    out = []
    for _ in range(n):
        ln = b[at]
        name = b[at + 1:at + 1 + ln].decode()
        parent = b[at + 1 + ln]
        at += 2 + ln
        out.append((name, None if parent == 255 else parent))
    return out


def write_fvx(path, kind, vox, per_world, cells, bones):
    b = bytearray(b"FVX1")
    b += struct.pack("<BfH", kind, vox, per_world)
    b += struct.pack("<B", len(B.PALETTE))
    for name in B.PALETTE:
        enc = name.encode()
        b += struct.pack("<B", len(enc)) + enc
    b += struct.pack("<B", len(bones))
    for name, parent in bones:
        enc = name.encode()
        b += struct.pack("<B", len(enc)) + enc + struct.pack("<B", 255 if parent is None else parent)
    b += struct.pack("<I", len(cells))
    for x, y, z, mat, tag, bone in cells:
        b += struct.pack("<hhhBBB", x, y, z, mat, tag, bone)
    with open(path, "wb") as fh:
        fh.write(b)
    return len(b)


def extent(cells):
    lo = [min(c[a] for c in cells) for a in range(3)]
    hi = [max(c[a] for c in cells) for a in range(3)]
    return lo, hi


def bake_frondgrazer(src):
    f = next(f for f in src["founders"] if f["name"] == "frondgrazer")
    per = PER_WORLD["frondgrazer"]
    vox = WORLD_VOX / per
    t0 = time.time()
    length, width, objs = B.build_founder_bin(f, B.BINS - 1, WORLD_VOX)
    bones = {}
    raw = B.voxelize_animal(objs, vox, 0, bones)
    names = rig_bones(os.path.join(REPO, "assets", "voxel-models", "125", "frondgrazer.rig"))
    index = {n: i for i, (n, _) in enumerate(names)}
    missing = sorted({bones[k] for k in raw if bones.get(k) not in index})
    cells = []
    for (i, j, k), mat in sorted(raw.items(), key=lambda kv: (kv[0][2], kv[0][1], kv[0][0])):
        tag = 0x30 if B.animal_role(mat) == "accent" else 0x00
        cells.append((i, k, j, B.PALETTE.index(mat), tag, index.get(bones.get((i, j, k)), 0)))
    size = write_fvx(os.path.join(OUT, "frondgrazer.fvx"), 1, vox, per, cells, names)
    lo, hi = extent(cells)
    per_bone = {n: sum(1 for c in cells if c[5] == i) for i, (n, _) in enumerate(names)}
    return {"name": "frondgrazer", "voxel_m": vox, "per_world": per, "length_m": length,
            "width_m": width, "cells": len(cells), "bytes": size, "lo": lo, "hi": hi,
            "cells_per_bone": per_bone, "bones_not_in_rig": missing,
            "seconds": round(time.time() - t0, 1)}


def bake_bloomcrown(src):
    name = "bloomcrown"
    sp = next(s for s in src["species"] if s["name"] == name)
    for st in sp["profile"]:
        st["wood_fraction_max"] = float(st["wood_fraction_max"])
    per = PER_WORLD[name]
    vox = WORLD_VOX / per
    t0 = time.time()
    roles = dict(B.PLANT_ROLE)
    roles.update(B.PLANT_ROLE_BY_SPECIES.get(name, {}))

    def role_of(mat):
        return roles.get(mat, "foliage")

    table = B.state_table(sp)
    state, _, spec = table[0]
    (kh, kr), t = B.size_steps(sp, WORLD_VOX)[-1]
    prof = sp["profile"]
    si = B.stage_index(prof, t)
    stage = prof[si]
    h = B.dimension(prof, sp["crown_height_m"], t)
    r = B.dimension(prof, sp["crown_radius_m"], t)
    objs = B.build_plant(name, h, r, si, stage, random.Random(f"{name}:0"), WORLD_VOX, spec)
    raw = B.voxelize(objs, vox, role_of)
    cells = []
    for (i, j, k), mat in sorted(raw.items(), key=lambda kv: (kv[0][2], kv[0][1], kv[0][0])):
        tag = B.plant_tag(role_of(mat), (k + 0.5) * vox, h, stage)
        cells.append((i, k, j, B.PALETTE.index(mat), tag, 0))
    size = write_fvx(os.path.join(OUT, f"{name}.fvx"), 0, vox, per, cells, [])
    lo, hi = extent(cells)
    return {"name": name, "voxel_m": vox, "per_world": per, "state": state, "variant": 0,
            "step_key": [kh, kr], "t": round(t, 4), "height_m": round(h, 4), "radius_m": round(r, 4),
            "stage": si, "cells": len(cells), "bytes": size, "lo": lo, "hi": hi,
            "seconds": round(time.time() - t0, 1)}


def main():
    assert OUT, "--fine-out DIR"
    os.makedirs(OUT, exist_ok=True)
    with open(SOURCE) as fh:
        src = json.load(fh, parse_constant=float)
    for name, fn in (("frondgrazer", bake_frondgrazer), ("bloomcrown", bake_bloomcrown)):
        if ONLY and name not in ONLY:
            continue
        meta = fn(src)
        with open(os.path.join(OUT, f"{name}.json"), "w") as fh:
            json.dump(meta, fh, indent=1)
            fh.write("\n")
        print(f"{name}: {meta['cells']} cells, {meta['bytes']} bytes, {meta['seconds']} s, "
              f"x {meta['lo'][0]}..{meta['hi'][0]} y {meta['lo'][1]}..{meta['hi'][1]} z {meta['lo'][2]}..{meta['hi'][2]}",
              flush=True)


if __name__ == "__main__":
    main()
