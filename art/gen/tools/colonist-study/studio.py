"""Studio lighting to inspect real fine grids from multiple directions."""
import argparse
from pathlib import Path

import numpy as np
from scipy import ndimage as ndi
from PIL import Image, ImageDraw, ImageFont

import plate
import portraits as p
import study


def render(person, angle):
    return plate.view(dict(person, base=p.combined(person)), angle)


def samples(out, frame):
    body = study.sculpt_body(False, frame)
    other = study.sculpt_body(True, frame)
    head = p.Head(study.HEAD_SCALES[frame])
    font = ImageFont.truetype('NotoSans-Bold.ttf', 23)
    looks = list(p.EXAMPLES.items())
    angles = [0, 42, -55, 105, 172]
    sheet = Image.new('RGB', (5*330, len(looks)*330), '#202738')
    draw = ImageDraw.Draw(sheet)
    for row,(label, look) in enumerate(looks):
        y = row*330
        if row%2 == 0:
            draw.rectangle((0,y,sheet.width-1,y+329),fill='#2b344a')
        draw.text((19, y+4), label, font=font, fill='#ffca87')
        person = p.assemble(body if look.beard!='none' else other, head, look)
        grid = p.combined(person)
        components, n = ndi.label(grid>0)
        print(label, 'parts', n, 'isolated', np.bincount(components.ravel())[2:].tolist(),
              'top', np.count_nonzero(grid[:,-1]), 'side clips', np.count_nonzero(grid[[0,-1],:,:]), flush=True)
        assert np.array_equal(person['bone']==255, grid==0)
        for col,angle in enumerate(angles):
            im = render(person,angle).crop((46,0,211,144)).resize((330,288),Image.Resampling.NEAREST)
            sheet.paste(im,(col*330,y+42),im)
    sheet.save(out/f'heads-{frame}.png')


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('out', type=Path)
    parser.add_argument('--frames', default='B')
    args = parser.parse_args()
    args.out.mkdir(exist_ok=True,parents=True)
    for frame in args.frames:
        samples(args.out, frame)
