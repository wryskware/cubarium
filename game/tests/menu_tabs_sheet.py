#!/usr/bin/env python3
"""MENU-TABS side-by-side sheets: round 5's mockup (Populations D, Colonists page A) beside the
Godot tabs, one sheet per state, each half at 1:1 (1920x1080) under a header band with a big label.

    python3 game/tests/menu_tabs_sheet.py MOCKUP_DIR GODOT_DIR OUT_DIR

MOCKUP_DIR holds populations-d.png and colonists-a.png (headless Chromium on
design/ui/round5/index.html#shot=populations-d&ph=off and #shot=colonists-a&ph=off); GODOT_DIR
holds tests/menu_tabs_shots.gd's pictures. Writes OUT_DIR/menu-tabs-*.png.
"""
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

W, H = 1920, 1080
BAND = 110
GAP = 24
FONT = "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf"

SHEETS = [
    ("populations", "populations-d.png", "populations.png",
     "Mockup: round 5 Populations D", "Godot: Populations, 1 day"),
    ("populations-10d", "populations-d.png", "populations-10d.png",
     "Mockup: Populations D (1 day)", "Godot: 10 days, world under 3 days old"),
    ("colonists", "colonists-a.png", "colonists.png",
     "Mockup: round 5 Colonists page A", "Godot: Colonists, 419 picked"),
    ("colonists-none", "colonists-a.png", "colonists-none.png",
     "Mockup: Colonists page A", "Godot: opened with none picked (-1)"),
]


def sheet(left: Path, right: Path, labels, out: Path) -> None:
    img = Image.new("RGB", (2 * W + GAP, BAND + H), (16, 16, 20))
    draw = ImageDraw.Draw(img)
    font = ImageFont.truetype(FONT, 56)
    for i, (path, label) in enumerate(zip((left, right), labels)):
        x = i * (W + GAP)
        img.paste(Image.open(path).convert("RGB").resize((W, H)), (x, BAND))
        draw.text((x + 28, BAND // 2), label, font=font, fill=(255, 255, 255), anchor="lm")
    img.save(out)
    print(out)


def main(mock: Path, godot: Path, out: Path) -> None:
    out.mkdir(parents=True, exist_ok=True)
    for name, m, g, lm, lg in SHEETS:
        sheet(mock / m, godot / g, (lm, lg), out / f"menu-tabs-{name}.png")


if __name__ == "__main__":
    main(Path(sys.argv[1]), Path(sys.argv[2]), Path(sys.argv[3]))
