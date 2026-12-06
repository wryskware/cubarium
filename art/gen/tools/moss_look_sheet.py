#!/usr/bin/env python3
"""Compose native-pixel moss sheets from cover_look_capture's exposed-patch panels.

CAPTURES holds velvetpad/ and stonecushion/ (marks hidden), and with-marks/
(velvetpad, normal, close, today and AM-1). Each contains the example's panels/
directory. Capture at 832x480 for the original exposed-patch camera scale.
"""

import argparse
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont


WIDTH, HEIGHT = 640, 360
MARGIN, GAP = 20, 12
TOP, COLUMN_HEADER, ROW_HEADER = 100, 132, 54
ROWS = (("normal", "Normal"), ("grazed", "Grazed"), ("edge", "Patch edge"))
PLAN = "Plan design · Built by Astra"
ASTRA = "Designed by Astra"
SPECIES = {
    "velvetpad": (
        ("today", "Today", "Current stand model", ""),
        ("M-A", "M-A  Billow cushions", PLAN, ""),
        ("M-B", "M-B  Capsule skin", PLAN, "Flat-cell tint at mid and far"),
        ("M-C", "M-C  Patch mosaic", PLAN, ""),
        ("M-D", "M-D  Ground tint", PLAN, "Flat-cell tint at every distance"),
        ("AM-1", "AM-1  Hummock mat", ASTRA, ""),
        ("AM-2", "AM-2  Split pillows", ASTRA, ""),
    ),
    "stonecushion": (
        ("today", "Today", "Current stand model", ""),
        ("S-A", "S-A  Rock dome", "Plan option · Built by Astra", "Stand cells via the fine pass"),
        ("S-B", "S-B  Lilac hummocks", ASTRA, ""),
    ),
}


def font(size, bold=False):
    return ImageFont.truetype("DejaVuSans-Bold.ttf" if bold else "DejaVuSans.ttf", size)


def patch(path):
    with Image.open(path) as image:
        left = (image.width - WIDTH) // 2
        top = round(image.height * 0.55) - HEIGHT // 2
        if left < 0 or top < 0 or top + HEIGHT > image.height:
            raise ValueError(f"Panel is too small for the {WIDTH}x{HEIGHT} patch: {path}")
        return image.crop((left, top, left + WIDTH, top + HEIGHT)).convert("RGB")


def sheet(path, captures, species, distance, columns, rows, subtitle):
    width = 2 * MARGIN + len(columns) * (WIDTH + GAP) - GAP
    height = TOP + COLUMN_HEADER + len(rows) * (ROW_HEADER + HEIGHT + GAP) - GAP + MARGIN
    image = Image.new("RGB", (width, height), "#14151c")
    draw = ImageDraw.Draw(image)
    ink, secondary = "#f7f3ff", "#d7cde4"
    accent = "#dfc5ff" if species == "velvetpad" else "#ede0ce"
    draw.text((MARGIN, 14), f"{species.title()} · {distance.title()} camera", font=font(56, True), fill=ink)
    draw.text((width - MARGIN, 33), subtitle, font=font(31), fill=secondary, anchor="rt")
    for index, (_, name, credit, note) in enumerate(columns):
        x = MARGIN + index * (WIDTH + GAP)
        draw.rectangle((x, TOP, x + WIDTH - 1, TOP + COLUMN_HEADER - 1), fill="#272432")
        draw.rectangle((x, TOP, x + WIDTH - 1, TOP + 4), fill=accent)
        draw.text((x + 16, TOP + 14), name, font=font(40, True), fill=ink)
        draw.text((x + 16, TOP + 65), credit, font=font(30), fill=accent)
        if note:
            draw.text((x + 16, TOP + 102), note, font=font(24), fill=secondary, anchor="lt")

    for index, (source, state, label) in enumerate(rows):
        y = TOP + COLUMN_HEADER + index * (ROW_HEADER + HEIGHT + GAP)
        draw.text((MARGIN, y + ROW_HEADER // 2), label, font=font(30, True), fill=ink, anchor="lm")
        panel_dir = captures / source / "panels" / f"patch-{distance}" / state
        for col, (candidate, _, _, _) in enumerate(columns):
            x = MARGIN + col * (WIDTH + GAP)
            image.paste(patch(panel_dir / f"{candidate}.png"), (x, y + ROW_HEADER))

    with path.open("xb") as output:
        image.save(output, format="PNG")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("captures", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    for species, columns in SPECIES.items():
        rows = [(species, state, label) for state, label in ROWS]
        for distance in ("close", "mid", "far"):
            sheet(args.output / f"moss2-{species}-{distance}.png", args.captures,
                  species, distance, columns, rows, "Seed-bank marks hidden")
    sheet(args.output / "moss2-with-seed-marks.png", args.captures,
          "velvetpad", "close", (SPECIES["velvetpad"][0], SPECIES["velvetpad"][5]),
          (("velvetpad", "normal", "Marks hidden"), ("with-marks", "normal", "Marks shown")),
          "Normal patch")


if __name__ == "__main__":
    main()
