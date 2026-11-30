#!/usr/bin/env python3
"""Contact sheet of multi-view candidate sets: the accepted art at the left, one row per set.

    views_sheet.py --art ACCEPTED.png --out sheet.png --title "..." \
        --set "A|caption|DIR" --set "B|caption|DIR" ...

Each DIR holds side.png, rear.png, front.png and tq.png (front three-quarter), cut with
alpha (`cut_views.py`). A missing view leaves its cell empty. Every view in a row is drawn
at one scale (the row's tallest figure fills the cell height), so sizes within a set
compare. Labels sit in a dark band above the pictures, never over them: the set's letter
large, its caption small, and the view names over their cells.
"""

from __future__ import annotations

import argparse
import pathlib

from PIL import Image, ImageDraw, ImageFont

VIEWS = (("side", "SIDE"), ("rear", "REAR"), ("front", "FRONT"), ("tq", "FRONT 3/4"))
BG = (232, 230, 238)
BAND = (24, 20, 40)
FG = (245, 240, 255)
SUB = (190, 180, 215)
CELL_W, CELL_H, PAD = 560, 400, 16
ART_W = 620
BAND_H = 96


def font(size: int, bold: bool = True) -> ImageFont.FreeTypeFont:
    for p in (f"/usr/share/fonts/TTF/DejaVuSans{'-Bold' if bold else ''}.ttf",
              f"/usr/share/fonts/truetype/dejavu/DejaVuSans{'-Bold' if bold else ''}.ttf"):
        if pathlib.Path(p).exists():
            return ImageFont.truetype(p, size)
    return ImageFont.load_default()


def fit_row(ims: list[Image.Image | None]) -> list[Image.Image | None]:
    """One scale for the whole row: the largest figure fits its cell."""
    s = min((min((CELL_W - 2 * PAD) / im.width, (CELL_H - 2 * PAD) / im.height)
             for im in ims if im is not None), default=1.0)
    return [None if im is None else im.resize((max(1, round(im.width * s)), max(1, round(im.height * s))),
                                              Image.LANCZOS) for im in ims]


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--art", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--title", default="")
    ap.add_argument("--set", action="append", default=[], dest="sets", help="LETTER|caption|DIR")
    a = ap.parse_args()

    rows = [s.split("|", 2) for s in a.sets]
    W = ART_W + len(VIEWS) * CELL_W
    title_h = 70 if a.title else 0
    H = title_h + len(rows) * (BAND_H + CELL_H)
    sheet = Image.new("RGB", (W, H), BG)
    d = ImageDraw.Draw(sheet)
    if a.title:
        d.rectangle((0, 0, W, title_h), fill=BAND)
        d.text((20, 16), a.title, font=font(32), fill=FG)

    # accepted art, left column, under its own band
    d.rectangle((0, title_h, ART_W - 4, title_h + BAND_H), fill=BAND)
    d.text((20, title_h + 12), "ACCEPTED ART", font=font(40), fill=FG)
    d.text((20, title_h + 62), "artbook/clean/capgnawer-rose-bark.png", font=font(18, False), fill=SUB)
    art = Image.open(a.art).convert("RGBA")
    s = (ART_W - 2 * PAD) / art.width
    art = art.resize((round(art.width * s), round(art.height * s)), Image.LANCZOS)
    sheet.paste(art, (PAD, title_h + BAND_H + PAD), art)

    for r, (letter, caption, folder) in enumerate(rows):
        y = title_h + r * (BAND_H + CELL_H)
        d.rectangle((ART_W, y, W, y + BAND_H), fill=BAND)
        d.line((ART_W, y, W, y), fill=BG, width=3)
        d.text((ART_W + 20, y + 4), letter, font=font(72), fill=FG)
        d.text((ART_W + 120, y + 14), caption, font=font(22, False), fill=SUB)
        for i, (_, name) in enumerate(VIEWS):
            d.text((ART_W + i * CELL_W + 120 * (i == 0) + 20 * (i > 0), y + 58), name, font=font(26), fill=FG)
        ims = []
        for key, _ in VIEWS:
            p = pathlib.Path(folder) / f"{key}.png"
            ims.append(Image.open(p).convert("RGBA") if p.exists() else None)
        for i, im in enumerate(fit_row(ims)):
            if im is None:
                continue
            x = ART_W + i * CELL_W + (CELL_W - im.width) // 2
            yy = y + BAND_H + CELL_H - PAD - im.height  # stand every figure on one ground line
            sheet.paste(im, (x, yy), im)
    sheet.save(a.out)
    print(a.out, sheet.size)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
