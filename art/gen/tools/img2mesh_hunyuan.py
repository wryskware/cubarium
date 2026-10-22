#!/usr/bin/env python3
"""Image to 3D mesh with Hunyuan3D (ComfyUI-native nodes), shape only.

Two steps, both mechanical:

  prep   Cut the figure out of its flat background and centre it on a white square, the
         input Hunyuan3D was trained on (object centred, ~15 % border, white behind).
         --sheet splits a three-view turnaround (front, side, back) and keeps one scale for
         all views, so multi-view conditioning sees a consistent figure.
         --base-top / --base-bottom handle a figure standing on a scenery base: from
         base-top down, only pixels connected to the figure above that row and outside the
         base's plant hues (Oklab a < 0 teal/green, b < -0.02 blue/violet) are kept, then
         opened by 3 px (drops thin soil/stem strands) and enclosed holes filled; from
         base-bottom down nothing is kept.
  run    Upload the prepared image(s), queue art/gen/workflows/hunyuan3d-v21-i2m.json
         (single image, Hunyuan3D 2.1) or hunyuan3d-v2mv-i2m.json (front/left/back/right,
         Hunyuan3D 2mv), wait for the GLB (bounded) and copy it to --out.

    img2mesh_hunyuan.py prep --image concept.png --out DIR/input.png [--base-top 850 --base-bottom 1006]
    img2mesh_hunyuan.py prep --sheet turnaround.png --out DIR/mv  (writes front.png side.png back.png)
    img2mesh_hunyuan.py run --image DIR/input.png --out DIR/mesh.glb [--seed 1] [--octree 256]
    img2mesh_hunyuan.py run --front F --left L --back B [--right R] --out DIR/mesh-mv.glb

The output mesh is untextured (ComfyUI's Hunyuan3D nodes do shape only); colour comes later
by projecting the views (voxel_from_mesh.py).
"""

from __future__ import annotations

import argparse
import json
import pathlib
import shutil
import sys
import time
import urllib.request

import numpy as np
from PIL import Image

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from voxel_from_views import background_mask, split_sheet, to_oklab  # noqa: E402

HOST = "http://127.0.0.1:8188"
WF = pathlib.Path(__file__).resolve().parents[1] / "workflows"
COMFY_OUT = pathlib.Path("/home/wrysk/ComfyUI-Shared/output")


# ---------------------------------------------------------------- prep


def components(mask: np.ndarray) -> np.ndarray:
    """8-connected labels (0 = background), pure numpy union-find over runs."""
    h, w = mask.shape
    lab = np.zeros((h, w), np.int32)
    parent = [0]

    def find(a):
        while parent[a] != a:
            parent[a] = parent[parent[a]]
            a = parent[a]
        return a

    for y in range(h):
        row = mask[y]
        xs = np.flatnonzero(row)
        if not len(xs):
            continue
        starts = np.r_[0, np.flatnonzero(np.diff(xs) > 1) + 1]
        ends = np.r_[starts[1:], len(xs)]
        for s, e in zip(starts, ends):
            x0, x1 = xs[s], xs[e - 1]
            parent.append(len(parent))
            me = len(parent) - 1
            lab[y, x0:x1 + 1] = me
            if y:
                above = lab[y - 1, max(x0 - 1, 0):min(x1 + 2, w)]
                for o in np.unique(above[above > 0]):
                    ra, rb = find(me), find(int(o))
                    if ra != rb:
                        parent[max(ra, rb)] = min(ra, rb)
    roots = np.array([find(i) for i in range(len(parent))], np.int32)
    return roots[lab]


def erode(m: np.ndarray, r: int) -> np.ndarray:
    out = m.copy()
    for _ in range(r):
        out = out & np.roll(out, 1, 0) & np.roll(out, -1, 0) & np.roll(out, 1, 1) & np.roll(out, -1, 1)
    return out


def dilate(m: np.ndarray, r: int) -> np.ndarray:
    out = m.copy()
    for _ in range(r):
        out = out | np.roll(out, 1, 0) | np.roll(out, -1, 0) | np.roll(out, 1, 1) | np.roll(out, -1, 1)
    return out


