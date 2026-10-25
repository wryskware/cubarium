#!/usr/bin/env python3
"""One sheet of the pause menu's Summon colonists states (SUMMON-2), from the shots that
tests/summon_shots.gd writes at 1920x1080:

    python3 game/tests/summon_sheet.py DIR [OUT.png]

Each cell is the menu's panel cropped from its shot under a header band with a big label.
"""
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

CROP = (600, 80, 1320, 1000)
BAND = 96
FONT = "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf"
CELLS = [
    ("summon-1-locked-food", "LOCKED: too little food"),
    ("summon-2-locked-pack", "LOCKED: near a Veilhound pack"),
    ("summon-3-unlocked", "UNLOCKED: world ready"),
]


def main():
    d = Path(sys.argv[1])
    out = Path(sys.argv[2]) if len(sys.argv) > 2 else d / "summon-sheet.png"
    w, h = CROP[2] - CROP[0], CROP[3] - CROP[1]
    sheet = Image.new("RGB", (w * len(CELLS), h + BAND), (16, 12, 28))
    draw = ImageDraw.Draw(sheet)
    font = ImageFont.truetype(FONT, 40)
    for i, (name, label) in enumerate(CELLS):
        p = d / f"{name}.png"
        if p.exists():
            sheet.paste(Image.open(p).convert("RGB").crop(CROP), (i * w, BAND))
        else:
            draw.text((i * w + 20, BAND + 20), f"missing {p.name}", fill=(255, 80, 80), font=font)
        draw.text((i * w + 24, 24), label, fill=(255, 255, 255), font=font)
        if i:
            draw.line([(i * w, 0), (i * w, h + BAND)], fill=(255, 255, 255), width=3)
    sheet.save(out)
    print(out)


if __name__ == "__main__":
    main()
