#!/usr/bin/env python3
"""ORG-RIG: show an organism's rig (`org_rig.py`'s folder) moving: one film a clip, today's
coarse model above the fine rigged one in each reading, and a sheet of stills. Nothing here
picks a reading.

    org_rig_sheets.py NAME [cpu] [spec] [capture] [sheet] [--rig DIR] [--out DIR]

  cpu      no GPU: the rest pose from four sides with the skeleton drawn over it, and every
           clip's worst frame for voxels pulling apart (report.json), from the FRIG1 mesh skinned
           here as the fine pass skins (linear blend): OUT/work/
  spec     OUT/work/spec.json and the films' header bands for `org_rig_capture`
  capture  the engine draws the films and the worst-frame stills headless on the RTX 5090 (the
           render core's fine pass, bending voxels, the engine's own sun; never a window)
  sheet    OUT/NAME-rig-sheet.png

With no stage named, all four run in that order. Build the example first:
    cargo build --release -p cubarium --example org_rig_capture

The films (x264 yuv444p crf 12, 60 fps, real time). OUT/NAME-<clip>.mp4: three rows at one
scale and one camera (from the front left, yaw 235, pitch 20): TODAY (the coarse model with
today's clip; today has no walk clip, so it slides), then the fine rig's reading A and reading B.
OUT/NAME-<clip>-A-B-close.mp4: the two readings side by side, close, from the front left and
(below) from the left side.
In a walk film each body travels at its clip's own ground speed and the camera follows, so a
planted foot stays on its patch of ground. The films are close enough that the finest level is
drawn; the sheet's worst frames are drawn from the distance where the animal is a quarter of a
1080-row frame wide, at the app's two detail settings (`render.fine`: normal 4 px and fine 2 px
a voxel at 1080 rows).
"""
from __future__ import annotations

import argparse
import json
import math
import os
import pathlib
import subprocess
import sys

import numpy as np
from PIL import Image, ImageDraw, ImageFont

TOOLS = pathlib.Path(__file__).resolve().parent
REPO = TOOLS.parents[2]
MAIN = pathlib.Path("/home/wrysk/wryskware/cubarium")
FONT = "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf"
HOLD = pathlib.Path("/home/wrysk/.claude/jobs/56b379dc/tmp/GPU-BENCH-HOLD")
BG, INK, BAND = (16, 14, 30), (240, 238, 250), (26, 22, 46)
VERTEX = np.dtype([("p", "<f4", 3), ("c", "u1", 4), ("j", "u1", 4), ("w", "u1", 4), ("pad", "u1", 8)])
WORLD_M = 0.125
NORMAL_PX, FINE_PX = 4.0, 2.0  # render.fine.normal_px / fine_px, at 1080 rows
FOV = 14.0  # a long lens: the near end of a body is not drawn much larger than the far end


def font(n):
    return ImageFont.truetype(FONT, n)


def load(dirp):
    doc = json.loads((dirp / "rig.json").read_text())
    m = doc["meshes"][0]
    raw = (dirp / m["file"]).read_bytes()
    v = np.frombuffer(raw, VERTEX, m["vertices"])
    clips = {}
    for c in doc["clips"]:
        M = np.fromfile(dirp / c["file"], "<f4").reshape(c["frames"], len(doc["bones"]), 4, 4).transpose(0, 1, 3, 2)
        clips[c["name"]] = (c, M.astype(np.float64))
    return doc, v, clips


def skin(v, M):
    """Linear blend skinning of the mesh's vertices by one frame's matrices (bones, 4, 4)."""
    hom = np.c_[v["p"].astype(np.float64), np.ones(len(v))]
    out = np.zeros((len(v), 3))
    for k in range(4):
        w = v["w"][:, k].astype(np.float64) / 255
        out += w[:, None] * np.einsum("nij,nj->ni", M[v["j"][:, k]][:, :3, :], hom)
    return out


VIEWS = {  # name: (picture right, picture up, toward the viewer), model axes (+x head, +y up)
    "left side": ((-1, 0, 0), (0, 1, 0), (0, 0, 1)),
    "from above": ((-1, 0, 0), (0, 0, -1), (0, 1, 0)),
    "front": ((0, 0, 1), (0, 1, 0), (1, 0, 0)),
    "rear": ((0, 0, -1), (0, 1, 0), (-1, 0, 0)),
    "from below": ((-1, 0, 0), (0, 0, 1), (0, -1, 0)),
    "front left": ((-0.6, 0, 0.8), (0, 1, 0), (0.8, 0, 0.6)),
}


