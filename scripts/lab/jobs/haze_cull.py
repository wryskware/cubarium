#!/usr/bin/env python3
"""HAZE-CULL: one headless labd job, CPU counts then paired captures and timings."""
import csv
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import time

REPO = Path(__file__).resolve().parents[3]
OUT = Path('/home/wrysk/wryskware/cubarium/runs/haze-cull-2026-10-25')
MAIN = Path('/home/wrysk/wryskware/cubarium')
SAVE = MAIN / 'runs/wrap-core-2026-10-23/torus512/save'
FW_SAVE = MAIN / 'runs/free-water-2026-10-23/world'
FW_CONFIG = FW_SAVE.parent / 'fw-config.toml'
EXAMPLES = ('haze_capture', 'wrap_capture', 'free_water_capture')
RESOLUTIONS = (('1080p', 1920, 1080), ('4k', 3840, 2160))


def run(argv, *, cwd=None, log=None, seconds=270):
    print('+', ' '.join(map(str, argv)), flush=True)
    with open(log, 'w') if log else open(os.devnull, 'w') as stream:
        return subprocess.run(['timeout', str(seconds), *map(str, argv)], cwd=cwd,
                              stdout=stream if log else None,
                              stderr=subprocess.STDOUT if log else None, check=True)


def source(commit, path):
    return subprocess.check_output(['git', '-C', str(REPO), 'show', f'{commit}:{path}']).decode()


def build_worker(arm, tip):
    """Executed by snaprun in a leased snapshot, never in the live worktree."""
    tree = Path.cwd()
    if tree.resolve() == REPO.resolve() or tree.resolve() == MAIN.resolve():
        raise ValueError('build worker needs an isolated snapshot')
    mesh = 'crates/cubarium-gpu/src/wgpu_backend/mesh_core.rs'
    if arm == 'base':
        instrumented = source(tip, mesh)
        original = instrumented.replace('    last_cull_ms: f64,\n', '')
        original = original.replace('            last_cull_ms: 0.0,\n', '')
        original = original.replace('        self.last_cull_ms = cull_ms;\n', '')
        original = original.replace(
            "    /// CPU time spent constructing the last frame's mesh draw list, excluding upload.\n"
            '    pub fn last_cull_ms(&self) -> f64 {\n'
            '        self.last_cull_ms\n    }\n\n', '')
        if original != (tree / mesh).read_text():
            raise ValueError('baseline overlay must add only CPU timing instrumentation')
        (tree / mesh).write_text(instrumented)
    for name in EXAMPLES:
        path = f'crates/cubarium/examples/{name}.rs'
        text = source(tip, path).replace('SimConfig::with_threads(8)', 'SimConfig::with_threads(4)')
        if name != 'haze_capture':
            # Identical timing-only harness on both commits, around the existing draw-list timer.
            text = text.replace('    for i in 0..7 {',
                                '    let mut culls = Vec::new();\n    for i in 0..7 {')
            text = text.replace('            all.push(t);',
                                '            all.push(t);\n'
                                '            culls.push(core.meshes().map_or(0.0, |mesh| mesh.last_cull_ms()));')
            text = text.replace('    Ok((last, t))',
                                '    eprintln!("CPU_CULL_MS {:.6}", median(culls));\n    Ok((last, t))')
            if 'CPU_CULL_MS' not in text:
                raise ValueError(f'no timing instrumentation in {name}')
        (tree / path).write_text(text)
    argv = ['cargo', 'build', '--release', '-p', 'cubarium', '--features', 'rtx']
    for name in EXAMPLES:
        argv += ['--example', name]
    # A timed-out compiler can resume its cache; never retry a compiler error.
    for attempt in range(3):
        try:
            run(argv)
            break
        except subprocess.CalledProcessError as error:
            if error.returncode != 124 or attempt == 2:
                raise


def prepare(base, tip):
    OUT.mkdir(parents=True, exist_ok=True)
    config = 'config/desktop/terrarium-512.toml'
    if source(base, config) != source(tip, config):
        raise ValueError('paired torus configs differ')
    (OUT / 'torus.toml').write_text(source(tip, config))
    inputs = {'base': base, 'tip': tip, 'save': str(SAVE), 'fw_save': str(FW_SAVE),
              'fw_config': str(FW_CONFIG), 'order': ['base', 'tip', 'base2'], 'msaa': 4}
    for path in (SAVE / 'world.bin', FW_SAVE / 'world.bin', FW_CONFIG, OUT / 'torus.toml'):
        digest = hashlib.sha256()
        with path.open('rb') as stream:
            for block in iter(lambda: stream.read(1 << 20), b''):
                digest.update(block)
        inputs[str(path)] = digest.hexdigest()
    (OUT / 'inputs.json').write_text(json.dumps(inputs, indent=2) + '\n')
    for arm, commit in [('base', base), ('tip', tip)]:
        build_out = OUT / 'build' / arm
        args = ['python3', REPO / 'scripts/lab/labkit/snaprun.py', '--repo', REPO,
                '--commit', commit, '--slots', f'/build/labd/haze-cull-2026-10-25-slots/{arm}',
                '--slot-count', '1', '--seed', REPO / 'target', '--out', build_out]
        for name in EXAMPLES:
            args += ['--artifact', f'{name}=release/examples/{name}']
        args += ['--', 'python3', Path(__file__).resolve(), 'build-worker', arm, tip]
        # Compilation is in prebuild, before the job acquires any GPU reservation.
        run(args, log=OUT / f'build-{arm}.log', seconds=1200)
    # No device is created in laps mode. Measure before the GPU phase.
    for res, w, h in RESOLUTIONS:
        run([OUT / 'build/tip/artifact/haze_capture', OUT / f'cpu-{res}',
             OUT / 'torus.toml', SAVE, w, h, 'laps'], log=OUT / f'cpu-{res}.txt')


