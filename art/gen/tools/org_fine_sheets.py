#!/usr/bin/env python3
"""ORG-FINE: draw an organism's fine model candidates (`org_fine.py`'s RUN/NAME/models) and lay
out the sheets Wrysk chooses from. Nothing here picks or ranks a seed.

    org_fine_sheets.py NAME [shots] [capture] [sheets] [glb] [--run DIR] [--lod-seed A]

  shots    RUN/NAME/shots.json: every model (today's coarse one and each seed) alone on flat
           ground at one camera and one scale, a three-quarter view and a side view; one seed at
           every level of its chain, at the size where the app draws that level and enlarged;
           and each seed from six more sides (RUN/NAME/capture/views, for checking the mesh).
  capture  the engine draws them headless on the RTX 5090 (`build_models_r2_capture`: the render
           core's fine pass and the engine's own sun; never a window): RUN/NAME/capture/
  sheets   RUN/NAME-sheet.png (ART, TODAY, SEED A, SEED B, SEED C), RUN/NAME-levels.png and
           RUN/NAME-views.png
  glb      each seed's finest level as RUN/NAME-seedX.glb (`fine_voxel_export`)

With no stage named, all four run in that order. Build the two examples first:
    cargo build --release -p cubarium --example build_models_r2_capture --example fine_voxel_export

Views (the capture's camera: yaw 0 looks along +z with +x at the picture's right; a model's
forward is +x and its left side +z): the side view is the animal's left side with its head at the
picture's left (yaw 180); the three-quarter view is from its front left and above (yaw 235).
"""
from __future__ import annotations

import argparse
import json
import math
import os
import pathlib
import struct
import subprocess
import sys

import numpy as np
from PIL import Image, ImageDraw, ImageFont

TOOLS = pathlib.Path(__file__).resolve().parent
REPO = TOOLS.parents[2]
sys.path.insert(0, str(TOOLS))
sys.path.insert(0, str(REPO / "art" / "buildings"))
from org_fine import RUN, SEEDS  # noqa: E402
from shots_r2 import NORMAL_PX_1080, framed  # noqa: E402

FONT = "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf"
FIGURE = "/home/wrysk/wryskware/cubarium/art/gen/runs/colonist-voxel-2026-10-22/botanist-16.vox"
BG, BAND, INK, DIM = (238, 236, 242), (24, 22, 34), (255, 255, 255), (176, 170, 196)
POS = [32.0, 0.0, 32.0]
PANEL = (960, 720)
THREE_QUARTER, SIDE = (235.0, 22.0), (180.0, 20.0)
VIEWS = [("front", 270.0, 20.0), ("left", 180.0, 20.0), ("back", 90.0, 20.0), ("right", 0.0, 20.0),
         ("top", 180.0, 89.0), ("back-right", 55.0, 22.0)]


def font(n):
    return ImageFont.truetype(FONT, n)


def read_fvx(path):
    """per_world and the cells' box (lo, hi in world voxels, hi exclusive) of an FVX1 file."""
    b = pathlib.Path(path).read_bytes()
    assert b[:4] == b"FVX1", path
    per, = struct.unpack_from("<H", b, 9)
    at = 11
    n, at = b[at], at + 1
    for _ in range(n):
        at += 1 + b[at]
    n, at = b[at], at + 1
    for _ in range(n):
        at += 2 + b[at]
    k, = struct.unpack_from("<I", b, at)
    c = np.frombuffer(b, np.dtype([("p", "<i2", 3), ("m", "u1"), ("t", "u1"), ("b", "u1")]), k, at + 4)
    lo, hi = c["p"].min(0), c["p"].max(0) + 1
    return {"per": int(per), "cells": int(k), "lo": (lo / per).tolist(), "hi": (hi / per).tolist(),
            "dims": (hi - lo).tolist()}


def box(info):
    return ([POS[0] + info["lo"][0], 0.0, POS[2] + info["lo"][2]], [POS[0] + info["hi"][0], info["hi"][1], POS[2] + info["hi"][2]])


def models_of(a):
    d = a.run / a.name / "models"
    out = {"today": read_fvx(d / f"{a.name}-today.fvx")}
    for s in SEEDS:
        f = d / f"{a.name}-seed{s}.fvx"
        if f.exists():
            out[s] = read_fvx(f)
    return out