def draw(pos, rgb, view, px_m, size, centre, dot):
    """Orthographic splat of coloured points (nearest wins): an RGB image and the projector."""
    r, u, d = (np.asarray(a, float) for a in VIEWS[view])
    x = np.rint(size[0] / 2 + (pos - centre) @ r * px_m).astype(int)
    y = np.rint(size[1] / 2 - (pos - centre) @ u * px_m).astype(int)
    depth = pos @ d
    order = np.argsort(depth)
    shade = 0.72 + 0.28 * (depth - depth.min()) / max(np.ptp(depth), 1e-9)
    col = (rgb.astype(float) * shade[:, None]).astype(np.uint8)
    img = np.zeros((size[1], size[0], 3), np.uint8)
    img[:] = (52, 44, 92)
    x, y, col = x[order], y[order], col[order]
    for dy in range(dot):
        for dx in range(dot):
            xx, yy = x + dx - dot // 2, y + dy - dot // 2
            ok = (xx >= 0) & (xx < size[0]) & (yy >= 0) & (yy < size[1])
            img[yy[ok], xx[ok]] = col[ok]
    proj = lambda p: (size[0] / 2 + (np.asarray(p) - centre) @ r * px_m, size[1] / 2 - (np.asarray(p) - centre) @ u * px_m)
    return Image.fromarray(img), proj


def skeleton_over(im, proj, doc):
    d = ImageDraw.Draw(im)
    for b in doc["bones"]:
        n = b["name"]
        col = (255, 255, 255) if n.startswith(("plate", "plough", "tail", "root")) else (70, 230, 255) if n.startswith("leg") else (255, 70, 230)
        a, c = proj(b["head"]), proj(b["tail"])
        d.line([a, c], fill=(0, 0, 0), width=5)
        d.line([a, c], fill=col, width=3)
        d.ellipse([a[0] - 4, a[1] - 4, a[0] + 4, a[1] + 4], fill=col, outline=(0, 0, 0))
    return im


