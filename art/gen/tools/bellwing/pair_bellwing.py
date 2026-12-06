#!/usr/bin/env python3
"""BELLWING-PAIR: three mixes of vivid-plum and cobalt-cyan, and a sheet that sets the two
parents, the mixes and a mixed flock seen at game size side by side. Options for the owner;
none chosen. palette_bellwing.py's five palettes and outputs are untouched (this script only
adds entries to its PALETTES dict in memory and writes its own files).

    python3 pair_bellwing.py

Writes bellwing-pal-<mix>-hovering.glb (three) and bellwing-palette-pair-sheet.png, and prints
every colour used. Plain Python; no window, no GPU.
"""
from __future__ import annotations

import math
import os
import random
import sys

import numpy as np
from PIL import Image, ImageDraw

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import build_bellwing as B  # noqa: E402
import palette_bellwing as P  # noqa: E402
import recolour_bellwing as R  # noqa: E402
import voxkit as K  # noqa: E402

GROUND = P.GROUND

MIXES = {
    "mix-plum-cyan-lip": dict(
        scheme="vivid-plum bell / cobalt-cyan lip; gold siphon (C-M-Y)",
        why=("Vivid-plum's violet-to-magenta bell ends in cobalt-cyan's electric-cyan lip and underside, so the "
             "mouth flips to the cool opposite of the bell; pale lilac-periwinkle vanes sit between the two hues "
             "without repeating either, cyan leading edges echo the lip up on the wings, and a gold siphon "
             "completes the cyan-magenta-yellow triad as the one warm accent."),
        body={
            "bell-1-crown": (0.36, 0.17, 310), "bell-2": (0.42, 0.20, 316), "bell-3": (0.48, 0.23, 323),
            "bell-4-mouth": (0.54, 0.26, 330), "bell-blush": (0.62, 0.29, 338),
            "bell-groove": (0.27, 0.14, 302), "bell-dot": (0.84, 0.12, 212),
            "rim-lip": (0.89, 0.16, 200), "underside-near-rim": (0.85, 0.16, 205),
            "underside-deep": (0.75, 0.16, 215), "underside-rib": (0.55, 0.15, 240),
            "wing-root": (0.56, 0.21, 300),
            "siphon-stalk": (0.84, 0.18, 82), "siphon-corkscrew": (0.88, 0.18, 90),
            "leading-edge-inner": (0.80, 0.15, 212), "leading-edge-outer": (0.91, 0.13, 200),
        },
        film=[(0.82, 0.14, 290), (0.78, 0.16, 300), (0.86, 0.11, 270), (0.93, 0.05, 290), (0.80, 0.14, 255)],
    ),
    "mix-cobalt-magenta-lip": dict(
        scheme="cobalt-cyan bell / vivid-plum lip; cyan vanes, tangerine siphon",
        why=("Cobalt-cyan's ultramarine bell, its blush turned violet so it flares into vivid-plum's hot magenta "
             "lip and underside without a muddy step; pale cyan-aqua vanes are the third cool note against the "
             "blue, magenta leading edges carry the lip up onto the wings, and the tangerine siphon stays as blue's "
             "complement and the one warm accent."),
        body={
            "bell-1-crown": (0.36, 0.17, 276), "bell-2": (0.42, 0.20, 272), "bell-3": (0.48, 0.21, 267),
            "bell-4-mouth": (0.53, 0.22, 275), "bell-blush": (0.56, 0.26, 305),
            "bell-groove": (0.27, 0.15, 282), "bell-dot": (0.84, 0.12, 340),
            "rim-lip": (0.68, 0.33, 340), "underside-near-rim": (0.66, 0.33, 337),
            "underside-deep": (0.58, 0.29, 334), "underside-rib": (0.44, 0.22, 328),
            "wing-root": (0.58, 0.24, 320),
            "siphon-stalk": (0.76, 0.20, 52), "siphon-corkscrew": (0.80, 0.19, 62),
            "leading-edge-inner": (0.72, 0.25, 350), "leading-edge-outer": (0.82, 0.18, 356),
        },
        film=[(0.88, 0.13, 195), (0.84, 0.13, 175), (0.86, 0.12, 215), (0.93, 0.06, 200), (0.82, 0.14, 235)],
    ),
    "mix-gradient": dict(
        scheme="cobalt crown -> violet -> magenta mouth; cyan vanes, gold siphon",
        why=("The bell walks the hue wheel the short way, cobalt at the crown through violet to magenta at the "
             "mouth and a hot magenta lip, at rising lightness and chroma so every step stays a clean jewel tone "
             "instead of a blend; pale cyan spots and vanes pick up the cobalt end so both ends of the gradient "
             "appear on the animal, and an amber-gold siphon, the complement of the violet middle, is the one warm accent."),
        body={
            "bell-1-crown": (0.36, 0.18, 266), "bell-2": (0.42, 0.21, 287), "bell-3": (0.48, 0.24, 308),
            "bell-4-mouth": (0.54, 0.27, 327), "bell-blush": (0.62, 0.29, 338),
            "bell-groove": (0.27, 0.15, 285), "bell-dot": (0.84, 0.12, 215),
            "rim-lip": (0.68, 0.33, 340), "underside-near-rim": (0.66, 0.33, 337),
            "underside-deep": (0.58, 0.29, 334), "underside-rib": (0.44, 0.22, 318),
            "wing-root": (0.56, 0.22, 290),
            "siphon-stalk": (0.80, 0.18, 70), "siphon-corkscrew": (0.85, 0.18, 80),
            "leading-edge-inner": (0.78, 0.16, 225), "leading-edge-outer": (0.89, 0.14, 210),
        },
        film=[(0.87, 0.13, 205), (0.82, 0.14, 230), (0.86, 0.12, 190), (0.93, 0.05, 220), (0.80, 0.15, 250)],
    ),
}
P.PALETTES.update(MIXES)
ROWS = ["vivid-plum", "cobalt-cyan"] + list(MIXES)
PARENTS = ("vivid-plum", "cobalt-cyan")
TILE, VIEWS = P.TILE, P.VIEWS