def model_name(a, key):
    return f"{a.name}-today" if key == "today" else f"{a.name}-seed{key}"


def shots(a):
    infos = models_of(a)
    union = [box(i) for i in infos.values()]
    flat = []
    for tag, (yaw, pitch) in (("tq", THREE_QUARTER), ("side", SIDE)):
        base = framed("", [], union, PANEL, margin=1.10, yaw=yaw, pitch=pitch)
        for key in infos:
            flat.append(dict(base, name=f"panels/{key}-{tag}.png", level=0,
                             instances=[{"model": model_name(a, key), "pos": POS}]))
    seeds = [k for k in infos if k != "today"]
    base = framed("", [], [box(infos[k]) for k in seeds], PANEL, margin=1.06, yaw=THREE_QUARTER[0], pitch=THREE_QUARTER[1])
    for key in seeds:
        flat.append(dict(base, name=f"panels/{key}-close.png", level=0, instances=[{"model": model_name(a, key), "pos": POS}]))
    for key in seeds:
        for tag, yaw, pitch in VIEWS:
            base = framed("", [], [box(infos[key])], (640, 520), margin=1.08, yaw=yaw, pitch=pitch)
            flat.append(dict(base, name=f"views/{key}-{tag}.png", level=0,
                             instances=[{"model": model_name(a, key), "pos": POS}]))
    lod = a.lod_seed if a.lod_seed in infos else seeds[0]
    info = infos[lod]
    levels = info["per"].bit_length()
    # framed on the model's box grown to whole world cells, which the coarsest level fills
    whole = {"lo": [math.floor(v) for v in info["lo"]], "hi": [math.ceil(v) for v in info["hi"]]}
    base = framed("", [], [box(whole)], (640, 640), margin=1.2, yaw=THREE_QUARTER[0], pitch=THREE_QUARTER[1])
    inst = [{"model": model_name(a, lod), "pos": POS}]
    table = []
    for k in range(levels):
        # true size: a level-k voxel (2^k / per of a world voxel) covers NORMAL_PX_1080 px
        px_per_cell = NORMAL_PX_1080 * info["per"] / (1 << k)
        side = max(16, int(round(base["across"] * px_per_cell / 2)) * 2)
        flat.append(dict(base, name=f"lod/true-{k}.png", size=[side, side], level=None, target_px=NORMAL_PX_1080, instances=inst))
        flat.append(dict(base, name=f"lod/same-{k}.png", level=k, instances=inst))
        table.append({"level": k, "voxel_mm": 125.0 * (1 << k) / info["per"], "true_px": side,
                      "world_voxel_px": px_per_cell})
    out = a.run / a.name / "shots.json"
    out.write_text(json.dumps({"stages": [{"world": [64, 16, 64], "plants": [], "shots": flat}]}, indent=1))
    (a.run / a.name / "lod.json").write_text(json.dumps({"seed": lod, "across": base["across"], "levels": table}, indent=1))
    print(out, len(flat), "shots")


def capture(a):
    d = a.run / a.name
    env = dict(os.environ, MESA_VK_DEVICE_SELECT="10de:2b85!")
    exe = REPO / "target/release/examples/build_models_r2_capture"
    r = subprocess.run(["timeout", "260", str(exe), str(d / "models"), str(d / "shots.json"), FIGURE, str(d / "capture")],
                       env=env, capture_output=True, text=True)
    log = "\n".join(l for l in (r.stdout + r.stderr).splitlines() if "shader-inline" not in l)
    (d / "capture.log").write_text(log + "\n")
    print("\n".join(log.splitlines()[-6:]))
    if r.returncode:
        raise SystemExit(f"capture failed ({r.returncode}); see {d / 'capture.log'}")
    print((d / "capture" / "device.txt").read_text().strip())


def glb(a):
    d = a.run / a.name
    names = [model_name(a, k) for k in models_of(a) if k != "today"]
    exe = REPO / "target/release/examples/fine_voxel_export"
    r = subprocess.run(["timeout", "260", str(exe), str(d / "models"), str(a.run), *names], capture_output=True, text=True)
    print((r.stdout + r.stderr).strip())
    if r.returncode:
        raise SystemExit(r.returncode)


# ---------------------------------------------------------------- the sheets


def text_centred(d, cx, y, s, f, fill=INK):
    d.text((cx - d.textlength(s, font=f) / 2, y), s, font=f, fill=fill)


