#!/usr/bin/env python3
"""ORG-FINE: an organism's fine static model candidates by the frondgrazer's route, stage 1.

From an accepted artbook illustration, the local image-to-mesh model (TRELLIS.2 through the
local ComfyUI) makes a mesh at three seeds; each seed is voxelised fine, coloured from the
art's own pixels, sized to today's animal, cleaned of specks and written as a static `.fvx`
(the fine path's FVX1, whose level chain the engine makes by downsampling) and a `.glb`.
Every step is mechanical: no seed is picked, ranked or repaired here; the look is Wrysk's.

    org_fine.py NAME STAGE [STAGE ...] [--seed A|B|C] [--art PNG] [--run DIR]

NAME is the organism's model name (`assets/voxel-models/125/NAME.cvm`). The stages, in order:

  prep    the art's own alpha (>= 128) as the figure mask, placed on a white square as
          `img2mesh_hunyuan.py prep` places a figure (15 % border): RUN/NAME/src/
  mesh    one TRELLIS.2 mesh for one seed (--seed, required: one generation a call, about
          80 s on the RTX 5090, never two at once): RUN/NAME/mesh/NAME-seedX-trellis2.glb
  vox     voxelise every seed present (or --seed) at the fine voxel: RUN/NAME/vox/
  model   every seed's fine model: axes, today's size, feet on the ground, specks removed,
          colours from the art's pixels; RUN/NAME/models/NAME-seedX.fvx, .glb, .json, and
          today's coarse model as NAME-today.fvx with the app's coat colours
  all     prep, vox and model (not mesh: run `mesh --seed A`, `B`, `C` first, one at a time)

The seeds: A is the workflow template's own (56/42/42/43), B is 1, C is 2, as the frondgrazer's
three were. `org_fine_sheets.py` then draws them (the engine's fine pass, headless).

Run from anywhere; RUN defaults to the main checkout's art/gen/runs/org-fine-2026-11-27.
"""
from __future__ import annotations

import argparse
import json
import pathlib
import subprocess
import sys

import numpy as np
from PIL import Image

TOOLS = pathlib.Path(__file__).resolve().parent
REPO = TOOLS.parents[2]
sys.path.insert(0, str(TOOLS))

RUN = pathlib.Path("/home/wrysk/wryskware/cubarium/art/gen/runs/org-fine-2026-11-27")
ARTBOOK = pathlib.Path("/home/wrysk/wryskware/cubarium/art/gen/artbook/clean")
SEEDS = {"A": None, "B": 1, "C": 2}
WORLD_MM = 125.0
MAX_DIM = 256  # cubarium_gpu::fine::MAX_DIM: a level's box is at most this many voxels an axis

# Per organism: the accepted art (in ARTBOOK), and which way the art's figure faces in the
# picture, which is all the mesh model is told about the front (see `model`).
ORGANISMS = {
    "capgnawer": {"art": "capgnawer-rose-bark.png"},
    "littershredder": {"art": "littershredder.png"},
    "frondgrazer": {"art": "frondgrazer.png"},
}


def paths(a):
    d = a.run / a.name
    return {k: d / k for k in ("src", "mesh", "vox", "models")}


def art_of(a):
    if a.art:
        return pathlib.Path(a.art)
    return ARTBOOK / ORGANISMS[a.name]["art"]


def prep(a):
    from img2mesh_hunyuan import place, placed_mask
    p = paths(a)
    p["src"].mkdir(parents=True, exist_ok=True)
    art = np.asarray(Image.open(art_of(a)).convert("RGBA"))
    m = art[..., 3] >= 128
    ys, xs = np.nonzero(m)
    ext = max(np.ptp(ys), np.ptp(xs)) + 1
    s = 1024 * (1 - 2 * 0.15) / ext
    cy, cx = (ys.min() + ys.max()) / 2, (xs.min() + xs.max()) / 2
    place(art[..., :3], m, 1024, s, cy, cx).save(p["src"] / f"{a.name}-input.png")
    Image.fromarray((m * 255).astype(np.uint8)).save(p["src"] / f"{a.name}-input-mask.png")
    placed_mask(m, 1024, s, cy, cx).save(p["src"] / f"{a.name}-input-placed-mask.png")
    info = {"art": str(art_of(a)), "scale": round(float(s), 4), "centre_xy": [float(cx), float(cy)],
            "figure_px": [int(np.ptp(xs) + 1), int(np.ptp(ys) + 1)]}
    (p["src"] / "prep.json").write_text(json.dumps(info, indent=1) + "\n")
    print("prep", a.name, info)


def mesh(a):
    if a.seed is None:
        raise SystemExit("mesh: name one seed (--seed A, B or C); one generation a call")
    import urllib.request
    with urllib.request.urlopen("http://127.0.0.1:8188/queue", timeout=10) as r:
        q = json.loads(r.read())
    if q["queue_running"] or q["queue_pending"]:
        raise SystemExit("mesh: ComfyUI's queue is not empty; never two generations at once")
    p = paths(a)
    p["mesh"].mkdir(parents=True, exist_ok=True)
    out = p["mesh"] / f"{a.name}-seed{a.seed}-trellis2.glb"
    cmd = [sys.executable, str(TOOLS / "img2mesh_trellis2.py"), "--image", str(p["src"] / f"{a.name}-input.png"),
           "--out", str(out), "--timeout", "265"]
    if SEEDS[a.seed] is not None:
        cmd += ["--seed", str(SEEDS[a.seed])]
    r = subprocess.run(cmd, capture_output=True, text=True)
    line = (r.stdout + r.stderr).strip()
    with open(a.run / "run-meshes.log", "a") as f:
        f.write(line + "\n")
    print(line)
    if r.returncode:
        raise SystemExit(r.returncode)


def collect(a):
    """A generation that outran `mesh`'s wait (a cold model load took 290 s once) still finishes
    in ComfyUI: copy its newest output for this seed instead of generating again."""
    from img2mesh_hunyuan import COMFY_OUT
    import shutil
    if a.seed is None:
        raise SystemExit("collect: name the seed (--seed A, B or C)")
    stem = f"{a.name}-seed{a.seed}-trellis2"
    found = sorted((COMFY_OUT / "mesh/cubarium-trellis2").glob(stem + "_*.glb"), key=lambda f: f.stat().st_mtime)
    if not found:
        raise SystemExit(f"collect: ComfyUI has written no {stem}_*.glb")
    out = paths(a)["mesh"] / f"{stem}.glb"
    shutil.copy2(found[-1], out)
    line = f"{out} | collected from {found[-1]} after the wait ran out"
    with open(a.run / "run-meshes.log", "a") as f:
        f.write(line + "\n")
    print(line)


STAGES = {"prep": prep, "mesh": mesh, "collect": collect}


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("name")
    ap.add_argument("stages", nargs="+")
    ap.add_argument("--seed", choices=sorted(SEEDS))
    ap.add_argument("--art")
    ap.add_argument("--run", type=pathlib.Path, default=RUN)
    a = ap.parse_args()
    if a.name not in ORGANISMS and not a.art:
        raise SystemExit(f"{a.name}: not in ORGANISMS; name its art with --art")
    a.run.mkdir(parents=True, exist_ok=True)
    stages = []
    for s in a.stages:
        stages += ["prep", "vox", "model"] if s == "all" else [s]
    for s in stages:
        STAGES[s](a)


if __name__ == "__main__":
    main()
