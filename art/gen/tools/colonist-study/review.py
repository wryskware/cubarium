"""Pair the app's real frames at native size. Do not retouch, rescale or relight either arm."""
import argparse
from pathlib import Path
import subprocess

from PIL import Image, ImageDraw, ImageFont


PROPORTIONS = ('A    /    5.6 heads', 'B    /    4.7 heads')
FACES = ('Painted', 'Sculpted')
NOSES = ('Previous bridge', 'Button nose')
CURRENT = ('Current game', 'Compact B')


def header(width, caption, labels):
    page = Image.new('RGB', (width*2, 72), '#172033')
    draw = ImageDraw.Draw(page)
    bold = ImageFont.truetype('NotoSans-Bold.ttf', 32)
    regular = ImageFont.truetype('NotoSans-Regular.ttf', 23)
    for i, label in enumerate(labels):
        draw.text((i*width+25, 35), label, font=bold, fill='#ffd38c', anchor='lm')
        draw.text(((i+1)*width-26, 35), caption, font=regular, fill='#d0dbe6', anchor='rm')
    return page


def still(src, dst, shot, caption, labels):
    with Image.open(src / 'a' / f'{shot}.png') as a, Image.open(src / 'b' / f'{shot}.png') as b:
        assert a.size == b.size
        page = Image.new('RGB', (2*a.width, a.height+72))
        page.paste(header(a.width, caption, labels))
        page.paste(a, (0, 72))
        page.paste(b, (a.width, 72))
        page.save(dst / f'{shot}.png')


def motion(src, dst, labels):
    frames = [sorted((src / k).glob('walk-*.png')) for k in 'ab']
    assert len(frames[0]) == len(frames[1]) == 120
    with Image.open(frames[0][0]) as first:
        w, h = first.size
    band = header(w, 'Field walk   /   32°', labels)
    page = Image.new('RGB', (2*w, h+band.height))
    page.paste(band)
    cmd = ['ffmpeg', '-loglevel', 'error', '-y', '-f', 'rawvideo', '-pix_fmt', 'rgb24',
           '-s', f'{page.width}x{page.height}', '-framerate', '60', '-i', 'pipe:0',
           '-c:v', 'libx264', '-threads', '3', '-preset', 'slow', '-crf', '12',
           '-pix_fmt', 'yuv444p', '-movflags', '+faststart', str(dst / 'walk.mp4')]
    with subprocess.Popen(cmd, stdin=subprocess.PIPE) as child:
        for i, pair in enumerate(zip(*frames)):
            for col, path in enumerate(pair):
                assert path.name == f'walk-{i:04}.png'
                with Image.open(path) as img:
                    assert img.size == (w, h)
                    page.paste(img, (col*w, band.height))
            child.stdin.write(page.tobytes())
        child.stdin.close()
        if child.wait():
            raise RuntimeError('Could not encode walk')


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('capture', type=Path)
    parser.add_argument('dest', type=Path)
    comparison = parser.add_mutually_exclusive_group()
    comparison.add_argument('--faces', action='store_true', help='Both sides use the compact build')
    comparison.add_argument('--noses', action='store_true', help='Both sides use the sculpted head')
    comparison.add_argument('--current', action='store_true', help='Installed pair beside the compact study')
    opts = parser.parse_args()
    labels = CURRENT if opts.current else NOSES if opts.noses else FACES if opts.faces else PROPORTIONS
    opts.dest.mkdir(parents=True, exist_ok=True)
    for name, text in [('portrait', 'Portrait   /   13°'), ('near', 'Close   /   21°'),
                       ('group', 'In the clearing   /   32°'), ('map', 'Map view   /   45°')]:
        if (opts.capture / 'a' / f'{name}.png').is_file():
            still(opts.capture, opts.dest, name, text, labels)
    if (opts.capture / 'a' / 'walk-0000.png').is_file():
        motion(opts.capture, opts.dest, labels)
