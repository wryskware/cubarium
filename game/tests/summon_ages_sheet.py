#!/usr/bin/env python3
"""One sheet of the summon page's states (SUMMON-AGES), from the shots that
tests/summon_ages_shots.gd writes at 1920x1080:

    python3 game/tests/summon_ages_sheet.py DIR [OUT.png]

Each cell is the page's panel cropped from its shot under a header band with a big label.
"""
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

CROP = (360, 140, 1560, 940)
BAND = 96
FONT = "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf"
CELLS = [
    ("summon-ages-1-young", "OPENS: Young adults picked"),
    ("summon-ages-2-mixed", "Mixed ages picked"),
    ("summon-ages-3-summon-focus", "Focus on Summon"),
]


def main():
    d = Path(sys.argv[1])
    out = Path(sys.argv[2]) if len(sys.argv) > 2 else d / "summon-ages-sheet.png"
    w, h = CROP[2] - CROP[0], CROP[3] - CROP[1]
    sheet = Image.new("RGB", (w * len(CELLS), h + BAND), (16, 12, 28))
    draw = ImageDraw.Draw(sheet)
    font = ImageFont.truetype(FONT, 48)
    for i, (name, label) in enumerate(CELLS):
        p = d / f"{name}.png"
        if p.exists():
            sheet.paste(Image.open(p).convert("RGB").crop(CROP), (i * w, BAND))
        else:
            draw.text((i * w + 20, BAND + 20), f"missing {p.name}", fill=(255, 80, 80), font=font)
        draw.text((i * w + 24, 20), label, fill=(255, 255, 255), font=font)
        if i:
            draw.line([(i * w, 0), (i * w, h + BAND)], fill=(255, 255, 255), width=3)
    sheet.save(out)
    print(out)


if __name__ == "__main__":
    main()