def flock_tile(xyz, rgb, az, centre, off):
    """Straight-above game-size picture at heading az, with a sub-game-pixel offset: float rgb, cover."""
    hi_px, k, tile_vox = 2.5, 16, 3
    hi = int(tile_vox * B.PER_WORLD * hi_px)
    cam = K.camera(az, 90.0)
    c = centre + cam[0] * off[0] + cam[1] * off[1]
    img, cov = K.render(xyz, rgb, cam, hi_px, (hi, hi), c)
    return K.reduce(img, cov, k)


def flock_panel(xyz, rgbs, centre, w_px, h_px):
    """w_px x h_px game-scale pixels (10 px a game voxel): six of each parent, mixed headings."""
    rng = random.Random(20261204)
    acc = np.zeros((h_px, w_px, 3)) + np.asarray(GROUND, float)
    who = [PARENTS[i % 2] for i in range(12)]
    rng.shuffle(who)
    spots = []
    while len(spots) < 12:
        x, y = rng.randint(4, w_px - 34), rng.randint(2, h_px - 32)
        if all((x - a) ** 2 + (y - b) ** 2 > 24 ** 2 for a, b in spots):
            spots.append((x, y))
    for (x, y), lab in zip(spots, who):
        az = rng.uniform(0, 360)
        off = (rng.uniform(-8, 8), rng.uniform(-8, 8))   # model voxels: up to 1/8 game voxel
        img, cov = flock_tile(xyz, rgbs[lab], az, centre, off)
        th, tw = cov.shape
        sub = acc[y:y + th, x:x + tw]
        sub[:] = img * cov[..., None] + sub * (1 - cov[..., None])
    small = Image.fromarray(np.clip(acc + 0.5, 0, 255).astype(np.uint8))
    return small.resize((w_px * 8, h_px * 8), Image.NEAREST), list(zip(spots, who))


def row_title(d, label, x, y, w):
    """P.row_title, but a long label breaks after a hyphen so it stays inside the left column."""
    parts, lines, cur = label.split("-"), [], ""
    for i, p in enumerate(parts):
        piece = p + ("-" if i < len(parts) - 1 else "")
        if cur and B.font(46).getlength(cur + piece) > w:
            lines.append(cur)
            cur = piece
        else:
            cur += piece
    lines.append(cur)
    d.multiline_text((x, y), "\n".join(lines), font=B.font(46), fill=(235, 238, 255), spacing=4)
    dy = 56 * len(lines) + 10
    sub = PALETTES_SCHEME(label)
    words, out, cur = sub.split(), [], ""
    for wd in words:
        if B.font(24).getlength(cur + " " + wd) > w and cur:
            out.append(cur)
            cur = wd
        else:
            cur = (cur + " " + wd).strip()
    out.append(cur)
    d.multiline_text((x, y + dy), "\n".join(out), font=B.font(24), fill=(150, 200, 255), spacing=6)


