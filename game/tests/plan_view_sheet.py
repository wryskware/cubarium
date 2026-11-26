#!/usr/bin/env python3
"""PLAN-VIEW side-by-side sheets: round 5's mockup (plan view option C) beside the Godot plan
view over a real plan picture, one sheet per state, each half at 1:1 (1920x1080) under a header
band with a big label.

    python3 game/tests/plan_view_sheet.py MOCKUP_DIR GODOT_DIR OUT_DIR

MOCKUP_DIR holds cyber-c-build.png, cyber-c-beacon.png and cyber-c-orders.png (headless
Chromium on design/ui/round5/index.html#shot=cyber-c-build&ph=off, ...); GODOT_DIR holds
plan-build.png, plan-beacon.png and plan-orders.png (tests/plan_view_shots.gd). Writes
OUT_DIR/plan-view-build.png, plan-view-beacon.png and plan-view-orders.png.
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
    for state, words in (("build", "building"), ("beacon", "placing a beacon"), ("orders", "the orders")):
        sheet(mock / f"cyber-c-{state}.png", godot / f"plan-{state}.png",
              (f"Mockup: plan view C, {words}", f"Godot: the built plan view, {words}"),
              out / f"plan-view-{state}.png")


if __name__ == "__main__":
    main(Path(sys.argv[1]), Path(sys.argv[2]), Path(sys.argv[3]))
