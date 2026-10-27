#!/usr/bin/env python3
"""One sheet of the LOAD-PROGRESS pictures that tests/load_progress_shots.gd writes:

    python3 game/tests/load_progress_sheet.py DIR [OUT.png]

The loading screen at 1080p in each part of a load (saving the running world, reading the
save, rebuilding the world, preparing the view), 2 x 2, plus each frame's centre at its own
pixels below. Every cell is 1280x720 under a header band with a big label.
"""
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

CELL = (1280, 720)
BAND = 112
FONT = "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf"
PARTS = [("load-save", "1 SAVING THIS WORLD"), ("load-read", "2 READING THE SAVE"),
         ("load-rebuild", "3 REBUILDING THE WORLD"), ("load-view", "4 PREPARING THE VIEW")]
ROWS = [[(n, f"{label} (whole)", "fit") for n, label in PARTS],
        [(n, f"{label} (1:1)", "centre") for n, label in PARTS]]


def cell(path, how):
    img = Image.open(path).convert("RGB")
    if how == "centre":
        x = (img.width - CELL[0]) // 2
        y = (img.height - CELL[1]) // 2
        return img.crop((x, y, x + CELL[0], y + CELL[1]))
    return img.resize(CELL, Image.LANCZOS)


def main():
    d = Path(sys.argv[1])
    out = Path(sys.argv[2]) if len(sys.argv) > 2 else d / "load-progress-sheet.png"
    cols = max(len(r) for r in ROWS)
    w, h = CELL[0], CELL[1] + BAND
    sheet = Image.new("RGB", (w * cols, h * len(ROWS)), (16, 12, 28))
    draw = ImageDraw.Draw(sheet)
    font = ImageFont.truetype(FONT, 50)
    for r, row in enumerate(ROWS):
        for c, (name, label, how) in enumerate(row):
            x, y = c * w, r * h
            p = d / f"{name}.png"
            if p.exists():
                sheet.paste(cell(p, how), (x, y + BAND))
            else:
                draw.text((x + 20, y + BAND + 20), f"missing {p.name}", fill=(255, 80, 80), font=font)
            draw.text((x + 24, y + 28), label, fill=(255, 255, 255), font=font)
            draw.line([(x, y), (x, y + h)], fill=(255, 255, 255), width=3)
        draw.line([(0, r * h), (w * cols, r * h)], fill=(255, 255, 255), width=3)
    sheet.save(out)
    print(out)


if __name__ == "__main__":
    main()
