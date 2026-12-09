"""Stage 5: the review sheet. Each body dressed (front, side, back, three-quarter), generated beside hand-fitted where
there is one; close views of the known risks (armpit, shoulders, crotch, the coat's skirt over a walking stride); the
game camera at 4x and 8x.

  python sheet.py RUN OUT.png
"""
import json, sys
from functools import lru_cache
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont

RUN = Path(sys.argv[1]); OUT = Path(sys.argv[2])
R = RUN / 'renders'
FONT = Path('/usr/share/fonts/TTF')
BG = '#191828'; FIELD = '#201f32'; RULE = '#494559'
IVORY = '#f5eedd'; LILAC = '#c8c1d2'; MUTED = '#b0a9bd'; GOLD = '#f1bd85'
VIEWS = ['front', 'side', 'back', 'three']
ROWS = [('Man', 'made on him (generated: voxel for voxel the same)', [('man-gen', 'made = generated')]),
        ('Woman', 'generated from the man, then made on her', [('woman-gen', 'generated'), ('woman-hand', 'hand-fitted')]),
        ('Heavy test body', 'invented, not a game build', [('heavy-gen', 'generated'), ('heavy-hand', 'hand-fitted')]),
        ('Man at 0.92 and 1.08', 'generated; the head keeps its size', [('man-092-gen', '0.92'), ('man-108-gen', '1.08')]),
        ('Woman at 0.92 and 1.08', 'generated; the head keeps its size', [('woman-092-gen', '0.92'), ('woman-108-gen', '1.08')])]
CLOSE = [('man-gen', 'Man'), ('woman-gen', 'Woman, generated'), ('woman-hand', 'Woman, hand-fitted'),
         ('heavy-gen', 'Heavy, generated'), ('heavy-hand', 'Heavy, hand-fitted')]
SHOTS = [('armpit', 'Right armpit'), ('shoulder', 'Shoulders'), ('crotch', 'Crotch'),
         ('stride-side', 'Walk: skirt, side'), ('stride-three', 'Walk: skirt, three-quarter')]


@lru_cache(None)
def font(which, size):
    return ImageFont.truetype(str(FONT / {'serif': 'DejaVuSerif.ttf', 'bold': 'OpenSans-Bold.ttf',
                                          'sans': 'OpenSans-Regular.ttf', 'mono': 'DejaVuSansMono.ttf'}[which]), size)


def label(d, x, y, s, size=24, kind='sans', color=IVORY, anchor='lt'):
    d.text((x, y), s, font=font(kind, size), fill=color, anchor=anchor)


def plate(name, scale, crop=True):
    im = Image.open(R / (name + '.png')).convert('RGBA')
    if crop:
        box = im.getchannel('A').getbbox()
        im = im.crop((box[0], 0, box[2], im.height))
    return im.resize((max(1, round(im.width * scale)), round(im.height * scale)), Image.Resampling.LANCZOS)


