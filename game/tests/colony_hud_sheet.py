#!/usr/bin/env python3
"""One sheet of the colony HUD's interim pictures (ORDERS-UI-SHELL), from the shots that
tests/colony_hud_shots.gd writes at 1920x1080:

    python3 game/tests/colony_hud_sheet.py DIR

Reads DIR/<shot>.png and DIR/marks.json and writes DIR/colony-hud-sheet.png: each cell a
crop (scaled to fit) under a header band with a big label. ORDERS-UI-LIVE's drive
(tests/colony_live_drive.gd) writes the same shots from the real loop, with `boxes` in
marks.json: each shot's crop where it happened on screen, used in place of the fixture
layout's fixed crops (same panels, same order, so the two sheets compare panel by panel). A
shot the live run never reached is a panel saying so.
"""
import json
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

CELL = (960, 540)
BAND = 76
COLS = 3
FONT = "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf"


def around(x, y, w=640, h=360):
    x0 = max(0, min(1920 - w, int(x - w / 2)))
    y0 = max(0, min(1080 - h, int(y - h / 2)))
    return (x0, y0, x0 + w, y0 + h)


def main(d: Path) -> None:
    meta = json.loads((d / "marks.json").read_text())
    marks = meta["marks"]
    boxes = meta.get("boxes", {})
    cells = [
        ("HUD at rest (whole screen)", "rest", (0, 0, 1920, 1080)),
        ("Brush mid-stroke (amber intent)", "stroke", (760, 500, 1240, 770)),
        ("Ring open: fell | gather (hot)", "ring", (540, 300, 1020, 570)),
        ("Order card (pinned, order 58)", "card", (780, 400, 1580, 850)),
    ]
    for state, label in [("not_delivered", "Mark: not delivered (en route)"), ("impossible", "Mark: impossible"),
                         ("interrupted", "Mark: interrupted"), ("refused", "Mark: refused")]:
        x, y = marks.get(state, (960, 540))
        cells.append((label + " + hover", "mark-" + state, around(x + 180, y + 80, 800, 450)))
    cells += [
        ("AI log (newest at bottom)", "log", (1160, 600, 1920, 1060)),
        ("Colonist bar", "rest", (460, 30, 1480, 96)),
        ("Dev menu (F4, dev only)", "dev", (0, 0, 640, 360)),
    ]
    # ORDERS-UI-LIVE-3: the live drive's extra shots, panels only where the run made them.
    for label, shot in [("Hunt: hound under the pointer", "hunt"), ("Ring on a tree crown", "ring-crown"),
                        ("Brush on a tree crown", "stroke-crown"), ("Brush on a vine", "stroke-vine")]:
        if meta.get("live") and (d / f"{shot}.png").is_file():
            cells.append((label, shot, (640, 360, 1280, 720)))
    rows = (len(cells) + COLS - 1) // COLS
    sheet = Image.new("RGB", (COLS * CELL[0], rows * (CELL[1] + BAND)), (12, 10, 20))
    draw = ImageDraw.Draw(sheet)
    font = ImageFont.truetype(FONT, 40)
    small = ImageFont.truetype(FONT, 32)
    for i, (label, shot, box) in enumerate(cells):
        cx, cy = (i % COLS) * CELL[0], (i // COLS) * (CELL[1] + BAND)
        if meta.get("live"):
            box = tuple(boxes.get(shot, box)) if shot != "rest" or "Colonist bar" not in label else tuple(boxes.get("bar", box))
        if (d / f"{shot}.png").is_file():
            img = Image.open(d / f"{shot}.png").convert("RGB").crop(box)
            scale = min(CELL[0] / img.width, CELL[1] / img.height)
            img = img.resize((max(1, int(img.width * scale)), max(1, int(img.height * scale))), Image.LANCZOS)
            sheet.paste(img, (cx + (CELL[0] - img.width) // 2, cy + BAND + (CELL[1] - img.height) // 2))
        else:
            draw.text((cx + 16, cy + BAND + 16), "not reached in this run", font=small, fill=(200, 190, 230))
        draw.rectangle((cx, cy, cx + CELL[0] - 1, cy + BAND - 1), fill=(32, 26, 52))
        draw.text((cx + 16, cy + 14), label, font=font, fill=(255, 255, 255))
    out = d / "colony-hud-sheet.png"
    sheet.save(out)
    print(out)


if __name__ == "__main__":
    main(Path(sys.argv[1]))
