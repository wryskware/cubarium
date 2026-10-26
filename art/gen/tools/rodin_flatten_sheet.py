#!/usr/bin/env python3
"""Composes COLONIST-FLATTEN's comparisons (system python: numpy, Pillow, ffmpeg on PATH).
Rows are characters, columns the colour variants (original / mild / strong).

    rodin_flatten_sheet.py models OUT.png ROWS COLS STILLS_ROOT
        STILLS_ROOT/<row>-<col>/{front,three-quarter}.png, each variant's front and 3/4 side by side
    rodin_flatten_sheet.py fine OUT.mp4 OUT.png NOTE ROWS COLS FINE_ROOT
        FINE_ROOT/<row>-<col>/parts/normal.mkv at true pixels; the PNG is the frame at 3 s

ROWS and COLS are comma lists of `key=label`. MP4s: x264 yuv444p crf 12. Labels sit in bands,
never over the picture.
"""
import subprocess
import sys
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw, ImageFont

FONT = '/usr/share/fonts/TTF/DejaVuSans-Bold.ttf'
BAND = (24, 24, 30)
INK = (255, 236, 190)


def band(w, h, text, px):
    im = Image.new('RGB', (w, h), BAND)
    d = ImageDraw.Draw(im)
    f = ImageFont.truetype(FONT, px)
    lines = text.split('\n')
    y = (h - px * len(lines) * 1.15) / 2
    for line in lines:
        d.text(((w - d.textlength(line, font=f)) / 2, y), line, fill=INK, font=f)
        y += px * 1.15
    return im


def keyed(s):
    return [tuple(x.split('=', 1)) for x in s.split(',')]


def models(out, rows, cols, root):
    cw, ch = Image.open(root / f'{rows[0][0]}-{cols[0][0]}' / 'front.png').size
    cw, ch = cw * 2 // 3, ch * 2 // 3
    head, side = 130, 560
    W, H = side + 2 * cw * len(cols), head + ch * len(rows)
    s = Image.new('RGB', (W, H), BAND)
    for j, (_, label) in enumerate(cols):
        s.paste(band(2 * cw, head, f'{label}  (front, 3/4)', 72), (side + j * 2 * cw, 0))
    for i, (rk, rl) in enumerate(rows):
        s.paste(band(side, ch, rl.replace(' ', '\n'), 64), (0, head + i * ch))
        for j, (ck, _) in enumerate(cols):
            for k, v in enumerate(('front', 'three-quarter')):
                im = Image.open(root / f'{rk}-{ck}' / f'{v}.png').convert('RGB').resize((cw, ch), Image.LANCZOS)
                s.paste(im, (side + (2 * j + k) * cw, head + i * ch))
    s.save(out)
    print(f'{out}: {W}x{H}')


def fine(out, still, note, rows, cols, root):
    clips = [[root / f'{rk}-{ck}' / 'parts' / 'normal.mkv' for ck, _ in cols] for rk, _ in rows]
    probe = subprocess.run(['ffprobe', '-v', 'error', '-select_streams', 'v:0', '-show_entries', 'stream=width,height,r_frame_rate',
                            '-of', 'csv=p=0', str(clips[0][0])], capture_output=True, text=True, check=True).stdout.strip().split(',')
    cw, ch = int(probe[0]), int(probe[1])
    num, den = probe[2].split('/')
    fps = float(num) / float(den)
    title, head, side = 130, 110, 560
    W, H = side + cw * len(cols), title + head + ch * len(rows)
    base = Image.new('RGB', (W, H), BAND)
    base.paste(band(W, title, note, 60), (0, 0))
    for j, (_, label) in enumerate(cols):
        base.paste(band(cw, head, label, 80), (side + j * cw, title))
    for i, (_, label) in enumerate(rows):
        base.paste(band(side, ch, label.replace(' ', '\n'), 64), (0, title + head + i * ch))
    canvas = np.asarray(base).copy()
    decs = [[subprocess.Popen(['ffmpeg', '-loglevel', 'error', '-i', str(p), '-f', 'rawvideo', '-pix_fmt', 'rgb24', '-'], stdout=subprocess.PIPE)
             for p in row] for row in clips]
    enc = subprocess.Popen(['ffmpeg', '-y', '-loglevel', 'error', '-f', 'rawvideo', '-pix_fmt', 'rgb24', '-s', f'{W}x{H}', '-r', f'{fps:g}',
                            '-i', '-', '-c:v', 'libx264', '-preset', 'medium', '-crf', '12', '-pix_fmt', 'yuv444p', '-movflags', '+faststart', str(out)],
                           stdin=subprocess.PIPE)
    k = 0
    n = cw * ch * 3
    while True:
        raws = [[d.stdout.read(n) for d in row] for row in decs]
        if any(len(r) < n for row in raws for r in row):
            break
        for i, row in enumerate(raws):
            for j, r in enumerate(row):
                y, x = title + head + i * ch, side + j * cw
                canvas[y:y + ch, x:x + cw] = np.frombuffer(r, np.uint8).reshape(ch, cw, 3)
        enc.stdin.write(canvas.tobytes())
        if k == round(3 * fps):
            Image.fromarray(canvas).save(still)
        k += 1
    enc.stdin.close()
    assert enc.wait() == 0
    for row in decs:
        for d in row:
            d.kill()
    print(f'{out}: {k} frames at {fps:g} fps, {W}x{H}; {still}')


if __name__ == '__main__':
    mode = sys.argv[1]
    if mode == 'models':
        models(Path(sys.argv[2]), keyed(sys.argv[3]), keyed(sys.argv[4]), Path(sys.argv[5]))
    elif mode == 'fine':
        fine(Path(sys.argv[2]), Path(sys.argv[3]), sys.argv[4], keyed(sys.argv[5]), keyed(sys.argv[6]), Path(sys.argv[7]))
    else:
        sys.exit(__doc__)
