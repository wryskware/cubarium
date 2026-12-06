#!/usr/bin/env python3
"""VEILHOUND-FINE: lay `veilhound_fine_capture stills`' panels out as one sheet with big labels.

    veilhound_fine_sheet.py DEST.png TITLE OUT [OUT...]

Reads each OUT/panels.txt (file, distance, state, column label) and OUT/stills/*.png. Rows are
the states, in the order first met; columns are (distance, column label) pairs, close first:
a header band with TITLE, column labels over the columns, row labels at the left.
"""
import sys
from collections import OrderedDict
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

FONT = "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf"
BG = (12, 10, 28)
COLS = ["new, young", "new, old (mane)", "today's coarse model"]


def main():
    dest, title, outs = Path(sys.argv[1]), sys.argv[2], [Path(p) for p in sys.argv[3:]]
    cells, rows = {}, OrderedDict()
    for out in outs:
        for line in (out / "panels.txt").read_text().splitlines():
            f, dist, state, col = line.split("\t")
            cells[(state, dist, col)] = out / "stills" / f
            rows.setdefault(state, None)
    cols = [(d, c) for d in ("close", "play") for c in COLS if any(k[1] == d and k[2] == c for k in cells)]
    pw, ph = Image.open(next(iter(cells.values()))).size
    title_f = ImageFont.truetype(FONT, 44)
    label_f = ImageFont.truetype(FONT, 30)
    left, head, colband, gap = 220, 100, 90, 6
    W = left + len(cols) * (pw + gap)
    H = head + colband + len(rows) * (ph + gap)
    img = Image.new("RGB", (W, H), BG)
    d = ImageDraw.Draw(img)
    d.text((20, 26), title, font=title_f, fill="white")
    for c, (dist, col) in enumerate(cols):
        x = left + c * (pw + gap) + 12
        d.text((x, head + 4), {"close": "close (32 voxels across)", "play": "play distance (64 across)"}[dist], font=label_f, fill=(170, 200, 255))
        d.text((x, head + 44), col, font=label_f, fill="white")
    for r, state in enumerate(rows):
        y = head + colband + r * (ph + gap)
        d.text((16, y + ph // 2 - 18), state, font=label_f, fill="white")
        for c, (dist, col) in enumerate(cols):
            p = cells.get((state, dist, col))
            if p is not None:
                img.paste(Image.open(p).convert("RGB"), (left + c * (pw + gap), y))
    dest.parent.mkdir(parents=True, exist_ok=True)
    img.save(dest)
    print(dest, img.size)


if __name__ == "__main__":
    main()
