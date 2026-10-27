#!/usr/bin/env python3
"""Composes COLONIST-RODIN's comparison (system python: numpy, Pillow, ffmpeg on PATH).

    rodin_compare_sheet.py sheet OUT.png  NAME=STILLSDIR ...    front and 3/4 rows, names in a header band
    rodin_compare_sheet.py film  OUT.mp4  NAME=FILMDIR ...      side by side, names above, the clip below
    rodin_compare_sheet.py fine  OUT.mp4 OUT.png NOTE NAME=CLIP.mkv ...
                                                                 2 x 2 of the fine-pass crops, labelled;
                                                                 the PNG is the frame at 3 s

MP4s: x264 yuv444p crf 12. Labels sit in bands, never over the picture, about 3 % of the
sheet's height or more.
"""
import json
import subprocess
import sys
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw, ImageFont

FONT = '/usr/share/fonts/TTF/DejaVuSans-Bold.ttf'
BAND = (24, 24, 30)
INK = (255, 236, 190)


def font(px):
    return ImageFont.truetype(FONT, px)


def band(w, h, text, px, align='center'):
    im = Image.new('RGB', (w, h), BAND)
    d = ImageDraw.Draw(im)
    f = font(px)
    tw = d.textlength(text, font=f)
    x = (w - tw) / 2 if align == 'center' else px * 0.5
    d.text((x, (h - px) / 2 - px * 0.1), text, fill=INK, font=f)
    return im


def pairs(args):
    return [(a.split('=', 1)[0], Path(a.split('=', 1)[1])) for a in args]


def encoder(out, w, h, fps):
    return subprocess.Popen(['ffmpeg', '-y', '-loglevel', 'error', '-f', 'rawvideo', '-pix_fmt', 'rgb24', '-s', f'{w}x{h}', '-r', str(fps),
                             '-i', '-', '-c:v', 'libx264', '-preset', 'slow', '-crf', '12', '-pix_fmt', 'yuv444p', '-movflags', '+faststart', str(out)],
                            stdin=subprocess.PIPE)


def sheet(out, items):
    cells = [[Image.open(d / f'{v}.png').convert('RGB') for v in ('front', 'three-quarter')] for _, d in items]
    cw, ch = cells[0][0].size
    head, side = 120, 360
    W, H = side + cw * len(items), head + ch * 2
    s = Image.new('RGB', (W, H), BAND)
    for i, (name, _) in enumerate(items):
        s.paste(band(cw, head, name, 72), (side + i * cw, 0))
        for r in range(2):
            s.paste(cells[i][r], (side + i * cw, head + r * ch))
    for r, label in enumerate(('front', '3/4')):
        s.paste(band(side, ch, label, 72), (0, head + r * ch))
    s.save(out)
    print(f'{out}: {W}x{H}, labels 72 px ({72 / H:.1%} of the height)')


def film(out, items):
    metas = [json.loads((d / 'film.json').read_text()) for _, d in items]
    n = min(len(m['frames']) for m in metas)
    fps = metas[0]['fps']
    cw, ch = Image.open(items[0][1] / 'frame-0000.png').size
    head, foot = 110, 110
    W, H = cw * len(items), head + ch + foot
    top = Image.new('RGB', (W, head))
    for i, (name, _) in enumerate(items):
        top.paste(band(cw, head, name, 68), (i * cw, 0))
    feet = {}
    enc = encoder(out, W, H, fps)
    for k in range(n):
        clip = metas[0]['frames'][k][1]
        if clip not in feet:
            feet[clip] = band(W, foot, f'{clip}  (Rodin stock clip, in place; smooth render, 1 m tall)', 64)
        frame = Image.new('RGB', (W, H))
        frame.paste(top, (0, 0))
        for i, (_, d) in enumerate(items):
            frame.paste(Image.open(d / f'frame-{k:04d}.png').convert('RGB'), (i * cw, head))
        frame.paste(feet[clip], (0, head + ch))
        enc.stdin.write(frame.tobytes())
    enc.stdin.close()
    assert enc.wait() == 0
    print(f'{out}: {n} frames at {fps} fps, {W}x{H}')


def fine(out, still, note, items):
    probe = subprocess.run(['ffprobe', '-v', 'error', '-select_streams', 'v:0', '-show_entries', 'stream=width,height,r_frame_rate',
                            '-of', 'csv=p=0', str(items[0][1])], capture_output=True, text=True, check=True).stdout.strip().split(',')
    cw, ch = int(probe[0]), int(probe[1])
    num, den = probe[2].split('/')
    fps = float(num) / float(den)
    title, head = 120, 100
    W, H = cw * 2, title + 2 * (head + ch)
    decs = [subprocess.Popen(['ffmpeg', '-loglevel', 'error', '-i', str(p), '-f', 'rawvideo', '-pix_fmt', 'rgb24', '-'], stdout=subprocess.PIPE)
            for _, p in items]
    base = Image.new('RGB', (W, H), BAND)
    base.paste(band(W, title, note, 56), (0, 0))
    for i, (name, _) in enumerate(items):
        base.paste(band(cw, head, name, 72), ((i % 2) * cw, title + (i // 2) * (head + ch)))
    canvas = np.asarray(base).copy()
    enc = encoder(out, W, H, fps)
    k = 0
    while True:
        raws = [d.stdout.read(cw * ch * 3) for d in decs]
        if any(len(r) < cw * ch * 3 for r in raws):
            break
        for i, r in enumerate(raws):
            y = title + (i // 2) * (head + ch) + head
            x = (i % 2) * cw
            canvas[y:y + ch, x:x + cw] = np.frombuffer(r, np.uint8).reshape(ch, cw, 3)
        enc.stdin.write(canvas.tobytes())
        if k == round(3 * fps):
            Image.fromarray(canvas).save(still)
        k += 1
    enc.stdin.close()
    assert enc.wait() == 0
    for d in decs:
        d.wait()
    print(f'{out}: {k} frames at {fps:g} fps, {W}x{H}; {still}')


if __name__ == '__main__':
    mode = sys.argv[1]
    if mode == 'sheet':
        sheet(Path(sys.argv[2]), pairs(sys.argv[3:]))
    elif mode == 'film':
        film(Path(sys.argv[2]), pairs(sys.argv[3:]))
    elif mode == 'fine':
        fine(Path(sys.argv[2]), Path(sys.argv[3]), sys.argv[4], pairs(sys.argv[5:]))
    else:
        sys.exit(__doc__)
