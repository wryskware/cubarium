#!/usr/bin/env python3
"""Lay out MAT-BUILT's look panels (`built_looks_capture`) as one labelled sheet.

Rows are the three interim wall looks, columns the three interim door looks; a header band
names the columns and a left band names the rows, in big type readable at whole-sheet view.
None of the looks is decided (colony P1 plan §8 Q3).

    built_looks_sheet.py RUN_DIR [--out RUN_DIR/wall-looks.png]

RUN_DIR holds `panels/wall<i>-door<j>.png` and `panels.txt` (name, wall look, door look).
"""

from __future__ import annotations

import argparse
import pathlib

from PIL import Image, ImageDraw, ImageFont

FONT_PATHS = [
    "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/TTF/DejaVuSans.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
]


def font(size: int) -> ImageFont.ImageFont:
    for p in FONT_PATHS:
        if pathlib.Path(p).exists():
            return ImageFont.truetype(p, size)
    return ImageFont.load_default()


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("run", type=pathlib.Path)
    ap.add_argument("--out", type=pathlib.Path)
    a = ap.parse_args()
    out = a.out or a.run / "wall-looks.png"
    rows = [line.split("\t") for line in (a.run / "panels.txt").read_text().splitlines() if line]
    panels = {name: (wall, door) for name, wall, door in rows}
    walls = sorted({int(n[4]) for n in panels})
    doors = sorted({int(n.split("door")[1][0]) for n in panels})
    wall_name = {int(n[4]): w for n, (w, _) in panels.items()}
    door_name = {int(n.split("door")[1][0]): d for n, (_, d) in panels.items()}
    first = Image.open(a.run / "panels" / rows[0][0])
    pw, ph = first.size
    title_h, head_h, left_w, gap = 110, 70, 300, 6
    W = left_w + len(doors) * (pw + gap)
    H = title_h + head_h + len(walls) * (ph + gap)
    sheet = Image.new("RGB", (W, H), (14, 10, 30))
    d = ImageDraw.Draw(sheet)
    d.text((20, 16), "MAT-BUILT: interim wall and door looks (none decided, plan Q3)", font=font(40), fill=(235, 235, 245))
    d.text((20, 66), "rows: wall look   columns: door look", font=font(22), fill=(170, 170, 200))
    for j in doors:
        x = left_w + j * (pw + gap)
        d.rectangle([x, title_h, x + pw - 1, title_h + head_h - 8], fill=(40, 30, 80))
        d.text((x + 16, title_h + 10), f"door {j + 1}: {door_name[j]}", font=font(36), fill=(255, 255, 255))
    for i in walls:
        y = title_h + head_h + i * (ph + gap)
        d.rectangle([0, y, left_w - 10, y + ph - 1], fill=(40, 30, 80))
        d.text((16, y + ph // 2 - 50), f"wall {chr(ord('A') + i)}", font=font(44), fill=(255, 255, 255))
        d.text((16, y + ph // 2 + 6), wall_name[i], font=font(30), fill=(220, 220, 240))
        for j in doors:
            img = Image.open(a.run / "panels" / f"wall{i}-door{j}.png").convert("RGB")
            sheet.paste(img, (left_w + j * (pw + gap), y))
    sheet.save(out)
    print(out)


if __name__ == "__main__":
    main()