def figure_mask(rgb: np.ndarray, thresh: float, base_top: int | None, base_bottom: int | None) -> np.ndarray:
    m = background_mask(rgb, thresh)
    if base_top is not None:
        lab = to_oklab(rgb.reshape(-1, 3).astype(np.float64)).reshape(rgb.shape)
        plant = (lab[..., 1] < 0) | (lab[..., 2] < -0.02)
        low = m.copy()
        low[:base_top] = False
        low &= ~plant
        if base_bottom is not None:
            low[base_bottom:] = False
        reg = low[base_top:]
        reg = dilate(erode(reg, 3), 3)  # opening: drops thin strands of soil/stems
        holes = components(~reg)  # background pockets not touching the region's edge
        edge = np.unique(np.r_[holes[0], holes[-1], holes[:, 0], holes[:, -1]])
        reg |= (holes > 0) & ~np.isin(holes, edge)
        m = np.concatenate([m[:base_top], reg])
    lab = components(m)
    ids, counts = np.unique(lab[lab > 0], return_counts=True)
    main = ids[counts.argmax()]
    keep = lab == main
    # Small detached pieces (beads, a loose curl) stay when they sit well above the base.
    limit = (base_top - 60) if base_top is not None else m.shape[0]
    for i, c in zip(ids, counts):
        if i != main and c >= 200:
            ys = np.nonzero(lab == i)[0]
            if ys.max() < limit:
                keep |= lab == i
    return keep


def place(rgb: np.ndarray, mask: np.ndarray, size: int, scale: float, cy: float, cx: float) -> Image.Image:
    """White square, figure scaled by `scale` with (cy, cx) of the source at the centre."""
    src = np.where(mask[..., None], rgb, 255).astype(np.uint8)
    im = Image.fromarray(src)
    w, h = int(round(im.width * scale)), int(round(im.height * scale))
    im = im.resize((w, h), Image.LANCZOS)
    out = Image.new("RGB", (size, size), (255, 255, 255))
    out.paste(im, (int(round(size / 2 - cx * scale)), int(round(size / 2 - cy * scale))))
    return out


def placed_mask(mask: np.ndarray, size: int, scale: float, cy: float, cx: float) -> Image.Image:
    """The figure mask placed exactly as place() places the figure (white = figure)."""
    im = Image.fromarray((mask * 255).astype(np.uint8))
    im = im.resize((int(round(im.width * scale)), int(round(im.height * scale))), Image.LANCZOS)
    out = Image.new("L", (size, size), 0)
    out.paste(im, (int(round(size / 2 - cx * scale)), int(round(size / 2 - cy * scale))))
    return out