def PALETTES_SCHEME(label):
    return P.PALETTES[label]["scheme"]


def sheet(cells, panel, path):
    head, left, sw_w, sw_cols, sw_h = 190, 330, 290, 4, 88
    W = left + 3 * TILE + sw_cols * sw_w + 30
    ph_head = 150
    H = head + len(ROWS) * TILE + ph_head + panel.height + 40
    im = Image.new("RGB", (W, H), GROUND)
    d = ImageDraw.Draw(im)
    d.rectangle([0, 0, W, head], fill=(30, 24, 92))
    d.text((28, 12), "bellwing  ·  vivid-plum, cobalt-cyan and three mixes (options; none chosen)",
           font=B.font(68), fill=(235, 238, 255))
    d.text((28, 112), "hovering pose, geometry unchanged, only voxel colours  ·  every view at 4 px a model voxel on the "
           "ground colour (20, 12, 48)  ·  bottom: both parents together at game size", font=B.font(30), fill=(150, 200, 255))
    for j, r in enumerate(ROWS):
        y0 = head + j * TILE
        if j:
            d.line([(16, y0), (W - 16, y0)], fill=(52, 42, 112), width=3)
        row_title(d, r, 24, y0 + 30, left - 40)
        for v, img in enumerate(cells[r]):
            im.paste(img, (left + v * TILE, y0))
            d.text((left + v * TILE + TILE // 2, y0 + 22), VIEWS[v][0], font=B.font(24), fill=(170, 175, 230), anchor="mm")
        sw = P.swatches(r)
        rows_n = math.ceil(len(sw) / sw_cols)
        step = min(sw_h, (TILE - 30) // rows_n)
        x0 = left + 3 * TILE + 20
        for i, (h, use) in enumerate(sw):
            cx, cy = x0 + (i % sw_cols) * sw_w, y0 + 18 + (i // sw_cols) * step
            d.rectangle([cx, cy, cx + step - 14, cy + step - 14], fill=tuple(int(v) for v in R.hexrgb(h)), outline=(90, 80, 150))
            d.text((cx + step - 2, cy + 2), h, font=B.font(26), fill=(235, 238, 255))
            d.text((cx + step - 2, cy + 36), use, font=B.font(19), fill=(170, 175, 230))
    y0 = head + len(ROWS) * TILE
    d.rectangle([0, y0, W, y0 + ph_head - 20], fill=(30, 24, 92))
    d.text((28, y0 + 10), "both together", font=B.font(60), fill=(235, 238, 255))
    d.text((28, y0 + 86), "six vivid-plum and six cobalt-cyan, mixed headings, straight above at game size: 10 px a 125 mm "
           "game voxel (rendered at 160 px, averaged 16 x 16), enlarged 8x nearest neighbour", font=B.font(28),
           fill=(150, 200, 255))
    px = (W - panel.width) // 2
    im.paste(panel, (px, y0 + ph_head))
    im.save(path)
    return im.size


def main():
    xyz, mats, _pieces, rim_y = B.build("hovering")
    vc = R.vane_coords(xyz, mats, rim_y)
    centre = (xyz.min(axis=0) + xyz.max(axis=0) + 1) / 2
    cells, rgbs = {}, {}
    for r in ROWS:
        hexes = P.colour(xyz, mats, rim_y, vc, r)
        rgb = R.rgb_of(hexes)
        rgbs[r] = rgb
        if r in MIXES:
            mm, pal = R.as_materials(hexes)
            path = os.path.join(HERE, f"bellwing-pal-{r}-hovering.glb")
            quads, size = K.write_glb(path, xyz, mm, pal, B.VOXEL_MM / 1000, f"bellwing-pal-{r}-hovering")
            print(os.path.basename(path), len(pal), "colours", quads, "rectangles", size, "bytes")
            print(r, [f"{h} {u}" for h, u in P.swatches(r)])
        cells[r] = [P.render(xyz, rgb, az, el, centre) for _, az, el in VIEWS]
    W = 330 + 3 * TILE + 4 * 290 + 30
    panel, placed = flock_panel(xyz, rgbs, centre, (W - 80) // 8, 72)
    print("flock", placed)
    print("sheet", sheet(cells, panel, os.path.join(HERE, "bellwing-palette-pair-sheet.png")))


if __name__ == "__main__":
    main()