def main():
    num = json.loads((RUN / 'numbers.json').read_text())
    W = 3300; left = 360
    S = .78
    rowh = 560
    H = 260 + rowh * len(ROWS) + 4200
    out = Image.new('RGB', (W, H), BG); d = ImageDraw.Draw(out)
    label(d, 50, 30, 'Clothes made once on the man, generated onto any body', 66, 'serif')
    label(d, 54, 122, "FIT-LOOK.  The cartographer's shirt, trousers and coat (round 4 pictures).  Shells follow the skin "
          "by body address and layer; the coat's skirt (on the pelvis) and collar (on the neck) are free parts.  "
          "Rest pose, Medium skin, Cycles.", 26, 'sans', LILAC)
    label(d, W - 52, 40, 'x32  /  3.90625 mm', 36, 'mono', GOLD, 'rt')
    d.line((50, 180, W - 50, 180), fill=RULE, width=2)
    y = 200
    for title, sub, figs in ROWS:
        d.rectangle((40, y, W - 40, y + rowh - 14), fill=FIELD)
        label(d, 58, y + 18, title, 36, 'bold')
        label(d, 60, y + 70, sub, 21, 'sans', LILAC)
        name0 = figs[0][0].rsplit('-', 1)[0]
        b = num['bodies'].get(name0, {})
        yy = y + 120
        if 'gen_vs_hand' in b and len(figs) > 1:
            label(d, 60, yy, 'cells: both / gen only / hand only', 17, 'sans', MUTED); yy += 26
            for g, c in b['gen_vs_hand'].items():
                label(d, 60, yy, f"{g:9s}{c['both']:6d} {c['gen_only']:5d} {c['hand_only']:5d}", 18, 'mono', LILAC); yy += 25
            yy += 6
        if b:
            hw = b['holes_worn_gen']
            label(d, 60, yy, 'skin through, generated', 17, 'sans', MUTED); yy += 26
            label(d, 60, yy, '  '.join(f'{g[:5]} {n}' for g, n in hw.items()), 18, 'mono', LILAC); yy += 30
        group = (W - 60 - left) / len(figs)
        for gi, (name, sub2) in enumerate(figs):
            x0 = left + gi * group
            if gi:
                d.line((round(x0), y + 16, round(x0), y + rowh - 30), fill=RULE, width=2)
            label(d, x0 + group / 2, y + 14, sub2, 30, 'bold', GOLD if 'hand' in name else IVORY, 'mt')
            ims = [plate(f'{name}-{v}', S if len(figs) > 1 else S * 1.0) for v in VIEWS]
            gap = 14 if len(figs) > 1 else 90
            total = sum(im.width for im in ims) + gap * 3
            x = x0 + group / 2 - total / 2
            for im in ims:
                out.paste(im, (round(x), y + rowh - 22 - im.height), im)
                x += im.width + gap
        y += rowh
    label(d, 60, y - 8, 'Views: front, side, back, three-quarter.', 21, 'sans', MUTED)
    # Close views.
    y += 30
    d.line((50, y, W - 50, y), fill=RULE, width=2)
    label(d, 50, y + 16, 'Close: where bone addresses meet, and the skirt over a stride', 46, 'serif')
    label(d, 52, y + 80, 'Rest pose but the last two (the walk clip, legs furthest apart).  The skirt is rigid on the pelvis '
          'and open at the front, so the leading thigh passes through the opening.', 24, 'sans', LILAC)
    y += 130
    colw = (W - 60 - left) / len(SHOTS)
    for i, (_, t) in enumerate(SHOTS):
        label(d, left + (i + .5) * colw, y, t, 30, 'bold', IVORY, 'mt')
    y += 50
    for name, t in CLOSE:
        ims = [plate(f'{name}-{s}', .62, crop=False) for s, _ in SHOTS]
        h = max(im.height for im in ims)
        label(d, 60, y + h / 2 - 20, t, 30, 'bold', GOLD if 'hand' in name else IVORY)
        for i, im in enumerate(ims):
            out.paste(im, (round(left + (i + .5) * colw - im.width / 2), y + h - im.height), im)
        y += h + 16
    # Game camera.
    y += 20
    d.line((50, y, W - 50, y), fill=RULE, width=2)
    label(d, 50, y + 16, 'At the game camera', 46, 'serif')
    label(d, 52, y + 80, '45° down, Blender (not the game\'s level chain): each figure at 4× (32 px a world voxel) and 8× '
          '(64 px).', 24, 'sans', LILAC)
    who = [('man-gen', 'Man'), ('woman-gen', 'Woman gen'), ('woman-hand', 'Woman hand'), ('heavy-gen', 'Heavy gen'),
           ('heavy-hand', 'Heavy hand'), ('man-092-gen', 'Man .92'), ('man-108-gen', 'Man 1.08'),
           ('woman-092-gen', 'Woman .92'), ('woman-108-gen', 'Woman 1.08')]
    y += 130
    for zoom in (4, 8):
        label(d, 60, y + 10, f'{zoom}×', 40, 'bold')
        ims = [plate(f'{n}-game', zoom / 8) for n, _ in who]
        gap = 90 if zoom == 4 else 30
        total = sum(im.width for im in ims) + gap * (len(ims) - 1)
        x = left + (W - 60 - left) / 2 - total / 2
        h = max(im.height for im in ims)
        for im, (_, t) in zip(ims, who):
            out.paste(im, (round(x), y + h - im.height), im)
            label(d, x + im.width / 2, y + h + 6, t, 20 if zoom == 4 else 26, 'sans', LILAC, 'mt')
            x += im.width + gap
        y += h + 60
    out = out.crop((0, 0, W, y + 20))
    out.save(OUT, optimize=True)
    print('sheet', out.size)


if __name__ == '__main__':
    main()
