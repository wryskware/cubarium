#!/usr/bin/env python3
"""WATER-V2: one labd GPU job. Isolated base (main) and tip builds, base/tip/base timings of
today's water, the tip's screen-water presets beside it, stills sheets and 2x2 MP4 clips.

    run.py prebuild OUT BASE TIP SOURCE   (CPU: both builds, in labd-style snapshot slots)
    run.py run OUT BASE TIP SOURCE        (GPU: captures, compare.txt, timings.txt, sheets, DONE)

OUT gets: base/ tip/ base2/ (each fwc-<res>/ and wrap-<res>/), tip/fwc-3840x2160/motion/*.mp4,
sheets/*.png, compare.txt, timings.txt, summary.txt, DONE (and run/DONE for labd).
"""
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import time
import traceback

MAIN = Path('/home/wrysk/wryskware/cubarium')
FREE_SAVE = MAIN / 'runs/free-water-2026-10-23/world'
FREE_CONFIG = FREE_SAVE.parent / 'fw-config.toml'
TORUS_SAVE = MAIN / 'runs/wrap-core-2026-10-23/torus512/save'
EXAMPLES = ('free_water_capture', 'wrap_capture')
WATERS = ('today', 'calm', 'lake', 'lively')
SIZES = ((1920, 1080), (3840, 2160))
BOLD = '/usr/share/fonts/noto/NotoSans-Bold.ttf'
BAND = 120  # water_motion.rs's BAND
LABELS = {'today': "TODAY'S WATER (traced)", 'calm': 'CALM (screen)', 'lake': 'LAKE (screen)',
          'lively': 'LIVELY (screen)'}


def run(argv, *, cwd=None, env=None, log=None):
    print('+', ' '.join(map(str, argv)), flush=True)
    with open(log, 'w') if log else open(os.devnull, 'w') as stream:
        subprocess.run(list(map(str, argv)), cwd=cwd, env=os.environ | (env or {}),
                       stdout=stream if log else None,
                       stderr=subprocess.STDOUT if log else None, check=True)


def build_worker(out):
    """Inside a snapshot slot at one commit: both captures, their idle sim pools at 4 threads."""
    tree = Path.cwd()
    originals = {}
    try:
        for name in EXAMPLES:
            path = tree / f'crates/cubarium/examples/{name}.rs'
            originals[path] = path.read_bytes()
            path.write_text(path.read_text().replace('SimConfig::with_threads(8)', 'SimConfig::with_threads(4)'))
        argv = ['cargo', 'build', '-j', '4', '--release', '-p', 'cubarium', '--features', 'rtx']
        for name in EXAMPLES:
            argv += ['--example', name]
        run(argv, log=out / 'build.log')
    finally:
        for path, content in originals.items():
            path.write_bytes(content)


def prebuild(out, base, tip, source):
    out.mkdir(parents=True, exist_ok=True)
    inputs = dict(base=base, tip=tip, files={})
    for path in (FREE_SAVE / 'world.bin', FREE_CONFIG, TORUS_SAVE / 'world.bin',
                 source / 'config/desktop/terrarium-512.toml'):
        inputs['files'][str(path)] = hashlib.sha256(path.read_bytes()).hexdigest()
    (out / 'inputs.json').write_text(json.dumps(inputs, indent=2) + '\n')
    for arm, commit in (('tip', tip), ('base', base)):
        dest = out / 'build' / arm
        dest.mkdir(parents=True, exist_ok=True)
        argv = ['python3', source / 'scripts/lab/labkit/snaprun.py', '--repo', source, '--commit', commit,
                '--slots', f'/build/labd/{out.name}-slots/{arm}', '--slot-count', '1',
                '--seed', source / 'target', '--out', dest]
        for name in EXAMPLES:
            argv += ['--artifact', f'{name}=release/examples/{name}']
        argv += ['--', 'python3', Path(__file__).resolve(), 'build-worker', dest]
        run(argv)


def wait_for_vram(mib=16000):
    # Blender holds ~5 GB of the 5090 that labd does not see: wait for room before 4K.
    for _ in range(360):
        rows = subprocess.check_output(['nvidia-smi', '--query-gpu=name,memory.free',
                                        '--format=csv,noheader,nounits'], text=True).splitlines()
        if any('5090' in r.rsplit(',', 1)[0] and int(r.rsplit(',', 1)[1]) >= mib for r in rows):
            return
        time.sleep(10)
    raise RuntimeError(f'no {mib} MiB free on the 5090 within an hour')