def prep(a):
    out = pathlib.Path(a.out)
    border = a.border
    if a.image:
        rgb = np.asarray(Image.open(a.image).convert("RGB"))
        m = figure_mask(rgb, a.bg_thresh, a.base_top, a.base_bottom)
        ys, xs = np.nonzero(m)
        ext = max(ys.max() - ys.min(), xs.max() - xs.min()) + 1
        s = a.size * (1 - 2 * border) / ext
        out.parent.mkdir(parents=True, exist_ok=True)
        place(rgb, m, a.size, s, (ys.min() + ys.max()) / 2, (xs.min() + xs.max()) / 2).save(out)
        Image.fromarray((m * 255).astype(np.uint8)).save(out.with_name(out.stem + "-mask.png"))
        placed_mask(m, a.size, s, (ys.min() + ys.max()) / 2, (xs.min() + xs.max()) / 2).save(
            out.with_name(out.stem + "-placed-mask.png"))
        print(f"{out}: figure {ys.max() - ys.min() + 1} px tall, scale {s:.3f}")
        return
    rgb = np.asarray(Image.open(a.sheet).convert("RGB"))
    mask = background_mask(rgb, a.bg_thresh)
    spans = split_sheet(mask)
    parts = []
    for (s0, e0), name in zip(spans, ("front", "side", "back")):
        r, mm = rgb[:, s0:e0], mask[:, s0:e0]
        lab = components(mm)
        ids, counts = np.unique(lab[lab > 0], return_counts=True)
        keep = np.isin(lab, ids[counts >= max(200, counts.max() * 0.002)])
        parts.append((name, r, keep))
    # One scale for all three: the tallest figure fills the square minus the border.
    tall = max(np.ptp(np.nonzero(k)[0]) + 1 for _, _, k in parts)
    s = a.size * (1 - 2 * border) / tall
    out.mkdir(parents=True, exist_ok=True)
    for name, r, k in parts:
        ys, xs = np.nonzero(k)
        # Centre horizontally on the lower legs (a held prop must not drag the centre).
        h = ys.max() - ys.min()
        legs = np.nonzero(k[ys.max() - h // 4:ys.max() + 1])[1]
        place(r, k, a.size, s, (ys.min() + ys.max()) / 2, legs.mean()).save(out / f"{name}.png")
        print(f"{out / (name + '.png')}: {h + 1} px tall, scale {s:.3f}")


# ---------------------------------------------------------------- run


def _upload(path: pathlib.Path) -> str:
    boundary = "----cubariummesh"
    body = (
        f"--{boundary}\r\nContent-Disposition: form-data; name=\"overwrite\"\r\n\r\ntrue\r\n"
        f"--{boundary}\r\nContent-Disposition: form-data; name=\"image\"; "
        f"filename=\"img2mesh-{path.parent.name}-{path.name}\"\r\nContent-Type: image/png\r\n\r\n"
    ).encode() + path.read_bytes() + f"\r\n--{boundary}--\r\n".encode()
    req = urllib.request.Request(HOST + "/upload/image", data=body,
                                 headers={"Content-Type": f"multipart/form-data; boundary={boundary}"})
    with urllib.request.urlopen(req, timeout=60) as r:
        return json.loads(r.read())["name"]


def run(a):
    if a.image:
        wf = json.loads((WF / "hunyuan3d-v21-i2m.json").read_text())
        wf["2"]["inputs"]["image"] = _upload(pathlib.Path(a.image))
    else:
        wf = json.loads((WF / "hunyuan3d-v2mv-i2m.json").read_text())
        for view, nid in (("front", "20"), ("left", "21"), ("back", "22"), ("right", "23")):
            p = getattr(a, view)
            if p:
                wf[nid]["inputs"]["image"] = _upload(pathlib.Path(p))
            else:  # drop the unused view: its LoadImage, its encode, its conditioning input
                enc = str(int(nid) + 10)
                del wf[nid], wf[enc]
                del wf["6"]["inputs"][view]
    for n in wf.values():
        if n["class_type"] == "KSampler":
            n["inputs"]["seed"] = a.seed
            if a.steps:
                n["inputs"]["steps"] = a.steps
            if a.cfg is not None:
                n["inputs"]["cfg"] = a.cfg
        elif n["class_type"] == "VAEDecodeHunyuan3D":
            n["inputs"]["octree_resolution"] = a.octree
        elif n["class_type"] == "SaveGLB":
            prefix = f"mesh/cubarium-img2mesh/{pathlib.Path(a.out).stem}"
            n["inputs"]["filename_prefix"] = prefix
    t0 = time.time()
    req = urllib.request.Request(HOST + "/prompt", data=json.dumps({"prompt": wf}).encode(),
                                 headers={"Content-Type": "application/json"})
    try:
        with urllib.request.urlopen(req, timeout=60) as r:
            pid = json.loads(r.read())["prompt_id"]
    except urllib.error.HTTPError as e:
        print(e.read().decode()[:4000], file=sys.stderr)
        raise
    while True:
        with urllib.request.urlopen(f"{HOST}/history/{pid}", timeout=60) as r:
            hist = json.loads(r.read()).get(pid)
        if hist and hist.get("status", {}).get("completed"):
            break
        if hist and hist.get("status", {}).get("status_str") == "error":
            print(json.dumps(hist["status"], indent=1)[:4000], file=sys.stderr)
            return 1
        if time.time() - t0 > a.timeout:
            print(f"timeout; prompt {pid} still queued/running", file=sys.stderr)
            return 2
        time.sleep(2)
    files = [f for node in hist["outputs"].values() for key in ("3d", "result", "meshes")
             for f in node.get(key, []) if isinstance(f, dict) and "filename" in f]
    if not files:
        print(json.dumps(hist["outputs"])[:2000], file=sys.stderr)
        return 1
    f = files[0]
    src = COMFY_OUT / f.get("subfolder", "") / f["filename"]
    out = pathlib.Path(a.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(src, out)
    print(f"{out} | seed={a.seed} | {time.time() - t0:.1f}s (queue + run)")
    return 0


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    p = sub.add_parser("prep")
    p.add_argument("--image")
    p.add_argument("--sheet")
    p.add_argument("--out", required=True)
    p.add_argument("--size", type=int, default=1024)
    p.add_argument("--border", type=float, default=0.15)
    p.add_argument("--bg-thresh", type=float, default=0.06)
    p.add_argument("--base-top", type=int)
    p.add_argument("--base-bottom", type=int)
    r = sub.add_parser("run")
    r.add_argument("--image")
    for v in ("front", "left", "back", "right"):
        r.add_argument(f"--{v}")
    r.add_argument("--out", required=True)
    r.add_argument("--seed", type=int, default=1)
    r.add_argument("--steps", type=int, default=0)
    r.add_argument("--cfg", type=float)
    r.add_argument("--octree", type=int, default=256)
    r.add_argument("--timeout", type=float, default=240.0)
    a = ap.parse_args()
    if a.cmd == "prep":
        prep(a)
        return 0
    return run(a)


if __name__ == "__main__":
    sys.exit(main())