def wait_free():
    # The worker waits inside its single admitted job; the submitting agent never waits.
    for _ in range(360):
        rows = subprocess.check_output(
            ['nvidia-smi', '--query-gpu=name,memory.free', '--format=csv,noheader,nounits'],
            text=True, timeout=10).splitlines()
        for row in rows:
            name, free = row.rsplit(',', 1)
            if '5090' in name and int(free.strip()) >= 16000:
                return
        time.sleep(10)
    raise RuntimeError('5090 did not have 16000 MiB free within one hour')


def capture(arm, res, w, h, example, *, motion=False):
    binary_arm = 'base' if arm == 'base2' else arm
    target = OUT / res / arm / ('motion' if motion else example)
    target.mkdir(parents=True, exist_ok=True)
    config, save = (FW_CONFIG, FW_SAVE) if example == 'free_water_capture' else (OUT / 'torus.toml', SAVE)
    command = [REPO / 'scripts/hidden.sh', REPO / 'scripts/run-study.py', '--slot', '1', '--',
               OUT / 'build' / binary_arm / 'artifact' / example, target, config, save, w, h]
    if example == 'haze_capture':
        command += ['motion' if motion else 'cull']
    for attempt in range(3):
        if res == '4k':
            wait_free()
        log = target / f'attempt-{attempt + 1}.log'
        try:
            run(command, log=log)
            break
        except subprocess.CalledProcessError:
            message = log.read_text().lower()
            if attempt == 2 or not any(s in message for s in ('out of memory', 'outofmemory', 'allocation failed')):
                raise
    return target


def sheet(left, right, delta, path, label, bbox):
    from PIL import Image, ImageDraw, ImageFont
    import numpy as np
    font = ImageFont.truetype('/usr/share/fonts/TTF/DejaVuSans.ttf', 28)
    # Locate the most changed 320x180 region, then magnify it exactly 2x.
    score = delta.max(axis=2).astype('uint64')
    integral = np.pad(score.cumsum(0).cumsum(1), ((1, 0), (1, 0)))
    height, width = score.shape
    cw, ch = min(320, width), min(180, height)
    sums = integral[ch:, cw:] - integral[:-ch, cw:] - integral[ch:, :-cw] + integral[:-ch, :-cw]
    y, x = np.unravel_index(sums.argmax(), sums.shape)
    crop = (int(x), int(y), int(x + cw), int(y + ch))
    canvas = Image.new('RGB', (1920, 600), '#15191e')
    draw = ImageDraw.Draw(canvas)
    draw.text((24, 16), label, font=font, fill='white')
    draw.text((24, 56), f'2x crop {crop}; full change bbox {bbox}', font=font, fill='white')
    diff_image = Image.fromarray(np.minimum(delta.astype('uint16') * 4, 255).astype('uint8'))
    right_title = 'main repeat' if 'main-vs-base2' in label else 'tip'
    for i, (title, picture) in enumerate([('main', left), (right_title, right), ('difference x4', diff_image)]):
        draw.text((i * 640 + 24, 118), title, font=font, fill='white')
        canvas.paste(picture.crop(crop).resize((cw * 2, ch * 2), Image.Resampling.NEAREST), (i * 640, 180))
    path.parent.mkdir(parents=True, exist_ok=True)
    canvas.save(path)