def capture(out, source, arm, example, dest, size, env):
    """One capture with `arm`'s build (base2 is base again), retried after an OOM."""
    dest.mkdir(parents=True, exist_ok=True)
    build = out / 'build' / ('tip' if arm == 'tip' else 'base') / 'artifact'
    tree = Path(json.loads((build / 'meta.json').read_text())['tree'])
    free = example == 'free_water_capture'
    config, save = (FREE_CONFIG, FREE_SAVE) if free else (source / 'config/desktop/terrarium-512.toml', TORUS_SAVE)
    argv = [source / 'scripts/run-study.py', '--slot', '1', '--',
            build / example, dest, config, save, *map(str, size)]
    for attempt in range(1, 4):
        if size[1] >= 2160:
            wait_for_vram()
        log = dest / f'run-{attempt}.log'
        try:
            run(argv, cwd=tree, env=env, log=log)
            return
        except subprocess.CalledProcessError:
            text = log.read_text(errors='replace').lower()
            if attempt == 3 or not any(s in text for s in ('out of memory', 'outofmemory', 'allocation failed')):
                raise
            print(f'{dest}: out of memory; retrying after free-VRAM admission', flush=True)


def labels_png(path):
    from PIL import Image, ImageDraw, ImageFont
    w, h = 3840, 2 * (BAND + 1080)
    img = Image.new('RGBA', (w, h), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    font = ImageFont.truetype(BOLD, 80)
    for i, water in enumerate(WATERS):
        x, y = (i % 2) * 1920, (i // 2) * (BAND + 1080)
        d.rectangle([x, y, x + 1919, y + BAND - 1], fill=(18, 18, 24, 255))
        d.text((x + 36, y + 14), LABELS[water], font=font, fill=(255, 230, 120, 255))
    img.save(path)


def metrics(a, b):
    import numpy as np
    diff = np.abs(a.astype(np.int16) - b.astype(np.int16))
    changed = np.any(diff != 0, axis=2)
    ys, xs = np.nonzero(changed)
    bbox = None if not len(xs) else [int(xs.min()), int(ys.min()), int(xs.max()) + 1, int(ys.max()) + 1]
    return diff, dict(pixels=int(changed.sum()), max=int(diff.max()), mean=float(diff.mean()), bbox=bbox)


def load(path):
    import numpy as np
    from PIL import Image
    return np.asarray(Image.open(path).convert('RGB'))


def diff_sheet(path, title, a, b, diff):
    """main | tip | difference x4 of the 640x360 crop with the most change, 2x, header band."""
    import numpy as np
    from PIL import Image, ImageDraw, ImageFont
    h, w = a.shape[:2]
    cw, ch = min(640, w), min(360, h)
    heat = diff.sum(axis=2, dtype=np.int64)
    integral = np.pad(heat.cumsum(0).cumsum(1), ((1, 0), (1, 0)))
    sums = integral[ch:, cw:] - integral[:-ch, cw:] - integral[ch:, :-cw] + integral[:-ch, :-cw]
    y, x = np.unravel_index(sums.argmax(), sums.shape)
    crops = [a[y:y + ch, x:x + cw], b[y:y + ch, x:x + cw], np.clip(diff[y:y + ch, x:x + cw] * 4, 0, 255).astype(np.uint8)]
    sheet = Image.new('RGB', (3 * 2 * cw, BAND + 2 * ch), (18, 18, 24))
    d = ImageDraw.Draw(sheet)
    d.text((24, 20), f'{title}: MAIN | TIP (today) | DIFF x4  (crop {x},{y})', font=ImageFont.truetype(BOLD, 60), fill=(240, 240, 240))
    for i, c in enumerate(crops):
        sheet.paste(Image.fromarray(c).resize((2 * cw, 2 * ch), Image.NEAREST), (i * 2 * cw, BAND))
    sheet.save(path)


def grid_sheet(path, title, panels):
    """Four 4K panels (today, calm, lake, lively) at half size, 2x2, a label band a row."""
    from PIL import Image, ImageDraw, ImageFont
    big, mid = ImageFont.truetype(BOLD, 64), ImageFont.truetype(BOLD, 56)
    sheet = Image.new('RGB', (3840, BAND + 2 * (BAND + 1080)), (18, 18, 24))
    d = ImageDraw.Draw(sheet)
    d.text((24, 22), title, font=big, fill=(240, 240, 240))
    for i, (water, p) in enumerate(panels):
        x, y = (i % 2) * 1920, BAND + (i // 2) * (BAND + 1080)
        d.text((x + 24, y + 26), LABELS[water], font=mid, fill=(255, 230, 120))
        sheet.paste(Image.open(p).convert('RGB').resize((1920, 1080), Image.LANCZOS), (x, y + BAND))
    sheet.save(path)


FWC = re.compile(r'^time (\w+)(?: (\w+))? \(zoom [^)]*\): frame ([\d.]+) ms: primary [\d.]+, water ([\d.]+) '
                 r'\(build ([\d.-]+), raster ([\d.-]+), shade ([\d.-]+), extra ([\d.-]+), listed (\d+) px\)')
WRAP = re.compile(r'^(\w+) (torus|ring)(?: (\w+))? \(zoom [^)]*\): frame ([\d.]+) ms = .*?\+ water ([\d.]+) '
                  r'\[raster ([\d.]+)(?:, shade ([\d.-]+))?, extra ([\d.]+)\]')


def timings(out):
    rows = ['WATER-V2 GPU ms (RTX 5090, medians of 5 after 2; today base/tip/base, presets tip only).',
            'fwc: water = build + raster + tiles&screen-or-shade + extra; wrap: raster includes the build.', '']
    for w, h in SIZES:
        res = f'{w}x{h}'
        for arm in ('base', 'tip', 'base2'):
            text = (out / arm / f'fwc-{res}' / 'times.txt')
            for line in text.read_text().splitlines() if text.exists() else []:
                m = FWC.match(line)
                if m:
                    view, water, frame, total, build, raster, shade, extra, listed = m.groups()
                    rows.append(f'{res} fwc {view:5} {arm:5} {water or "today":6}: water {total} (build {build}, raster {raster}, '
                                f'tiles+shade/screen {shade}, extra {extra}, listed {listed} px), frame {frame}')
            text = out / arm / f'wrap-{res}' / 'wrap.txt'
            for line in text.read_text().splitlines() if text.exists() else []:
                m = WRAP.match(line)
                if m:
                    view, side, water, frame, total, raster, shade, extra = m.groups()
                    shade = shade if shade is not None else f'{float(total) - float(raster) - float(extra):.2f}'
                    rows.append(f'{res} wrap {view:7} {side:5} {arm:5} {water or "today":6}: water {total} (raster {raster}, '
                                f'tiles+shade/screen {shade}, extra {extra}), frame {frame}')
        rows.append('')
    (out / 'timings.txt').write_text('\n'.join(rows) + '\n')


def compare(out):
    lines = ['Today\'s water, main (base) vs tip with the default switch, and base vs base2 (noise).',
             'Per panel: IDENTICAL, or DIFFER with pixels changed, max and mean channel difference (0..255), bbox.']
    (out / 'sheets').mkdir(exist_ok=True)
    for w, h in SIZES:
        res = f'{w}x{h}'
        base = out / 'base' / f'fwc-{res}' / 'frames'
        for png in sorted(base.glob('*.png')) if base.exists() else []:
            a = load(png)
            for other, path in (('tip', out / 'tip' / f'fwc-{res}' / 'frames' / f'{png.stem}-today.png'),
                                ('base2', out / 'base2' / f'fwc-{res}' / 'frames' / png.name)):
                if not path.exists():
                    lines.append(f'{res} fwc {png.stem} base vs {other}: MISSING')
                    continue
                b = load(path)
                diff, s = metrics(a, b)
                if s['pixels'] == 0:
                    lines.append(f'{res} fwc {png.stem} base vs {other}: IDENTICAL')
                else:
                    lines.append(f'{res} fwc {png.stem} base vs {other}: DIFFER {s["pixels"]} px, max {s["max"]}, '
                                 f'mean {s["mean"]:.5f}, bbox {s["bbox"]}')
                    if other == 'tip':
                        diff_sheet(out / 'sheets' / f'today-diff-{res}-{png.stem}.png', f'{res} {png.stem}', a, b, diff)
        base = out / 'base' / f'wrap-{res}' / 'panels'
        for png in sorted(base.glob('*.png')) if base.exists() else []:
            if png.stem.startswith('partial'):
                continue
            a = load(png)
            for other, path in (('tip', out / 'tip' / f'wrap-{res}' / 'panels' / f'{png.stem}-today.png'),
                                ('base2', out / 'base2' / f'wrap-{res}' / 'panels' / png.name)):
                if not path.exists():
                    lines.append(f'{res} wrap {png.stem} base vs {other}: MISSING')
                    continue
                diff, s = metrics(a, load(path))
                verdict = 'IDENTICAL' if s['pixels'] == 0 else (f'DIFFER {s["pixels"]} px, max {s["max"]}, '
                                                                 f'mean {s["mean"]:.5f}, bbox {s["bbox"]}')
                lines.append(f'{res} wrap {png.stem} base vs {other}: {verdict}')
    (out / 'compare.txt').write_text('\n'.join(lines) + '\n')


def sheets(out):
    res = '3840x2160'
    frames = out / 'tip' / f'fwc-{res}' / 'frames'
    for view in ('whole', 'half', 'lake', 'low'):
        for phase in ('p0', 'p1'):
            panels = [(wt, frames / f'{view}-{phase}-{wt}.png') for wt in WATERS]
            if all(p.exists() for _, p in panels):
                grid_sheet(out / 'sheets' / f'fwc-{view}-{phase}.png', f'Free camera, {view} ({phase}), 4K: today vs the three screen-water presets', panels)
    panels_dir = out / 'tip' / f'wrap-{res}' / 'panels'
    for view in ('normal', 'whole'):
        for side in ('torus', 'ring'):
            panels = [(wt, panels_dir / f'{view}-{side}-{wt}.png') for wt in WATERS]
            if all(p.exists() for _, p in panels):
                grid_sheet(out / 'sheets' / f'wrap-{view}-{side}.png', f'512 world as a {side}, {view}, 4K: today vs the presets', panels)


def main(out, base, tip, source):
    out.mkdir(parents=True, exist_ok=True)
    labels = out / 'labels.png'
    labels_png(labels)
    waters = ','.join(WATERS)
    failures = []

    def step(name, fn):
        try:
            fn()
        except Exception:  # keep going: a later step's output may still answer the question
            failures.append(f'{name}:\n{traceback.format_exc()}')
            print(failures[-1], flush=True)

    for w, h in SIZES:
        res = f'{w}x{h}'
        tip_env = {'FWC_WATERS': waters}
        if h >= 2160:
            tip_env |= {'FWC_MOTION': 'pan,close,zoom,rain', 'FWC_MOTION_FRAMES': '180', 'FWC_MOTION_LABELS': str(labels)}
        for arm, env in (('base', {}), ('tip', tip_env), ('base2', {})):
            step(f'fwc {arm} {res}', lambda arm=arm, env=env: capture(out, source, arm, 'free_water_capture', out / arm / f'fwc-{res}', (w, h), env))
        for arm, env in (('base', {}), ('tip', {'WRAP_WATERS': waters}), ('base2', {})):
            step(f'wrap {arm} {res}', lambda arm=arm, env=env: capture(out, source, arm, 'wrap_capture', out / arm / f'wrap-{res}', (w, h), env))
    step('timings', lambda: timings(out))
    step('compare', lambda: compare(out))
    step('sheets', lambda: sheets(out))
    motion = out / 'tip' / 'fwc-3840x2160' / 'motion'
    summary = [f'WATER-V2 job: base {base}, tip {tip}', f'clips: {sorted(p.name for p in motion.glob("*.mp4")) if motion.exists() else []}',
               f'sheets: {sorted(p.name for p in (out / "sheets").glob("*.png")) if (out / "sheets").exists() else []}',
               f'failures: {len(failures)}', *failures]
    (out / 'summary.txt').write_text('\n'.join(summary) + '\n')
    # The binaries are rebuilt from the commits on demand; the slots under /build/labd keep them.
    shutil.rmtree(out / 'build' / 'tip' / 'artifact', ignore_errors=True)
    shutil.rmtree(out / 'build' / 'base' / 'artifact', ignore_errors=True)
    if failures:
        (out / 'FAILED').write_text('\n'.join(failures) + '\n')
        sys.exit(1)
    (out / 'DONE').write_text('water-v2 captures, timings, compare and clips complete\n')
    if os.environ.get('LABD_OUT'):
        Path(os.environ['LABD_OUT'], 'DONE').write_text('water-v2 complete\n')
    (out / 'run').mkdir(exist_ok=True)
    (out / 'run' / 'DONE').write_text('water-v2 complete\n')


if __name__ == '__main__':
    if sys.argv[1] == 'build-worker':
        build_worker(Path(sys.argv[2]))
    elif sys.argv[1] == 'prebuild':
        prebuild(Path(sys.argv[2]), sys.argv[3], sys.argv[4], Path(sys.argv[5]))
    elif sys.argv[1] == 'run':
        main(Path(sys.argv[2]), sys.argv[3], sys.argv[4], Path(sys.argv[5]))
    else:
        raise SystemExit(__doc__)
