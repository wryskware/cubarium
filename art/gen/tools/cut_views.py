#!/usr/bin/env python3
"""Cut figures drawn on a plain light background into clean-alpha PNGs.

    cut_views.py IMAGE OUTDIR NAME [NAME ...] [--box x0,x1 ...]

The background is every near-white, low-saturation pixel connected to the image border
(a flood fill from the border, so pale parts inside the figure's outline, such as toes or
teeth, stay opaque). The figure's alpha is the rest, eroded by one pixel and softened by a
one-pixel feather. A sheet of several views is split at the empty columns between figures,
left to right, and each piece is saved as OUTDIR/NAME.png, cropped to the figure with a
margin. Pieces smaller than 2 % of the largest are dropped as specks. With `--box`, the
image is instead cut at the given column ranges (one per NAME) for views that touch.

`org_fine.py prep` and the mesh tools take the figure's own alpha (alpha >= 128) as the mask.
Standard library + numpy + Pillow.
"""

from __future__ import annotations

import argparse
import pathlib

import numpy as np
from PIL import Image, ImageDraw, ImageFilter

LIGHT_MIN = 222      # every channel at least this bright ...
LIGHT_SPREAD = 28    # ... and channels within this of each other: background white
MARGIN = 24


def background(rgb: np.ndarray) -> np.ndarray:
    lo, hi = rgb.min(axis=2), rgb.max(axis=2)
    light = (lo >= LIGHT_MIN) & (hi.astype(int) - lo <= LIGHT_SPREAD)
    # .copy(): Pillow 13 leaves an array-backed image unchanged under floodfill
    im = Image.fromarray(np.where(light, 255, 0).astype(np.uint8)).copy()
    h, w = light.shape
    border = [(x, 0) for x in range(w)] + [(x, h - 1) for x in range(w)] + \
             [(0, y) for y in range(h)] + [(w - 1, y) for y in range(h)]
    for p in border:
        if im.getpixel(p) == 255:
            ImageDraw.floodfill(im, p, 128)
    return np.asarray(im) == 128


def alpha_of(bg: np.ndarray) -> Image.Image:
    fig = Image.fromarray(np.where(bg, 0, 255).astype(np.uint8))
    fig = fig.filter(ImageFilter.MinFilter(3))           # erode 1 px: drop the light rim
    return fig.filter(ImageFilter.GaussianBlur(0.6))     # 1 px feather


def spans(cols: np.ndarray) -> list[tuple[int, int]]:
    out, start = [], None
    for x, on in enumerate(cols):
        if on and start is None:
            start = x
        elif not on and start is not None:
            out.append((start, x))
            start = None
    if start is not None:
        out.append((start, len(cols)))
    return out


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("image")
    ap.add_argument("outdir")
    ap.add_argument("names", nargs="+")
    ap.add_argument("--box", action="append", default=[], help="x0,x1 column range per name")
    a = ap.parse_args()

    src = Image.open(a.image).convert("RGB")
    rgb = np.asarray(src)
    alpha = alpha_of(background(rgb))
    am = np.asarray(alpha)
    if a.box:
        pieces = [tuple(int(v) for v in b.split(",")) for b in a.box]
    else:
        pieces = spans((am >= 128).any(axis=0))
        size = [int((am[:, x0:x1] >= 128).sum()) for x0, x1 in pieces]
        pieces = [p for p, s in zip(pieces, size) if s >= 0.02 * max(size)]
    if len(pieces) != len(a.names):
        raise SystemExit(f"{a.image}: found {len(pieces)} figures {pieces}, expected {len(a.names)}")
    out = pathlib.Path(a.outdir)
    out.mkdir(parents=True, exist_ok=True)
    rgba = src.copy()
    rgba.putalpha(alpha)
    for name, (x0, x1) in zip(a.names, pieces):
        sub = am[:, x0:x1] >= 128
        ys, xs = np.nonzero(sub)
        box = (max(0, x0 + xs.min() - MARGIN), max(0, ys.min() - MARGIN),
               min(src.width, x0 + xs.max() + 1 + MARGIN), min(src.height, ys.max() + 1 + MARGIN))
        piece = rgba.crop(box)
        pa = np.asarray(piece.getchannel("A")).copy()  # clear any neighbour inside the margin
        pa[:, :max(0, x0 - box[0])] = 0
        pa[:, max(0, x1 - box[0]):] = 0
        piece.putalpha(Image.fromarray(pa))
        piece.save(out / f"{name}.png")
        print(out / f"{name}.png", piece.size)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
