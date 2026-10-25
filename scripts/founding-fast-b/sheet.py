#!/usr/bin/env python3
"""FOUNDING-FAST-B sheets: per world, the stepped pre-roll (left) against the direct one (right),
the free camera's whole view and the low view of its deepest water, every label in a header band."""
import sys
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont

root = Path(sys.argv[1])
big = ImageFont.truetype("/usr/share/fonts/TTF/DejaVuSans-Bold.ttf", 44)
font = ImageFont.truetype("/usr/share/fonts/TTF/DejaVuSans.ttf", 34)
TW, TH, BAND, TITLE = 1280, 720, 70, 90
WORLDS = {"512": "512 x 128 x 512 (terrarium-512), seed 1", "wide": "wide strip (terrarium-wide), seed 1"}
MODES = {"simulate": "SIMULATE: stepped pre-roll (shower, drain, lake rest)", "direct": "DIRECT: poured from the geometry"}
VIEWS = {"whole": "whole world", "low": "low, at the deepest water"}
for world, title in WORLDS.items():
    sheet = Image.new("RGB", (2 * TW, TITLE + 2 * (BAND + TH)), (16, 18, 24))
    d = ImageDraw.Draw(sheet)
    d.text((20, 18), f"Founded water at tick 0 — {title}", fill="white", font=big)
    for r, (view, vlabel) in enumerate(VIEWS.items()):
        for c, (mode, mlabel) in enumerate(MODES.items()):
            x, y = c * TW, TITLE + r * (BAND + TH)
            d.text((x + 16, y + 14), f"{mlabel} — {vlabel}", fill="white", font=font)
            png = root / f"{world}-{mode}" / "frames" / f"{view}-p0.png"
            if png.exists():
                with Image.open(png) as src:
                    img = src.convert("RGB")
                    img.thumbnail((TW, TH))
                sheet.paste(img, (x, y + BAND))
            else:
                d.text((x + 16, y + BAND + 16), f"missing: {png.name}", fill=(255, 120, 120), font=font)
    sheet.save(root / f"{world}-sheet.png")
    print(root / f"{world}-sheet.png")
