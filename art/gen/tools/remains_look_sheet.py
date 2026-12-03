#!/usr/bin/env python3
"""REMAINS-DRAW / REMAINS-MODEL sheets: lay `remains_look_capture`'s panels out with big labels.

    remains_look_sheet.py OUT DEST

Reads OUT/panels.txt (file, sheet, row label, column label) and OUT/panels/*.png, writes
DEST/model-sheet-<a|b|c>-*.png (a dead body drawn as its lineage's model, lying): a header band naming the sheet, column labels over the columns,
row labels at the left.
"""
import sys
from collections import OrderedDict
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

FONT = "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf"
BG = (12, 10, 28)
TITLES = {
    "a": ("model-sheet-a-fade-only.png", "A  dead body as its own model, lying; fade only (saturation left 0.2, grey #8C8882, pull 0.55, linear)"),
    "b": ("model-sheet-b-fade-and-shrink.png", "B  the same, fade + shrink to 0.7 at decay 1 (shrink is off by default)"),
    "c": ("model-sheet-c-dusk-and-meadow.png", "C  fade only: at dusk, and in a turf meadow with live animals"),
}


def main():
    out, dest = Path(sys.argv[1]), Path(sys.argv[2])
    dest.mkdir(parents=True, exist_ok=True)
    sheets = OrderedDict()
    for line in (out / "panels.txt").read_text().splitlines():
        f, sheet, row, col = line.split("\t")
        sheets.setdefault(sheet, OrderedDict()).setdefault(row, []).append((col, out / "panels" / f))
    title_f = ImageFont.truetype(FONT, 40)
    label_f = ImageFont.truetype(FONT, 28)
    for sheet, rows in sheets.items():
        first = next(iter(rows.values()))
        pw, ph = Image.open(first[0][1]).size
        ncol = max(len(v) for v in rows.values())
        left, head, colband, gap = 300, 90, 50, 6
        W = left + ncol * (pw + gap)
        H = head + colband + len(rows) * (ph + gap)
        img = Image.new("RGB", (W, H), BG)
        d = ImageDraw.Draw(img)
        d.text((20, 22), TITLES[sheet][1], font=title_f, fill="white")
        for c, (col, _) in enumerate(first):
            d.text((left + c * (pw + gap) + 12, head + 8), col, font=label_f, fill="white")
        for r, (row, cells) in enumerate(rows.items()):
            y = head + colband + r * (ph + gap)
            words, lines, cur = row.split(), [], ""
            for w in words:
                if len(cur) + len(w) > 16 and cur:
                    lines.append(cur)
                    cur = w
                else:
                    cur = f"{cur} {w}".strip()
            lines.append(cur)
            for i, l in enumerate(lines):
                d.text((16, y + ph // 2 - 18 * len(lines) + 36 * i), l, font=label_f, fill="white")
            for c, (_, path) in enumerate(cells):
                img.paste(Image.open(path).convert("RGB"), (left + c * (pw + gap), y))
        img.save(dest / TITLES[sheet][0])
        print(dest / TITLES[sheet][0])


if __name__ == "__main__":
    main()