def art_cell(a, w, h):
    art = a.art or json.loads((a.run / a.name / "src" / "prep.json").read_text())["art"]  # the art `prep` used
    im = Image.open(art).convert("RGBA")
    al = np.asarray(im)[..., 3] >= 128
    ys, xs = np.nonzero(al)
    im = im.crop((xs.min() - 12, ys.min() - 12, xs.max() + 13, ys.max() + 13))
    im.thumbnail((w - 40, h - 40), Image.LANCZOS)
    cell = Image.new("RGB", (w, h), BG)
    cell.paste(im, ((w - im.width) // 2, (h - im.height) // 2), im)
    return cell


def sheet(a):
    d = a.run / a.name
    infos = models_of(a)
    keys = list(infos)
    W, H = PANEL
    head, sub, rowband, foot, gap = 110, 96, 54, 64, 8
    cols = 1 + len(keys)
    SW = cols * W + (cols + 1) * gap
    SH = head + sub + 3 * (rowband + H) + foot + gap
    s = Image.new("RGB", (SW, SH), BG)
    dr = ImageDraw.Draw(s)
    dr.rectangle([0, 0, SW, head + sub], fill=BAND)
    labels = ["ART"] + ["TODAY" if k == "today" else f"SEED {k}" for k in keys]
    notes = [["the accepted artbook illustration", "(the mesh model's only input)"]]
    for k in keys:
        i = infos[k]
        if k == "today":
            notes.append([f"the app's model now: {i['cells']} cells of 125 mm", "in the app's coat colours"])
        else:
            j = json.loads((d / "models" / f"{a.name}-seed{k}.json").read_text())
            mm = j["size_mm_xyz"]
            notes.append([f"{j['voxel_mm']:.2f} mm voxels, {i['dims'][0]} x {i['dims'][1]} x {i['dims'][2]} (long, tall, wide)",
                          f"{mm[0]:.0f} x {mm[1]:.0f} x {mm[2]:.0f} mm, {i['cells']:,} cells, {j['levels']} levels"])
    for c, (lab, note) in enumerate(zip(labels, notes)):
        cx = gap + c * (W + gap) + W // 2
        text_centred(dr, cx, 14, lab, font(72))
        text_centred(dr, cx, head + 4, note[0], font(26), DIM)
        text_centred(dr, cx, head + 40, note[1], font(26), DIM)
    rows = [("tq", "THREE-QUARTER VIEW (from its front left), ONE SCALE"), ("side", "SIDE VIEW (its left side, head at the left), ONE SCALE"),
            ("close", "CLOSER (the three seeds at one scale; TODAY is not in this row)")]
    for r, (tag, title) in enumerate(rows):
        y = head + sub + r * (rowband + H)
        dr.rectangle([gap + W + gap, y, SW, y + rowband - 1], fill=(58, 54, 78))
        dr.text((gap + W + gap + 12, y + 9), title, font=font(30), fill=INK)
        for c, k in enumerate(keys):
            f = d / "capture" / "panels" / f"{k}-{tag}.png"
            if f.exists():
                s.paste(Image.open(f).convert("RGB"), (gap + (c + 1) * (W + gap), y + rowband))
    y0 = head + sub
    s.paste(art_cell(a, W, 3 * (rowband + H) - gap), (gap, y0))
    dr.rectangle([0, SH - foot, SW, SH], fill=BAND)
    dev = (d / "capture" / "device.txt").read_text().split("\n")[0]
    dr.text((gap + 8, SH - foot + 16),
            f"{a.name}: every model at one scale and one camera per row (TODAY's cubes are 125 mm), finest level, drawn headless by the "
            f"engine's fine pass with its own sun ({dev}). Candidates only: none is picked.", font=font(26), fill=DIM)
    out = a.run / f"{a.name}-sheet.png"
    s.save(out)
    print(out, s.size)


def levels_sheet(a):
    d = a.run / a.name
    lod = json.loads((d / "lod.json").read_text())
    lv = lod["levels"]
    n = len(lv)
    E = 480  # the enlarged pictures
    gap, head, band, foot = 10, 96, 86, 64
    true = [Image.open(d / "capture" / "lod" / f"true-{k}.png").convert("RGB") for k in range(n)]
    same = [Image.open(d / "capture" / "lod" / f"same-{k}.png").convert("RGB").resize((E, E), Image.LANCZOS) for k in range(n)]
    f_lab, f_note = font(34), font(22)
    probe = ImageDraw.Draw(Image.new("RGB", (8, 8)))
    widths = [max(t.width, int(probe.textlength(f"LEVEL {k}", font=f_lab)) + 24, 230) for k, t in enumerate(true)]
    SW = max(sum(widths) + (n + 1) * gap, n * E + (n + 1) * gap)
    th = max(t.height for t in true)
    SH = head + band + th + gap + band + E + foot + gap
    s = Image.new("RGB", (SW, SH), BG)
    dr = ImageDraw.Draw(s)
    dr.rectangle([0, 0, SW, head], fill=BAND)
    dr.text((gap + 8, 16), f"{a.name.upper()}  SEED {lod['seed']}  AT EVERY LEVEL OF ITS CHAIN", font=font(54), fill=INK)
    y = head
    dr.rectangle([0, y, SW, y + band - 1], fill=(58, 54, 78))
    x = gap
    for k, t in enumerate(true):
        cx = x + widths[k] // 2
        text_centred(dr, cx, y + 6, f"LEVEL {k}", f_lab)
        text_centred(dr, cx, y + 50, f"{lv[k]['voxel_mm']:.4g} mm, {t.width} px", f_note, DIM)
        s.paste(t, (cx - t.width // 2, y + band + th - t.height))
        x += widths[k] + gap
    y = head + band + th + gap
    dr.rectangle([0, y, SW, y + band - 1], fill=(58, 54, 78))
    for k, im in enumerate(same):
        x = gap + k * (E + gap)
        text_centred(dr, x + E // 2, y + 6, f"LEVEL {k} ENLARGED", f_lab)
        text_centred(dr, x + E // 2, y + 50, f"{lv[k]['voxel_mm']:.4g} mm voxels", f_note, DIM)
        s.paste(im, (x, y + band))
    dr.rectangle([0, SH - foot, SW, SH], fill=BAND)
    dr.text((gap + 8, SH - foot + 6), "Top row: each level at the picture size where the app draws it (its normal detail: a drawn voxel covers 4 px at "
            "1080 rows; the level was picked by the app's own rule).", font=font(22), fill=DIM)
    dr.text((gap + 8, SH - foot + 34), f"Bottom row: the same level, one size. Seed {lod['seed']} only because it is the first; the others "
            "have the same chain. Each coarser level is the engine's own downsample of the one before.", font=font(22), fill=DIM)
    out = a.run / f"{a.name}-levels.png"
    s.save(out)
    print(out, s.size)


def views_sheet(a):
    d = a.run / a.name
    keys = [k for k in models_of(a) if k != "today"]
    w, h, gap, head, side = 640, 520, 6, 70, 230
    SW = side + len(VIEWS) * (w + gap) + gap
    SH = head + len(keys) * (h + gap) + gap
    s = Image.new("RGB", (SW, SH), BG)
    dr = ImageDraw.Draw(s)
    dr.rectangle([0, 0, SW, head], fill=BAND)
    dr.rectangle([0, 0, side, SH], fill=BAND)
    for c, (tag, _, _) in enumerate(VIEWS):
        text_centred(dr, side + gap + c * (w + gap) + w // 2, 12, tag.upper().replace("-", " "), font(40))
    for r, k in enumerate(keys):
        dr.text((16, head + r * (h + gap) + h // 2 - 26), f"SEED {k}", font=font(44), fill=INK)
        for c, (tag, _, _) in enumerate(VIEWS):
            s.paste(Image.open(d / "capture" / "views" / f"{k}-{tag}.png").convert("RGB"), (side + gap + c * (w + gap), head + r * (h + gap) + gap))
    out = a.run / f"{a.name}-views.png"
    s.save(out)
    print(out, s.size)


def sheets(a):
    sheet(a)
    levels_sheet(a)
    views_sheet(a)


STAGES = {"shots": shots, "capture": capture, "sheets": sheets, "glb": glb}


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("name")
    ap.add_argument("stages", nargs="*")
    ap.add_argument("--run", type=pathlib.Path, default=RUN)
    ap.add_argument("--art")
    ap.add_argument("--lod-seed", default="A")
    a = ap.parse_args()
    for st in a.stages or list(STAGES):
        STAGES[st](a)


if __name__ == "__main__":
    main()
