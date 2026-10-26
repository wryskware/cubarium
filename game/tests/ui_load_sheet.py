#!/usr/bin/env python3
"""One sheet of the UI-LOAD pictures that tests/ui_load_shots.gd writes:

    python3 game/tests/ui_load_sheet.py DIR [OUT.png]

Row 1: the Settings tab at 1080p and at a small window (1280x720), scrolled to the top and
to its end. Row 2: the loading screen at 1080p, at 4K (whole frame, shrunk), and the 4K
frame's centre at its own pixels. Every cell is 1280x720 under a header band with a big label.
"""
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

CELL = (1280, 720)
BAND = 112
FONT = "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf"
ROWS = [
    [("settings-1080p-top", "SETTINGS 1080p: TOP", "fit"),
     ("settings-1080p-bottom", "SETTINGS 1080p: END", "fit"),
     ("settings-small-top", "SETTINGS 1280x720: TOP", "fit"),
     ("settings-small-bottom", "SETTINGS 1280x720: END", "fit")],
    [("loading-1080p", "LOADING 1080p", "fit"),
     ("loading-4k", "LOADING 4K (whole, shrunk)", "fit"),
     ("loading-4k", "LOADING 4K (centre, 1:1)", "centre")],
]


def cell(path, how):
    img = Image.open(path).convert("RGB")
    if how == "centre":
        x = (img.width - CELL[0]) // 2
        y = (img.height - CELL[1]) // 2
        return img.crop((x, y, x + CELL[0], y + CELL[1]))
    return img.resize(CELL, Image.LANCZOS)


def main():
    d = Path(sys.argv[1])
    out = Path(sys.argv[2]) if len(sys.argv) > 2 else d / "ui-load-sheet.png"
    cols = max(len(r) for r in ROWS)
    w, h = CELL[0], CELL[1] + BAND
    sheet = Image.new("RGB", (w * cols, h * len(ROWS)), (16, 12, 28))
    draw = ImageDraw.Draw(sheet)
    font = ImageFont.truetype(FONT, 56)
    for r, row in enumerate(ROWS):
        for c, (name, label, how) in enumerate(row):
            x, y = c * w, r * h
            p = d / f"{name}.png"
            if p.exists():
                sheet.paste(cell(p, how), (x, y + BAND))
            else:
                draw.text((x + 20, y + BAND + 20), f"missing {p.name}", fill=(255, 80, 80), font=font)
            draw.text((x + 24, y + 26), label, fill=(255, 255, 255), font=font)
            draw.line([(x, y), (x, y + h)], fill=(255, 255, 255), width=3)
        draw.line([(0, r * h), (w * cols, r * h)], fill=(255, 255, 255), width=3)
    sheet.save(out)
    print(out)


if __name__ == "__main__":
    main()
