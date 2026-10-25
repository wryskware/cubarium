#!/usr/bin/env python3
"""Contact sheets for Wrysk's review (TERRAIN-STACK-5): big labels and the descriptive readouts in a
header band, with the spread of upland heights (landmarks starred) and sheerness on its own line."""
import re
import sys
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont

root, seed = Path(sys.argv[1]), sys.argv[2]
round_label = f', {sys.argv[3]}' if len(sys.argv) > 3 else ''
BOLD = '/usr/share/fonts/TTF/DejaVuSans-Bold.ttf'
REG = '/usr/share/fonts/TTF/DejaVuSans.ttf'
font = lambda size, bold=False: ImageFont.truetype(BOLD if bold else REG, size)
text = (root / 'stills.txt').read_text()
find = lambda pat: (re.search(pat, text) or [None, '?'])[1]
readouts = find(r'readouts: ([^\n]+)')
spread = find(r'spread: ([^\n]+)')
gates = (f"walk gate {find(r'walk_gate=(\w+)')} (largest component {float(find(r'largest_coverage=([0-9.]+)') or 0)*100:.0f}% of faces, "
         f"round x {find(r'round_x=(\w+)')}, round z {find(r'round_z=(\w+)')})  |  settled water {find(r'settled_water_gate=(\w+)')}  |  "
         f"founding accepted {find(r'accepted=(\w+)')}")
W, TW, TH, LH = 1920, 640, 360, 50
for stage in ('bare', 'populated', 'flowing'):
    entries = [(root / name, label) for name, label in
               (line.split('\t', 1) for line in (root / 'labels.tsv').read_text().splitlines())
               if name.startswith(stage + '/')]
    if not entries:
        continue
    head = 236
    rows = (len(entries) + 2) // 3
    sheet = Image.new('RGB', (W, head + rows * (TH + LH)), (18, 20, 26))
    d = ImageDraw.Draw(sheet)
    d.text((20, 14), f'Stacked rock masses round a big lake  —  terrain-stack 512² × 32 m{round_label}, seed {seed}, {stage}', font=font(42, True), fill='white')
    d.text((20, 78), readouts, font=font(30), fill=(225, 225, 235))
    d.text((20, 128), spread, font=font(24), fill=(225, 225, 235))
    d.text((20, 174), gates, font=font(26), fill=(190, 190, 205))
    for i, (path, label) in enumerate(entries):
        with Image.open(path) as src:
            img = src.convert('RGB')
            img.thumbnail((TW, TH))
        x, y = (i % 3) * TW, head + (i // 3) * (TH + LH)
        d.text((x + 12, y + 8), label.split(' | ', 1)[-1], font=font(32, True), fill='white')
        sheet.paste(img, (x, y + LH))
    sheet.save(root / f'{stage}-sheet.png')
    print(root / f'{stage}-sheet.png')
