#!/usr/bin/env python3
"""Side by side for Wrysk: our populated stills against Flux 3 sheet p1 and the terrarium-512
sheet he likes. Big labels in header bands; nothing here judges the look."""
import re
import sys
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont

A = Path(sys.argv[1])
FLUX = Path('/home/wrysk/wryskware/cubarium/art/gen/runs/terrain-concepts-2026-10-23/flux3/sheet-p1.png')
TERR = Path('/home/wrysk/wryskware/cubarium/art/gen/runs/reed-habitat-2026-10-23/512-sheet.png')
BOLD = '/usr/share/fonts/TTF/DejaVuSans-Bold.ttf'
REG = '/usr/share/fonts/TTF/DejaVuSans.ttf'
font = lambda size, bold=False: ImageFont.truetype(BOLD if bold else REG, size)
PW, PH, LH = 800, 500, 56


def panel(img, label):
    img = img.convert('RGB')
    img.thumbnail((PW, PH))
    tile = Image.new('RGB', (PW, PH + LH), (18, 20, 26))
    ImageDraw.Draw(tile).text((12, 10), label, font=font(30, True), fill='white')
    tile.paste(img, ((PW - img.size[0]) // 2, LH + (PH - img.size[1]) // 2))
    return tile


for seed in (1, 2):
    root = A / f'seed-{seed}'
    if not (root / 'stills.txt').exists():
        continue
    readouts = (re.search(r'readouts: ([^\n]+)', (root / 'stills.txt').read_text()) or [None, '?'])[1]
    terr = Image.open(TERR)
    # The terrarium sheet's first panel: its whole world at tick 0 (top-left quarter, under its labels).
    w, h = terr.size
    terr = terr.crop((0, int(h * 0.095), w // 2, int(h * 0.53)))
    rows = [
        [panel(Image.open(root / 'populated/side-0.png'), f'terrain-stack seed {seed}, plants, 0°'),
         panel(Image.open(FLUX), 'Flux 3 target: sheet p1 (stacked masses)'),
         panel(terr, 'terrarium-512 (the generator he likes)')],
        [panel(Image.open(root / 'populated/side-180.png'), f'terrain-stack seed {seed}, plants, 180°'),
         panel(Image.open(root / 'populated/low.png'), f'terrain-stack seed {seed}, plants, 12° low'),
         panel(Image.open(root / 'bare/top.png'), f'terrain-stack seed {seed}, bare, top')],
    ]
    head = 130
    sheet = Image.new('RGB', (3 * PW, head + 2 * (PH + LH)), (18, 20, 26))
    d = ImageDraw.Draw(sheet)
    d.text((20, 14), f'terrain-stack seed {seed} beside Flux p1 and the terrarium-512 — for Wrysk to judge', font=font(40, True), fill='white')
    d.text((20, 74), readouts, font=font(28), fill=(225, 225, 235))
    for r, row in enumerate(rows):
        for c, tile in enumerate(row):
            sheet.paste(tile, (c * PW, head + r * (PH + LH)))
    path = A / f'compare-seed-{seed}.png'
    sheet.save(path)
    print(path)
