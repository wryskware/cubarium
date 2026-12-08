"""FINE-VOXEL trial bake (2026-10-23): today's frondgrazer and bloomcrown, voxelised finer.

    blender -b --factory-startup -P scripts/blender/bake_fine_models.py -- --fine-out DIR [--only NAME[,NAME]]
    blender -b --factory-startup -P scripts/blender/bake_fine_models.py -- --plants --fine-out DIR [--only NAME[,NAME]] [--step N]

FINE-PLANTS (2026-12-07): `--plants` bakes every size step x variant x foliage state of each
plant in `PLANTS` at 125 mm / 16, the coarse 125 mm bake's models made finer: the same
builders (`bake_voxel_models.build_plant`), the same steps (`size_steps` at 125 mm, each built
at its span's middle), the same variants and states and the same voxel rule (`voxelize_parts`,
`voxelize`'s rule walked part by part). A stripped crown's fallen voxels are the coarse
cells `fallen_cells` adds, each filled with fine voxels. Writes `DIR/<name>/s<step>-v<variant>-k<state>.fvx`
(the plant layout below, `kind` 0) and `DIR/<name>/s<step>.json` (what was built). `--step N`
bakes one step (so a batch runs a process a step).

FINE-PLANTS-7: the game loads nothing from `art/`. The last step installs the bake as the game's
files, `assets/voxel-models/fine/<name>.fvp` (`fine_pack.py`: one file a species, each model a
zstd frame of its own): a whole `--plants` bake (no `--step`) does it itself; a batch of
`--step` processes ends with `python3 scripts/blender/fine_pack.py DIR`. Commit the `.fvp` files
with the change that needs them.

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
# FINE-PLANTS: the plants `--plants` bakes, and their grid (125 mm divided by this).
PLANTS = ["bloomcrown", "umbrellafrond", "siphonreed", "glowcap", "lanternberry"]
PLANT_PER_WORLD = 16
STEP = B.arg("--step")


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


def voxelize_parts(objs, vox, role_of):
    """{(i, j, k): material}: `bake_voxel_models.voxelize`'s rule, walked part by part over each
    part's own box (a cell's centre within half a voxel of the part's box) instead of the
    whole plant's box: the same cells, the nearest part winning and the earliest on a tie (its
    strict `<` in build order), the accents the same. Far fewer nearest-point queries for a
    plant of thin parts spread wide (an umbrellafrond's shelves)."""
    parts, accents = [], []
    for ob in objs:
        mat = ob.active_material.name
        role = role_of(mat)
        if role is None:
            continue
        me = ob.data
        vs = [v.co.copy() for v in me.vertices]
        if not vs:
            continue
        bvh = B.BakeBVH(vs, me)
        lo = B.Vector(min(v[k] for v in vs) for k in range(3))
        hi = B.Vector(max(v[k] for v in vs) for k in range(3))
        (accents if role == "accent" else parts).append((bvh, lo, hi, mat))
    half = vox / 2
    best = {}
    for order, (bvh, plo, phi, mat) in enumerate(parts):
        # The cells whose centre (i + 0.5) v lies in [lo - half, hi + half] on each axis.
        rng = [range(math.ceil((plo[a] - half) / vox - 0.5), math.floor((phi[a] + half) / vox - 0.5) + 1)
               for a in range(3)]
        for i in rng[0]:
            for j in rng[1]:
                for k in rng[2]:
                    if k < 0:
                        continue
                    c = B.Vector(((i + 0.5) * vox, (j + 0.5) * vox, (k + 0.5) * vox))
                    if any(c[a] < plo[a] - half or c[a] > phi[a] + half for a in range(3)):
                        continue
                    loc, nor, _, dist = bvh.find_nearest(c)
                    if loc is None:
                        continue
                    d = -1.0 if (c - loc).dot(nor) < 0 else dist
                    if d > half:
                        continue
                    key = (i, j, k)
                    held = best.get(key)
                    if held is None or (d, order) < held[:2]:
                        best[key] = (d, order, mat)
    cells = {key: v[2] for key, v in best.items()}
    for bvh, plo, phi, mat in accents:
        inside = []
        for i in range(math.floor(plo[0] / vox), math.ceil(phi[0] / vox)):
            for j in range(math.floor(plo[1] / vox), math.ceil(phi[1] / vox)):
                for k in range(max(0, math.floor(plo[2] / vox)), math.ceil(phi[2] / vox)):
                    c = B.Vector(((i + 0.5) * vox, (j + 0.5) * vox, (k + 0.5) * vox))
                    loc, nor, _, _ = bvh.find_nearest(c)
                    if loc is not None and (c - loc).dot(nor) < 0:
                        inside.append((i, j, k))
        if not inside:
            mid = (plo + phi) / 2
            key = (math.floor(mid[0] / vox), math.floor(mid[1] / vox), math.floor(mid[2] / vox))
            if key[2] >= 0:
                inside.append(key)
        for key in inside:
            cells[key] = mat
    return cells


def fine_fallen(cells, spec, h, stage, per):
    """`bake_voxel_models.fallen_cells` at the fine grid: each fallen coarse ground cell (dx,
    dz) filled with fine voxels of the crown's material and fallen tag, a fine cell the plant
    already holds left as it is. `cells` as `write_fvx` takes them (x, y up, z)."""
    if not spec or not spec.get("fallen"):
        return cells
    crown = B.plant_tag("foliage", h, h, stage) & 0x0F
    taken = {(c[0], c[1], c[2]) for c in cells}
    out = list(cells)
    mat = B.PALETTE.index("p2")
    for ci, cj in spec["fallen"]:
        for x in range(ci * per, (ci + 1) * per):
            for y in range(per):
                for z in range(cj * per, (cj + 1) * per):
                    if (x, y, z) not in taken:
                        out.append((x, y, z, mat, 0x40 | crown, 0))
    return out


def bake_plant_fine(sp):
    """FINE-PLANTS: every step (or `--step`'s), variant and state of one plant; returns the
    steps' metadata."""
    name = sp["name"]
    assert not sp.get("lean"), f"{name}: a leaning bake (VAULT-SHAPE scratch) is not a plant here"
    for st in sp["profile"]:
        st["wood_fraction_max"] = float(st["wood_fraction_max"])
    per = PLANT_PER_WORLD
    vox = WORLD_VOX / per
    roles = dict(B.PLANT_ROLE)
    roles.update(B.PLANT_ROLE_BY_SPECIES.get(name, {}))
    if name == "lanternberry":
        # At 1/16 scale the purple corolla's painted seams resolve as their
        # usual magenta accent. The coarse bake keeps only the warm mouth.
        roles["magenta"] = B.PLANT_ROLE["magenta"]

    def role_of(mat):
        return roles.get(mat, "foliage")

    table = B.state_table(sp)
    out_dir = os.path.join(OUT, name)
    os.makedirs(out_dir, exist_ok=True)
    metas = []
    for n, ((kh, kr), t) in enumerate(B.size_steps(sp, WORLD_VOX)):
        if STEP is not None and n != int(STEP):
            continue
        t0 = time.time()
        prof = sp["profile"]
        si = B.stage_index(prof, t)
        stage = prof[si]
        h = B.dimension(prof, sp["crown_height_m"], t)
        r = B.dimension(prof, sp["crown_radius_m"], t)
        counts = []
        for v in range(B.VARIANTS):
            per_state = []
            for k, (_, _, spec) in enumerate(table):
                for key in ("shelf_fill", "shelves"):  # one per variant, as the coarse bake
                    if spec and isinstance(spec.get(key), list):
                        lst = spec[key]
                        spec = dict(spec, **{key: lst[v % len(lst)]})
                objs = B.build_plant(name, h, r, si, stage, random.Random(f"{name}:{v}"), WORLD_VOX, spec)
                raw = voxelize_parts(objs, vox, role_of)
                cells = []
                for (i, j, kk), mat in sorted(raw.items(), key=lambda kv: (kv[0][2], kv[0][1], kv[0][0])):
                    tag = B.plant_tag(role_of(mat), (kk + 0.5) * vox, h, stage)
                    cells.append((i, kk, j, B.PALETTE.index(mat), tag, 0))
                cells = fine_fallen(cells, spec if si else None, h, stage, per)
                write_fvx(os.path.join(out_dir, f"s{n:02}-v{v}-k{k}.fvx"), 0, vox, per, cells, [])
                per_state.append(len(cells))
            counts.append(per_state)
        meta = {"name": name, "step": n, "voxel_m": vox, "per_world": per, "step_key": [kh, kr],
                "height_m": kh * WORLD_VOX, "radius_m": kr * WORLD_VOX / 2, "stage": si,
                "built_at": {"t": round(t, 4), "height_m": round(h, 4), "radius_m": round(r, 4)},
                "states": [[nm, st] for nm, st, _ in table], "cells": counts,
                "seconds": round(time.time() - t0, 1)}
        with open(os.path.join(out_dir, f"s{n:02}.json"), "w") as fh:
            json.dump(meta, fh, indent=1)
            fh.write("\n")
        print(f"{name} step {n}: {counts} cells, {meta['seconds']} s", flush=True)
        metas.append(meta)
    return metas


def main():
    assert OUT, "--fine-out DIR"
    os.makedirs(OUT, exist_ok=True)
    with open(SOURCE) as fh:
        src = json.load(fh, parse_constant=float)
    if "--plants" in B.ARGS:
        for name in PLANTS:
            if ONLY and name not in ONLY:
                continue
            bake_plant_fine(next(s for s in src["species"] if s["name"] == name))
        if STEP is None:
            import fine_pack  # noqa: E402  (beside this script)

            fine_pack.install(OUT)
        return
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
