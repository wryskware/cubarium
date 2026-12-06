#!/usr/bin/env python3
"""LOOK-GRASS: compose cover_look_capture's panels into sheets with big labels in bands.

Columns are arms (today's picture, the control, the candidates), rows are the rows the
specimen drew (normal, straw, grazed, edge). Labels sit in a header band above the pictures
and a row band to their left, never over a picture.

  cover_look_sheet.py PANELS/<camera> OUT.png --arms today,control,G-A,... \
      [--rows normal,straw,grazed,edge] [--scale 0.5] [--crop X,Y,W,H] [--title TEXT]
"""
import argparse
import os
import sys

from PIL import Image, ImageDraw, ImageFont

FONT = "/usr/share/fonts/noto/NotoSans-Bold.ttf"
FONT_REG = "/usr/share/fonts/noto/NotoSans-Regular.ttf"
TITLES = {
    "today": ("today", "the app's picture"),
    "today-F1": ("today + F-1", "far blocks on (FAR-COVER)"),
    "control": ("control", "today's cells, fine path"),
    "G-A": ("G-A", "blade tufts"),
    "G-B": ("G-B", "mosaic cells"),
    "G-C": ("G-C", "swaths and tussocks"),
    "G-D": ("G-D", "wind-combed (G-A + wind)"),
    "G-E": ("G-E", "low turf + seed heads"),
}
ROWS = {
    "normal": "normal",
    "straw": "dry-season\nstraw",
    "grazed": "grazed\nlawn",
    "edge": "meadow\nedge",
}
BG = (24, 25, 28)
FG = (240, 240, 240)
SUB = (170, 175, 190)


def main():
    p = argparse.ArgumentParser()
    p.add_argument("panels")
    p.add_argument("out")
    p.add_argument("--arms", required=True)
    p.add_argument("--rows", default="normal,straw,grazed,edge")
    p.add_argument("--scale", type=float, default=0.5)
    p.add_argument("--crop", default=None)
    p.add_argument("--title", default="")
    a = p.parse_args()
    arms = a.arms.split(",")
    rows = a.rows.split(",")
    crop = tuple(int(v) for v in a.crop.split(",")) if a.crop else None
    pics = {}
    size = None
    for r in rows:
        for arm in arms:
            path = os.path.join(a.panels, r, arm + ".png")
            if not os.path.exists(path):
                sys.exit(f"missing {path}")
            im = Image.open(path).convert("RGB")
            if crop:
                x, y, w, h = crop
                im = im.crop((x, y, x + w, y + h))
            else:
                im = im.resize((round(im.width * a.scale), round(im.height * a.scale)), Image.LANCZOS)
            size = im.size
            pics[(r, arm)] = im
    w, h = size
    head = 200 if a.title else 150
    band = 330
    gap = 6
    sheet = Image.new("RGB", (band + len(arms) * (w + gap), head + len(rows) * (h + gap)), BG)
    d = ImageDraw.Draw(sheet)
    big = ImageFont.truetype(FONT, 64)
    sub = ImageFont.truetype(FONT_REG, 34)
    rowf = ImageFont.truetype(FONT, 48)
    top = 0
    if a.title:
        d.text((24, 10), a.title, font=ImageFont.truetype(FONT_REG, 38), fill=SUB)
        top = 50
    for i, arm in enumerate(arms):
        name, words = TITLES.get(arm, (arm, ""))
        x = band + i * (w + gap) + 20
        d.text((x, top + 8), name, font=big, fill=FG)
        d.text((x, top + 88), words, font=sub, fill=SUB)
    for j, r in enumerate(rows):
        y = head + j * (h + gap)
        d.multiline_text((20, y + h // 2 - 60), ROWS.get(r, r), font=rowf, fill=FG, spacing=8)
        for i, arm in enumerate(arms):
            sheet.paste(pics[(r, arm)], (band + i * (w + gap), y))
    sheet.save(a.out, optimize=True)
    print(a.out, sheet.size)


if __name__ == "__main__":
    main()
