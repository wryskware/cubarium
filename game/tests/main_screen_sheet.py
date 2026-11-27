#!/usr/bin/env python3
"""Side-by-side sheets of the main screen (the title on the world) against round 5's mockup C,
from the shots tests/main_screen_shots.gd writes at 1920x1080:

    python3 game/tests/main_screen_sheet.py DIR MOCKUP.png [OUT_DIR]

Writes OUT_DIR/main-screen-save-sheet.png and main-screen-nosave-sheet.png (OUT_DIR defaults
to DIR's parent): the mockup on the left, the app on the right, each under a header band with
a big label.
"""
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

BAND = 120
GAP = 24
FONT = "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf"
STATES = [
    ("main-screen-save", "APP: with a save (the card shows it)"),
    ("main-screen-nosave", "APP: no save (no card, Continue disabled)"),
]


def main():
    d = Path(sys.argv[1])
    mock = Image.open(sys.argv[2]).convert("RGB")
    out_dir = Path(sys.argv[3]) if len(sys.argv) > 3 else d.parent
    font = ImageFont.truetype(FONT, 56)
    w, h = 1920, 1080
    for name, label in STATES:
        p = d / f"{name}.png"
        if not p.exists():
            print(f"missing {p}")
            continue
        sheet = Image.new("RGB", (w * 2 + GAP, h + BAND), (16, 12, 28))
        draw = ImageDraw.Draw(sheet)
        sheet.paste(mock.resize((w, h)), (0, BAND))
        sheet.paste(Image.open(p).convert("RGB"), (w + GAP, BAND))
        draw.text((32, 30), "MOCKUP: round 5 main screen C", fill=(255, 255, 255), font=font)
        draw.text((w + GAP + 32, 30), label, fill=(255, 255, 255), font=font)
        out = out_dir / f"{name}-sheet.png"
        sheet.save(out)
        print(out)


if __name__ == "__main__":
    main()
