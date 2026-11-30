#!/usr/bin/env python3
"""HUD-RAIL side-by-side sheets: round 5's mockup (option F) beside the Godot HUD, one sheet per
state, each half at 1:1 (1920x1080) under a header band with a big label.

    python3 game/tests/colony_hud_rail_sheet.py MOCKUP_DIR GODOT_DIR OUT_DIR

MOCKUP_DIR holds hud-f-rest-fo-b.png and hud-f-busy-fo-b.png (headless Chromium on
design/ui/round5/index.html#shot=hud-f-rest&ph=off); GODOT_DIR holds hud-rest.png and
hud-busy.png (tests/colony_hud_rail_shots.gd). Writes OUT_DIR/hud-rail-rest.png and
OUT_DIR/hud-rail-busy.png.
"""
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

W, H = 1920, 1080
BAND = 110
GAP = 24
FONT = "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf"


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
    for state, words in (("rest", "at rest"), ("busy", "busy")):
        sheet(mock / f"hud-f-{state}-fo-b.png", godot / f"hud-{state}.png",
              (f"Mockup: round 5 option F, {words}", f"Godot: the built HUD, {words}"),
              out / f"hud-rail-{state}.png")


if __name__ == "__main__":
    main(Path(sys.argv[1]), Path(sys.argv[2]), Path(sys.argv[3]))
