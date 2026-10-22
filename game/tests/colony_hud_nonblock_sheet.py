#!/usr/bin/env python3
"""One sheet of HUD-NONBLOCK's on-screen changes, from tests/colony_hud_nonblock_shots.gd's
1920x1080 shots (the colony_hud_sheet.py pattern):

    python3 game/tests/colony_hud_nonblock_sheet.py DIR

Writes DIR/colony-hud-nonblock-sheet.png: each cell a crop under a header band with a big
label.
"""
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

CELL = (1440, 540)
BAND = 76
COLS = 2
FONT = "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf"
CELLS = [
    ("Colonist bar, 6 colonists (interim fit: wraps)", "bar-6", (0, 0, 1920, 400)),
    ("Bar, 12 colonists + dev menu (3 rows, then scrolls)", "bar-12-dev", (0, 0, 1920, 400)),
    ("Stroke sent, reply pending: footprint stays, no hint", "pending", (760, 500, 1240, 770)),
    ("Reply lost: plain AI log line, no refusal", "lost", (1160, 600, 1920, 1060)),
]


def main(d: Path) -> None:
    rows = (len(CELLS) + COLS - 1) // COLS
    sheet = Image.new("RGB", (COLS * CELL[0], rows * (CELL[1] + BAND)), (12, 10, 20))
    draw = ImageDraw.Draw(sheet)
    font = ImageFont.truetype(FONT, 40)
    for i, (label, shot, box) in enumerate(CELLS):
        cx, cy = (i % COLS) * CELL[0], (i // COLS) * (CELL[1] + BAND)
        img = Image.open(d / f"{shot}.png").convert("RGB").crop(box)
        scale = min(CELL[0] / img.width, CELL[1] / img.height)
        img = img.resize((max(1, int(img.width * scale)), max(1, int(img.height * scale))), Image.LANCZOS)
        sheet.paste(img, (cx + (CELL[0] - img.width) // 2, cy + BAND + (CELL[1] - img.height) // 2))
        draw.rectangle((cx, cy, cx + CELL[0] - 1, cy + BAND - 1), fill=(32, 26, 52))
        draw.text((cx + 16, cy + 14), label, font=font, fill=(255, 255, 255))
    out = d / "colony-hud-nonblock-sheet.png"
    sheet.save(out)
    print(out)


if __name__ == "__main__":
    main(Path(sys.argv[1]))