def compare():
    import numpy as np
    from PIL import Image
    lines = []
    for res, w, h in RESOLUTIONS:
        for group, images in [('haze_capture', 'panels'), ('wrap_capture', 'panels'), ('free_water_capture', 'frames')]:
            root = OUT / res
            names = sorted(p.name for p in (root / 'base' / group / images).glob('*.png'))
            if not names:
                raise ValueError(f'no panels: {res}/{group}')
            for arm in ('tip', 'base2'):
                actual = sorted(p.name for p in (root / arm / group / images).glob('*.png'))
                if names != actual:
                    raise ValueError(f'image set mismatch: {res}/{arm}/{group}')
            for name in names:
                left = Image.open(root / 'base' / group / images / name).convert('RGB')
                if left.size != (w, h):
                    raise ValueError(f'unexpected dimensions: {res}/{group}/{name}')
                a = np.asarray(left, dtype='int16')
                for arm in ('tip', 'base2'):
                    right = Image.open(root / arm / group / images / name).convert('RGB')
                    if right.size != left.size:
                        raise ValueError('capture dimension mismatch')
                    diff = np.abs(a - np.asarray(right, dtype='int16')).astype('uint8')
                    ys, xs = np.nonzero(diff.max(axis=2))
                    count = len(xs)
                    bbox = None if not count else (int(xs.min()), int(ys.min()), int(xs.max() + 1), int(ys.max() + 1))
                    label = f'{res}/{group}/{name} main-vs-{arm}'
                    lines.append(f'{label}: {"DIFFER" if count else "IDENTICAL"} pixels={count} '
                                 f'max={diff.max()} mean={diff.mean():.8f}/255 bbox={bbox}')
                    if count:
                        sheet(left, right, diff, OUT / 'sheets' / res / group / f'{arm}-{name}', label, bbox)
    (OUT / 'compare.txt').write_text('\n'.join(lines) + '\n')


def collect_timings():
    lines = ['Base / tip / base2 order; GPU frame, mesh and water raster; CPU draw-list cull.',
             'GPU process-to-process variation is indicative; wrap base2 captures measure repeatability.']
    for res, _, _ in RESOLUTIONS:
        cpu = {row['view']: row for row in csv.DictReader((OUT / f'cpu-{res}/laps.csv').open())}
        for arm in ('base', 'tip', 'base2'):
            for example, report in [('haze_capture', 'haze.txt'), ('wrap_capture', 'wrap.txt'), ('free_water_capture', 'times.txt')]:
                root = OUT / res / arm / example
                lines += [f'\n{res} {arm} {example}', (root / report).read_text()]
                if example == 'haze_capture':
                    rows = list(csv.DictReader((root / 'timing.csv').open()))
                    for row in rows:
                        expected = cpu[row['view']]
                        expected_after = expected['laps_after'] if arm == 'tip' else expected['laps_before']
                        if (row['laps_before'], row['laps_after']) != (expected['laps_before'], expected_after):
                            raise ValueError(f'CPU counts disagree with RenderCore::haze_lap_counts: {res} {arm} {row}')
                    lines += [(root / 'timing.csv').read_text()]
                else:
                    log = sorted(root.glob('attempt-*.log'))[-1].read_text()
                    # Each CPU median immediately precedes the matching view's GPU report.
                    lines += ['CPU cull medians with following view labels:',
                              '\n'.join(line for line in log.splitlines() if 'CPU_CULL_MS' in line or 'frame ' in line or '(zoom ' in line)]
    (OUT / 'timings.txt').write_text('\n'.join(lines) + '\n')


def gpu():
    for res, w, h in RESOLUTIONS:
        for arm in ('base', 'tip', 'base2'):
            for example in EXAMPLES:
                capture(arm, res, w, h, example)
    compare()
    collect_timings()
    for arm in ('base', 'tip'):
        root = capture(arm, '1080p', 1920, 1080, 'haze_capture', motion=True)
        for directory in root.iterdir():
            if directory.is_dir() and list(directory.glob('*.png')):
                run(['ffmpeg', '-y', '-loglevel', 'error', '-framerate', '24', '-i', directory / '%03d.png',
                     '-c:v', 'libx264', '-pix_fmt', 'yuv444p', '-crf', '12', root / f'{directory.name}.mp4'])
                shutil.rmtree(directory)  # Only these task-owned intermediate frames.
    for name in ('normal-play', 'mid-far', 'full-down', 'far-horizon'):
        run(['ffmpeg', '-y', '-loglevel', 'error', '-i', OUT / f'1080p/base/motion/{name}.mp4',
             '-i', OUT / f'1080p/tip/motion/{name}.mp4', '-filter_complex',
             "[0:v]drawtext=text='main':x=24:y=24:fontsize=36:fontcolor=white:box=1:boxcolor=black[a];"
             "[1:v]drawtext=text='tip':x=24:y=24:fontsize=36:fontcolor=white:box=1:boxcolor=black[b];[a][b]hstack=inputs=2[v]",
             '-map', '[v]', '-c:v', 'libx264', '-pix_fmt', 'yuv444p', '-crf', '12', OUT / f'{name}-motion.mp4'])
    (OUT / 'DONE').write_text('CPU counts, base/tip/base captures, timings, diffs, sheets and motion complete\n')
    (OUT / 'run').mkdir(exist_ok=True)
    (OUT / 'run/DONE').write_text('HAZE-CULL verification complete\n')


if __name__ == '__main__':
    if sys.argv[1] == 'prepare':
        prepare(sys.argv[2], sys.argv[3])
    elif sys.argv[1] == 'build-worker':
        build_worker(sys.argv[2], sys.argv[3])
    elif sys.argv[1] == 'gpu':
        gpu()
    else:
        raise SystemExit('expected prepare BASE TIP, build-worker ARM TIP, or gpu')
