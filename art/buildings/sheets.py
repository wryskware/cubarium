"""Lay the capture's panels out as sheets: one per subject (A, B, C side by side) and one
overview (the three camps), each with its labels in a header band above the pictures.

    python3 art/buildings/sheets.py MODELS_DIR CAPTURE_DIR OUT_DIR
"""

import json
import os
import sys

from PIL import Image, ImageDraw, ImageFont

FONT = "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf"
FONT_PLAIN = "/usr/share/fonts/TTF/DejaVuSans.ttf"
BG = (18, 9, 58)
INK = (236, 232, 250)
SOFT = (176, 168, 214)


def band(draw, x, w, letter, label, sub, big, small):
    draw.text((x + 24, 18), letter, font=big, fill=INK)
    lw = draw.textlength(letter + "  ", font=big)
    draw.text((x + 24 + lw, 18), label, font=big, fill=INK)
    draw.text((x + 26, 18 + big.size + 14), sub, font=small, fill=SOFT)


def sheet(panels, labels, title, out, panel_w):
    ims = [Image.open(p).convert("RGB") for p in panels]
    ims = [im.resize((panel_w, round(im.height * panel_w / im.width)), Image.LANCZOS) for im in ims]
    ph = max(im.height for im in ims)
    big = ImageFont.truetype(FONT, 64)
    small = ImageFont.truetype(FONT_PLAIN, 26)
    tfont = ImageFont.truetype(FONT, 30)
    head = 18 + 64 + 14 + 30 + 22
    top = 56
    gap = 12
    W = len(ims) * panel_w + (len(ims) + 1) * gap
    H = top + head + ph + gap
    s = Image.new("RGB", (W, H), BG)
    d = ImageDraw.Draw(s)
    d.text((gap + 24, 14), title, font=tfont, fill=SOFT)
    for i, (im, (letter, label, sub)) in enumerate(zip(ims, labels)):
        x = gap + i * (panel_w + gap)
        sub_img = Image.new("RGB", (panel_w, head), BG)
        band(ImageDraw.Draw(sub_img), 0, panel_w, letter, label, sub, big, small)
        s.paste(sub_img, (x, top))
        s.paste(im, (x, top + head))
    s.save(out)
    print(out, s.size)


def main():
    models, capture, out = sys.argv[1:4]
    os.makedirs(out, exist_ok=True)
    subjects = json.load(open(os.path.join(models, "subjects.json")))
    sizes = {}
    for line in open(os.path.join(models, "models.tsv")).read().splitlines()[1:]:
        name, title, cells, metres, v125, v250 = line.split("\t")
        sizes[name] = (cells, metres, v125)
    scale = "beside each: a colonist-sized figure (1 m) and a 1 m bar in 0.25 m bands. Candidates, none picked."
    for key, s in subjects.items():
        panels, labels = [], []
        for letter in "abc":
            d = s["designs"][letter]
            panels.append(os.path.join(capture, "panels", f"{key}-{letter}.png"))
            first = d["models"][0]
            cells, metres, _ = sizes[first]
            dims = " x ".join(f"{float(v):.2f}" for v in metres.split("x"))
            sub = f"{dims} m (w x h x d)" if len(d["models"]) == 1 else "dig / fell / gather, left to right"
            labels.append((letter.upper(), d["label"], sub))
        sheet(panels, labels, f"{s['title']}: three designs. {scale}", os.path.join(out, f"sheet-{key}.png"), 960)
    panels = [os.path.join(capture, "panels", f"camp-{l}.png") for l in "abc"]
    labels = [(l.upper(), f"every subject's design {l.upper()}", "store, bench, rack, latrine, beacon, markers among plants")
              for l in "abc"]
    sheet(panels, labels, "Overview: a small camp with one design of each subject, three times (all A, all B, all C). "
          "Bar 1 m; three colonists.", os.path.join(out, "sheet-overview.png"), 1280)


if __name__ == "__main__":
    main()
