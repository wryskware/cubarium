#!/usr/bin/env python3
"""Side by side for Wrysk: round-5 stills beside Flux 3 sheet p1 and the terrarium-512 sheet
they like, and round 4 beside round 5 camera by camera. Big labels in header bands; nothing
here judges the look."""
import re
import sys
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont

A = Path(sys.argv[1])
ROUND4 = Path('/home/wrysk/wryskware/cubarium/art/gen/runs/terrain-stack-4-2026-10-24')
FLUX = Path('/home/wrysk/wryskware/cubarium/art/gen/runs/terrain-concepts-2026-10-23/flux3/sheet-p1.png')
TERR = Path('/home/wrysk/wryskware/cubarium/art/gen/runs/reed-habitat-2026-10-23/512-sheet.png')
BOLD = '/usr/share/fonts/TTF/DejaVuSans-Bold.ttf'
REG = '/usr/share/fonts/TTF/DejaVuSans.ttf'
font = lambda size, bold=False: ImageFont.truetype(BOLD if bold else REG, size)
PW, PH, LH = 800, 450, 56
BG = (18, 20, 26)


def panel(path_or_img, label):
    tile = Image.new('RGB', (PW, PH + LH), BG)
    d = ImageDraw.Draw(tile)
    d.text((12, 10), label, font=font(28, True), fill='white')
    if isinstance(path_or_img, Path) and not path_or_img.exists():
        d.text((24, LH + PH // 2), f'(not drawn: {path_or_img.name})', font=font(26), fill=(170, 170, 185))
        return tile
    img = (Image.open(path_or_img) if isinstance(path_or_img, Path) else path_or_img).convert('RGB')
    img.thumbnail((PW, PH))
    tile.paste(img, ((PW - img.size[0]) // 2, LH + (PH - img.size[1]) // 2))
    return tile


def sheet(rows, title, sub, path, sub2=''):
    head = 170
    out = Image.new('RGB', (max(len(r) for r in rows) * PW, head + len(rows) * (PH + LH)), BG)
    d = ImageDraw.Draw(out)
    d.text((20, 14), title, font=font(40, True), fill='white')
    d.text((20, 74), sub, font=font(26), fill=(225, 225, 235))
    d.text((20, 116), sub2, font=font(26), fill=(225, 225, 235))
    for r, row in enumerate(rows):
        for c, tile in enumerate(row):
            out.paste(tile, (c * PW, head + r * (PH + LH)))
    out.save(path)
    print(path)


def readouts(root, key='readouts'):
    t = root / 'stills.txt'
    return (re.search(key + r': ([^\n]+)', t.read_text()) or [None, '?'])[1] if t.exists() else '(no stills.txt)'


terr = Image.open(TERR)
w, h = terr.size
# The terrarium sheet's first panel: its whole world at tick 0 (top-left quarter, under its labels).
terr = terr.crop((0, int(h * 0.095), w // 2, int(h * 0.53)))
for seed in (1, 2):
    root = A / f'seed-{seed}'
    if not (root / 'stills.txt').exists():
        continue
    rows = [
        [panel(root / 'populated/side-0.png', f'round 5 seed {seed}, plants, 0°'),
         panel(FLUX, 'Flux 3 target: sheet p1 (stacked masses)'),
         panel(terr, 'terrarium-512 (the generator Wrysk likes)')],
        [panel(root / 'populated/side-180.png', f'round 5 seed {seed}, plants, 180°'),
         panel(root / 'populated/low.png', f'round 5 seed {seed}, plants, 12° low'),
         panel(root / 'bare/top.png', f'round 5 seed {seed}, bare, top')],
        [panel(root / 'flowing/fall.png', f'round 5 seed {seed}, the tarn\'s fall, flowing'),
         panel(root / 'flowing/fall-side.png', f'round 5 seed {seed}, tarn and fall, side on'),
         panel(root / 'flowing/fall-wide.png', f'round 5 seed {seed}, the fall, wide')],
        [panel(root / 'populated/arch-0.png', f'round 5 seed {seed}, arch, through the opening'),
         panel(root / 'populated/arch-0-above.png', f'round 5 seed {seed}, arch, from above'),
         panel(root / 'populated/corner.png', f'round 5 seed {seed}, plants, x/z corner')],
    ]
    sheet(rows, f'terrain-stack round 5, seed {seed}, beside Flux p1 and the terrarium-512 (for Wrysk to judge)',
          readouts(root), A / f'compare-seed-{seed}.png', readouts(root, 'spread'))
    # Round 4 beside round 5, camera by camera.
    old = ROUND4 / f'seed-{seed}'
    pairs = [('populated', 'side-0', '0°'), ('populated', 'side-90', '90°'), ('populated', 'side-180', '180°'),
             ('populated', 'side-270', '270°'), ('populated', 'low', '12° low'), ('bare', 'top', 'top, bare'),
             ('flowing', 'fall', 'the fall, flowing'), ('populated', 'arch-0', 'arch, through the opening')]
    rows = [[panel(old / stage / f'{cam}.png', f'round 4 seed {seed}, {label}'),
             panel(root / stage / f'{cam}.png', f'round 5 seed {seed}, {label}')] for stage, cam, label in pairs]
    sheet(rows, f'terrain-stack seed {seed}: round 4 (left) and round 5, 32 m tall with landmarks (right)',
          f'round 4: {readouts(old)}', A / f'round4-vs-round5-seed-{seed}.png', f'round 5: {readouts(root)}')
