#!/usr/bin/env python3
"""Compare two built feed_capture examples, using the same saved world and cameras.

Build the example against each revision (cargo build -p cubarium --release
--example feed_capture --features rtx). No build is performed here. Example:
  timeout 270 python3 scripts/render-feed/side_by_side.py OLD NEW SAVE --tick T \
      --cameras near far low cave --out OUT
Use --camera-file for scene-specific forest/cave foci (see feed_capture --help).
The cave keeps the save's day/night: use a night save for the night comparison.
--seconds 10 adds a paused-world orbit, encoded at --fps in real time; rendering
it can take longer than playback. Simulation events require a saved event state.
Pillow is required; MP4s also require ffmpeg with libx264. Run large captures via labd.
Texel/pixel differences are diagnostics and never determine the exit status.
"""
import argparse
import json
import math
import os
from pathlib import Path
import subprocess

from PIL import Image, ImageChops, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parents[2]


def run(command, **kwargs):
    subprocess.run(['timeout', '270', *map(str, command)], check=True, **kwargs)


def header(width, height, labels):
    band = Image.new('RGB', (width * 2, height), '#111827')
    draw = ImageDraw.Draw(band)
    for i, label in enumerate(labels):
        # TrueType remains readable on the full-size sheets, including narrow captures.
        size = min(40, max(18, width // 22))
        while True:
            font = ImageFont.truetype('DejaVuSans.ttf', size)
            if draw.textbbox((0, 0), label, font=font)[2] <= width - 24 or size <= 12:
                break
            size -= 1
        draw.text((i * width + 12, 12), label, fill='white', font=font)
    return band


def sheet(left, right, destination, labels, detail):
    with Image.open(left) as a, Image.open(right) as b:
        if a.size != b.size:
            raise ValueError(f'image sizes differ: {a.size} / {b.size}')
        a, b = a.convert('RGB'), b.convert('RGB')
        w, h = a.size
        band = header(w, 100, labels)
        draw = ImageDraw.Draw(band)
        font = ImageFont.truetype('DejaVuSans.ttf', min(24, max(14, w // 35)))
        draw.text((12, 64), detail, fill='#cbd5e1', font=font)
        result = Image.new('RGB', (2 * w, h + band.height))
        result.paste(band, (0, 0))
        result.paste(a, (0, band.height))
        result.paste(b, (w, band.height))
        result.save(destination)
        diff = ImageChops.difference(a, b)
        maximum = ImageChops.lighter(ImageChops.lighter(diff.getchannel('R'), diff.getchannel('G')), diff.getchannel('B'))
        changed = w * h - maximum.histogram()[0]
        # Amplification is labelled and never alters the comparison pictures.
        diff.point(lambda value: min(255, value * 8)).save(destination.with_name(destination.stem + '-diff-x8.png'))
        return {'pixels': w * h, 'differing_pixels': changed}


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('old', type=Path, help='built feed_capture example for the old revision')
    parser.add_argument('new', type=Path, help='built feed_capture example for the new revision')
    parser.add_argument('save', type=Path)
    parser.add_argument('--tick', type=int, required=True, help='absolute tick; cannot precede the save')
    parser.add_argument('--config', type=Path, default=ROOT / 'config/desktop/terrarium-wide.toml')
    parser.add_argument('--cameras', nargs='+', default=['near', 'far', 'low', 'cave'])
    parser.add_argument('--camera-file', type=Path, help='JSON map of named camera settings shared by both arms')
    parser.add_argument('--out', type=Path, required=True, help='a new output directory')
    parser.add_argument('--old-label', default='main: CPU compose')
    parser.add_argument('--new-label', default='feed: GPU world')
    parser.add_argument('--width', type=int, default=1280)
    parser.add_argument('--height', type=int, default=720)
    parser.add_argument('--seconds', type=float, default=0, help='optional orbit duration in playback seconds')
    parser.add_argument('--fps', type=int, default=30)
    parser.add_argument('--orbit-degrees', type=float, default=120)
    parser.add_argument('--first', type=int, default=20, help='maximum differing texels to describe')
    parser.add_argument('--threads', type=int, default=4)
    args = parser.parse_args()
    if (args.tick < 0 or min(args.width, args.height, args.fps, args.threads) <= 0
            or not 0 <= args.seconds <= 30 or args.first < 0 or not math.isfinite(args.orbit_degrees)):
        parser.error('tick/first must be nonnegative, dimensions/fps/threads positive, seconds in [0, 30]')
    if len(set(args.cameras)) != len(args.cameras):
        parser.error('camera names must be unique')
    for name in args.cameras:
        if not name or any(c not in 'abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_-' for c in name):
            parser.error('camera names may contain only letters, digits, underscores and hyphens')
    args.old, args.new, args.save = args.old.resolve(), args.new.resolve(), args.save.resolve()
    args.config = args.config.resolve()
    if args.camera_file:
        args.camera_file = args.camera_file.resolve()
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=False)
    frames = max(1, round(args.seconds * args.fps))
    commands = []
    manifests = []
    # Offscreen creation is also guaranteed by the example's only accepted target.
    env = {k: v for k, v in os.environ.items() if k not in ('DISPLAY', 'WAYLAND_DISPLAY')}
    for slot, (name, binary) in enumerate([('old', args.old), ('new', args.new)]):
        arm = out / name
        command = [ROOT / 'scripts/run-study.py', '--slot', str(slot), '--', binary,
                   '--gpu-target', 'headless', '--gpu-capture', arm,
                   '--config', args.config, '--save', args.save, '--tick', str(args.tick),
                   '--cameras', ','.join(args.cameras), '--width', str(args.width),
                   '--height', str(args.height), '--frames', str(frames), '--fps', str(args.fps),
                   '--orbit-degrees', str(args.orbit_degrees), '--threads', str(args.threads),
                   '--texel-diff', '--first', str(args.first)]
        if args.camera_file:
            command += ['--camera-file', args.camera_file]
        commands.append(list(map(str, command)))
        with (out / f'{name}.log').open('w') as log:
            run(command, cwd=ROOT, env=env, stdout=log, stderr=subprocess.STDOUT)
        manifests.append(json.loads((arm / 'capture.json').read_text()))
    for key in ('tick', 'dimensions', 'cameras', 'frames', 'fps'):
        if manifests[0][key] != manifests[1][key]:
            raise ValueError(f'capture settings differ: {key}')
    if manifests[0]['tick'] != args.tick:
        raise ValueError('capture did not reach the requested tick')
    report = {'diagnostic_only': True, 'tick': args.tick, 'commands': commands, 'pictures': {}}
    for camera in args.cameras:
        left, right = [out / arm / camera / '000000.png' for arm in ('old', 'new')]
        dest = out / f'{camera}.png'
        report['pictures'][camera] = sheet(left, right, dest, [args.old_label, args.new_label], f'{camera} | tick {args.tick}')
        if args.seconds > 0:
            with Image.open(left) as image:
                w = image.width
            band = header(w, 100, [args.old_label, args.new_label])
            band_path = out / f'{camera}-header.png'
            band.save(band_path)
            graph = '[0:v]format=rgb24[a];[1:v]format=rgb24[b];[a][b]hstack=inputs=2[pair];[2:v][pair]vstack=inputs=2,format=yuv444p[v]'
            command = ['ffmpeg', '-hide_banner', '-loglevel', 'error', '-nostdin',
                       '-framerate', str(args.fps), '-i', out / 'old' / camera / '%06d.png',
                       '-framerate', str(args.fps), '-i', out / 'new' / camera / '%06d.png',
                       '-loop', '1', '-framerate', str(args.fps), '-i', band_path,
                       '-filter_complex_threads', '1', '-filter_complex', graph, '-map', '[v]',
                       '-frames:v', str(frames), '-r', str(args.fps), '-c:v', 'libx264',
                       '-threads', str(args.threads), '-pix_fmt', 'yuv444p', '-crf', '12',
                       out / f'{camera}.mp4']
            run(command, env=env)
    with (out / 'texel-diff.json').open('w') as log:
        run([args.new, '--diff-files', out / 'old/gpu.texels', out / 'new/gpu.texels',
             '--first', str(args.first)], env=env, stdout=log)
    report['texels'] = json.loads((out / 'texel-diff.json').read_text())
    (out / 'comparison.json').write_text(json.dumps(report, indent=2) + '\n')
    print(json.dumps({'out': str(out), 'pictures': report['pictures'],
                      'differing_texels': report['texels']['differing_cells'], 'diagnostic_only': True}))


if __name__ == '__main__':
    main()