def labelled(im, label, band=44, size=24):
    out = Image.new("RGB", (im.width, im.height + band), BAND)
    ImageDraw.Draw(out).text((12, (band - size) // 2 - 2), label, font=font(size), fill=INK)
    out.paste(im, (0, band))
    return out


def readings(rigdoc):
    """{clip: [reading names]} for the clips written twice."""
    out = {}
    for c in rigdoc["clips"]:
        if "." in c["name"] and "same_as" not in c:
            out.setdefault(c["name"].rsplit(".", 1)[0], []).append(c["name"])
    return out


def cpu(a):
    work = a.out / "work"
    work.mkdir(parents=True, exist_ok=True)
    doc, v, clips = load(a.rig / "rig")
    rep = json.loads((a.rig / "report.json").read_text())
    lo, hi = v["p"].min(0), v["p"].max(0)
    centre = (lo + hi) / 2
    px_m = 1500 / (hi[0] - lo[0])  # the body 1500 px long
    rgb = v["c"][:, :3]
    rest = v["p"].astype(np.float64)
    dot = int(math.ceil(px_m * rep["voxel_m"])) + 1
    for name in ("left side", "from above", "front", "rear", "from below"):
        wide = name in ("left side", "from above", "from below")
        size = (1700, 760) if wide else (760, 760)
        im, proj = draw(rest, rgb, name, px_m, size, centre, dot)
        skeleton_over(im, proj, doc).save(work / f"rest-{name.replace(' ', '-')}.png")
    for cname, (c, M) in clips.items():
        if cname not in rep["clips"]:
            continue
        f = rep["clips"][cname]["voxels_pulled_apart"]["worst_frame"]
        for name in ("left side", "front left", "from below"):
            im, _ = draw(skin(v, M[f]), rgb, name, px_m, (1700, 760), centre, dot)
            im.save(work / f"cpu-{cname}-f{f:02d}-{name.replace(' ', '-')}.png")
    print("cpu views in", work)


def spec(a):
    work = a.out / "work"
    work.mkdir(parents=True, exist_ok=True)
    doc = json.loads((a.rig / "rig" / "rig.json").read_text())
    today = json.loads((a.rig / "today" / "rig.json").read_text())
    rep = json.loads((a.rig / "report.json").read_text())
    unit = rep["voxel_m"]
    # each body's middle from its anchor, world voxels (x, y, z)
    box = lambda d: (np.array(d, float) / WORLD_M)
    m = json.loads((a.rig / "rig" / "rig.json").read_text())
    _, v, _ = load(a.rig / "rig")
    fine_mid = ((v["p"].min(0) + v["p"].max(0)) / 2 / WORLD_M).tolist()
    tb = np.array(today["box_voxels"], float)
    today_mid = ((tb[0] + tb[1]) / 2).tolist()
    # the camera's aim: a little under the body's middle (the engine's frame looks down on it)
    fine_mid[1] = today_mid[1] = float(v["p"][:, 1].max()) / WORLD_M * a.aim
    side_mid = [fine_mid[0], float(v["p"][:, 1].max()) / WORLD_M * 0.45, fine_mid[2]]
    rigs = [{"name": "today", "dir": str(a.rig / "today"), "per_world": 1, "levels": 1},
            {"name": "fine", "dir": str(a.rig / "rig"), "per_world": doc["per_world"], "levels": doc["levels"]}]
    cam = {"yaw": 235.0, "pitch": 20.0, "fov": FOV, "across": 10.0}  # wide enough for today's 4 x 3 cells
    W, PH, BH = 1920, 592, 64
    films, stills = [], []
    today_clips = {c["name"] for c in today["clips"]}
    speed = {c["name"]: c.get("speed_mps", 0.0) for c in doc["clips"]}
    for base, names in readings(doc).items():
        seconds = 6.0
        rows = [("today", base if base in today_clips else None,
                 f"TODAY: the coarse model, 125 mm voxels" + ("" if base in today_clips else f" (today has no {base} clip: it slides)"))]
        for n in names:
            c = next(c for c in doc["clips"] if c["name"] == n)
            rows.append(("fine", n, f"FINE RIG, {base.upper()} reading {n.rsplit('.', 1)[1].upper()}: {unit * 1000:.2f} mm voxels, {len(doc['bones'])} bones"))
        bg = Image.new("RGB", (W, len(rows) * (PH + BH)), BG)
        d = ImageDraw.Draw(bg)
        panels = []
        for i, (rig, clip, label) in enumerate(rows):
            y = i * (PH + BH)
            d.rectangle([0, y, W, y + BH], fill=BAND)
            d.text((24, y + 12), label, font=font(34), fill=INK)
            p = {"rig": rig, "at": [0, y + BH], "size": [W, PH], "speed_mps": speed.get(names[0], 0.0), "focus": today_mid if rig == "today" else fine_mid, **cam}
            if clip:
                p["clip"] = clip
            panels.append(p)
        bgp = work / f"{base}-bands.png"
        bg.save(bgp)
        films.append({"name": f"{a.name}-{base}.mp4", "seconds": seconds, "fps": 60, "size": [W, bg.height], "background": str(bgp), "target_px": FINE_PX * PH / 1080, "panels": panels})
        # the readings alone, close: from the front left above, the left side below
        CW, CH = 960, 508
        bg = Image.new("RGB", (CW * len(names), BH + 2 * CH), BG)
        d = ImageDraw.Draw(bg)
        d.rectangle([0, 0, bg.width, BH], fill=BAND)
        panels = []
        for i, n in enumerate(names):
            d.text((i * CW + 24, 12), f"{base.upper()} reading {n.rsplit('.', 1)[1].upper()}", font=font(34), fill=INK)
            for row, (yaw, pitch, across) in enumerate(((235.0, 20.0, 3.6), (180.0, 8.0, 3.9))):
                panels.append({"rig": "fine", "clip": n, "at": [i * CW, BH + row * CH], "size": [CW, CH], "speed_mps": speed.get(n, 0.0),
                               "focus": fine_mid if row == 0 else side_mid, "yaw": yaw, "pitch": pitch, "fov": FOV, "across": across})
        bgp = work / f"{base}-close-bands.png"
        bg.save(bgp)
        films.append({"name": f"{a.name}-{base}-A-B-close.mp4", "seconds": seconds, "fps": 60, "size": [bg.width, bg.height], "background": str(bgp),
                      "target_px": 1.0, "panels": panels})
        for n in names:
            f = rep["clips"][n]["voxels_pulled_apart"]["worst_frame"]
            for setting, px in (("normal", NORMAL_PX), ("fine", FINE_PX)):
                stills.append({"name": f"work/worst-{n}-{setting}.png", "rig": "fine", "clip": n, "t": f / 60.0, "size": [1920, 1080], "target_px": px,
                               "focus": fine_mid, "yaw": 235.0, "pitch": 20.0, "fov": FOV, "across": 12.0})
            stills.append({"name": f"work/worst-{n}-close.png", "rig": "fine", "clip": n, "t": f / 60.0, "size": [1920, 1080], "target_px": 1.0,
                           "focus": fine_mid, "yaw": 235.0, "pitch": 20.0, "fov": FOV, "across": 4.0})
    for setting, px in (("normal", NORMAL_PX), ("fine", FINE_PX)):
        stills.append({"name": f"work/rest-{setting}.png", "rig": "fine", "size": [1920, 1080], "target_px": px, "focus": fine_mid, "yaw": 235.0, "pitch": 20.0, "fov": FOV, "across": 12.0})
    (work / "spec.json").write_text(json.dumps({"world": [64, 16, 64], "rigs": rigs, "films": films, "stills": stills}, indent=1) + "\n")
    print("spec:", work / "spec.json", f"({len(films)} films, {len(stills)} stills)")


def capture(a):
    if HOLD.exists():
        raise SystemExit("HOLD: the RTX 5090 is being timed; not drawing now")
    exe = REPO / "target/release/examples/org_rig_capture"
    env = dict(os.environ, MESA_VK_DEVICE_SELECT="10de:2b85!")
    work = a.out / "work"
    sp = json.loads((work / "spec.json").read_text())
    if a.only:
        sp["films"] = [f for f in sp["films"] if a.only in f["name"]]
        sp["stills"] = [s for s in sp["stills"] if a.only in s["name"]]
        (work / "spec-only.json").write_text(json.dumps(sp))
    subprocess.run([str(exe), str(work / ("spec-only.json" if a.only else "spec.json")), str(a.out)], check=True, env=env, cwd=REPO)


def sheet(a):
    work = a.out / "work"
    doc = json.loads((a.rig / "rig" / "rig.json").read_text())
    rep = json.loads((a.rig / "report.json").read_text())
    rows = []
    rest = [labelled(Image.open(work / f"rest-{n}.png"), f"REST POSE, {n.upper()}: the skeleton ({len(doc['bones'])} bones; plates white, legs cyan, feelers and palps magenta)" if i == 0 else f"REST POSE, {n.upper()}")
            for i, n in enumerate(("left-side", "from-above"))]
    rows.append(rest)
    rows.append([labelled(Image.open(work / f"rest-{n}.png"), f"REST POSE, {n.upper()}") for n in ("front", "rear")]
                + [labelled(Image.open(work / "rest-from-below.png"), "REST POSE, FROM BELOW")])
    crop = lambda p: Image.open(p).convert("RGB").crop((640, 360, 1280, 720)).resize((1280, 720), Image.NEAREST)  # true pixels, doubled
    for base, names in readings(doc).items():
        for n in names:
            t = rep["clips"][n]["voxels_pulled_apart"]
            f = t["worst_frame"]
            tag = f"{base.upper()} {n.rsplit('.', 1)[1].upper()}, worst frame {f} (neighbours up to {t['worst']['max']:.1f} voxels apart)"
            rows.append([labelled(crop(work / f"worst-{n}-normal.png"), f"{tag}: detail NORMAL (4 px)"),
                         labelled(crop(work / f"worst-{n}-fine.png"), f"{tag}: detail FINE (2 px)"),
                         labelled(Image.open(work / f"worst-{n}-close.png").convert("RGB").resize((1280, 720), Image.LANCZOS), f"{tag}: close, finest level")])
    width = max(sum(im.width for im in r) + 12 * (len(r) - 1) for r in rows)
    title = 90
    out = Image.new("RGB", (width + 24, title + sum(max(im.height for im in r) + 12 for r in rows) + 12), BG)
    ImageDraw.Draw(out).text((16, 18), f"{a.name.upper()} RIG, seed {doc['seed']}: rest pose with skeleton; each clip's worst frame at the app's two detail settings", font=font(40), fill=INK)
    y = title
    for r in rows:
        x = 12
        for im in r:
            out.paste(im, (x, y))
            x += im.width + 12
        y += max(im.height for im in r) + 12
    path = a.out / f"{a.name}-rig-sheet.png"
    out.save(path)
    print("sheet:", path, out.size)


STAGES = {"cpu": cpu, "spec": spec, "capture": capture, "sheet": sheet}


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("name")
    ap.add_argument("stages", nargs="*", default=[])
    ap.add_argument("--rig", type=pathlib.Path)
    ap.add_argument("--out", type=pathlib.Path)
    ap.add_argument("--aim", type=float, default=0.3, help="spec: the camera's aim height, a share of the body's height")
    ap.add_argument("--only", default="", help="capture: only the films and stills whose name holds this")
    a = ap.parse_args()
    a.rig = (a.rig or MAIN / f"art/gen/runs/{a.name}-rig").resolve()
    a.out = (a.out or a.rig).resolve()
    for s in a.stages or list(STAGES):
        STAGES[s](a)


if __name__ == "__main__":
    main()
