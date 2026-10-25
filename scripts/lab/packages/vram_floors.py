#!/usr/bin/env python3
"""VRAM-FLOORS: one labd prebuild/shared-GPU job; no live checkout builds."""
import argparse
import csv
import hashlib
import json
import os
from pathlib import Path
import subprocess
import time

MAIN = Path('/home/wrysk/wryskware/cubarium')
OUT = MAIN / 'runs/vram-floors-2026-10-25'
CACHE = Path('/build/labd/vram-floors-2026-10-25')
FREE_SAVE = MAIN / 'runs/free-water-2026-10-23/world'
FREE_CONFIG = FREE_SAVE.parent / 'fw-config.toml'
WRAP_SAVE = MAIN / 'runs/wrap-core-2026-10-23/torus512/save'
MODELS = MAIN / 'art/gen/runs/fine-voxel-2026-10-23/models'
RIG = MAIN / 'art/gen/runs/frondgrazer-rig-2026-10-24/rig'
EXAMPLES = ('fine_voxel_capture', 'free_water_capture', 'wrap_capture')
TESTS = ('test(/floor_storage_follows_the_traced_consumer/) | '
         'test(/screen_water_keeps_small_buffers_and_switching_to_traced_grows_before_drawing/) | '
         'test(/mesh_shaders_validate/)')


def run(argv, *, cwd=None, log=None, env=None, seconds=1800):
    print('+', ' '.join(map(str, argv)), flush=True)
    with open(log, 'w') if log else open(os.devnull, 'w') as stream:
        subprocess.run(list(map(str, argv)), cwd=cwd, env=env, check=True,
                       timeout=seconds, stdout=stream if log else None,
                       stderr=subprocess.STDOUT if log else None)


def snap(source, arm, commit, command, artifacts=False, log=None):
    argv = ['python3', source / 'scripts/lab/labkit/snaprun.py', '--repo', source,
            '--commit', commit, '--slots', CACHE / arm / 'slots', '--slot-count', '1',
            '--slot-wait-s', '0', '--seed', source / 'target', '--out', CACHE / arm]
    if artifacts:
        for example in EXAMPLES:
            argv += ['--artifact', f'{example}=release/examples/{example}']
    run([*argv, '--', *command], seconds=3600, log=log)


def worker(arm):
    # Bound the save loader's independent pools on both arms, only in a leased snapshot.
    paths = [Path(f'crates/cubarium/examples/{name}.rs') for name in ('free_water_capture', 'wrap_capture')]
    originals = {p: p.read_bytes() for p in paths}
    try:
        for path, original in originals.items():
            path.write_text(original.decode().replace('SimConfig::with_threads(8)', 'SimConfig::with_threads(4)'))
        argv = ['cargo', 'build', '--release', '-p', 'cubarium', '--features', 'rtx']
        for example in EXAMPLES:
            argv += ['--example', example]
        run(argv, log=OUT / f'{arm}-build.log')
    finally:
        for path, original in originals.items():
            path.write_bytes(original)
    if arm == 'tip':
        run(['cargo', 'nextest', 'run', '--no-run', '-p', 'cubarium-gpu',
             '--features', 'rtx', '-E', TESTS], log=OUT / 'tests-build.log')


def prebuild(source, base, tip):
    OUT.mkdir(parents=True, exist_ok=True)
    cfg = 'config/desktop/terrarium-512.toml'
    config = subprocess.check_output(['git', '-C', source, 'show', f'{base}:{cfg}'])
    if config != subprocess.check_output(['git', '-C', source, 'show', f'{tip}:{cfg}']):
        raise ValueError('app configurations differ')
    (OUT / 'app.toml').write_bytes(config)
    paths = [OUT / 'app.toml', FREE_CONFIG, FREE_SAVE / 'world.bin', WRAP_SAVE / 'world.bin']
    inputs = {'base': base, 'tip': tip, 'samples': 4,
              'note': 'Original construction on main; hosted construction on tip. No timing claims.',
              'files': {str(p): hashlib.sha256(p.read_bytes()).hexdigest() for p in paths}}
    (OUT / 'inputs.json').write_text(json.dumps(inputs, indent=2) + '\n')
    for arm, commit in [('main', base), ('tip', tip)]:
        snap(source, arm, commit, ['python3', Path(__file__).resolve(), 'worker', '--arm', arm], True)


def wait_free():
    # This wait belongs to the admitted job; the submitting agent never waits for it.
    for _ in range(360):
        text = subprocess.check_output(['nvidia-smi', '--query-gpu=name,memory.free',
                                        '--format=csv,noheader,nounits'], timeout=10).decode()
        free = [int(s.rsplit(',', 1)[1]) for s in text.splitlines() if '5090' in s]
        if len(free) != 1:
            raise ValueError('expected exactly one RTX 5090')
        if free[0] >= 16000:
            return
        with (OUT / 'vram-wait.log').open('a') as log:
            log.write(f'{time.time():.0f}: {free[0]} MiB free; waiting for 16000\n')
        time.sleep(10)
    raise TimeoutError('5090 did not have 16000 MiB free within an hour')


def capture(source, arm, size, name, args, dest, env=None):
    binary_arm = 'main' if arm == 'main-repeat' else arm
    for attempt in range(1, 4):
        if size[1] >= 2160:
            wait_free()
        # Retries have distinct directories; never mix partial and successful output.
        child = dest / f'try{attempt}'
        child.mkdir(parents=True)
        argv = [source / 'scripts/run-study.py', '--slot', '1', '--',
                CACHE / binary_arm / 'artifact' / name, *args(child)]
        (child / 'command.json').write_text(json.dumps(list(map(str, argv)), indent=2) + '\n')
        log = child / 'capture.log'
        try:
            run(argv, cwd=source, log=log, env=os.environ | (env or {}), seconds=1800)
        except subprocess.CalledProcessError:
            text = log.read_text().lower()
            if size[1] < 2160 or attempt == 3 or not any(s in text for s in (
                    'out of memory', 'outofmemory', 'allocation failed', 'memory allocation')):
                raise
            continue
        if not (child / 'DONE').is_file():
            raise ValueError(f'missing {child}/DONE')
        return child
    raise AssertionError('no successful capture')


def allocations(reports):
    def labels(report):
        result = {}
        for a in report['allocations']:
            result[a['label']] = result.get(a['label'], 0) + a['bytes']
        return result

    with (OUT / 'allocations.tsv').open('w') as stream:
        rows = csv.writer(stream, delimiter='\t')
        rows.writerow(('size', 'fine_arm', 'phase', 'label', 'main_bytes', 'tip_bytes', 'saved_bytes'))
        for (size, fine), pair in reports.items():
            for phase in ('bounded-warm', 'drawn', 'settled'):
                a, b = [json.loads((pair[arm] / f'{phase}-allocations.json').read_text()) for arm in ('main', 'tip')]
                if a['size'] != b['size'] or a['arm'] != fine or b['arm'] != fine:
                    raise ValueError('mislabeled allocation snapshot')
                aa, bb = labels(a), labels(b)
                for label in sorted(aa.keys() | bb.keys()):
                    x, y = aa.get(label, 0), bb.get(label, 0)
                    rows.writerow((size, fine, phase, label, x, y, x - y))
                rows.writerow((size, fine, phase, 'TOTAL_ALLOCATED', a['allocated_bytes'], b['allocated_bytes'], a['allocated_bytes'] - b['allocated_bytes']))
                rows.writerow((size, fine, phase, 'TOTAL_RESERVED', a['reserved_bytes'], b['reserved_bytes'], a['reserved_bytes'] - b['reserved_bytes']))


def compare(pairs):
    import numpy as np
    from PIL import Image, ImageDraw, ImageFont
    font = ImageFont.truetype('/usr/share/fonts/TTF/DejaVuSans.ttf', 26)
    lines = []
    for title, left, right, size in pairs:
        aa = {str(p.relative_to(left)): p for p in left.rglob('*.png')}
        bb = {str(p.relative_to(right)): p for p in right.rglob('*.png')}
        if not aa or aa.keys() != bb.keys():
            raise ValueError(f'{title}: capture image sets differ')
        for name in sorted(aa):
            a, b = Image.open(aa[name]).convert('RGBA'), Image.open(bb[name]).convert('RGBA')
            if a.size != size or b.size != size:
                raise ValueError(f'{title}/{name}: image size mismatch')
            d = np.abs(np.asarray(a).astype('int16') - np.asarray(b).astype('int16')).astype('uint8')
            ys, xs = np.nonzero(d.max(2))
            bbox = None if not len(xs) else (int(xs.min()), int(ys.min()), int(xs.max()) + 1, int(ys.max()) + 1)
            equal = aa[name].read_bytes() == bb[name].read_bytes()
            lines.append(f'{title}/{name}: {"IDENTICAL" if not len(xs) else "DIFFER"}; bytes_equal={equal}; pixels={len(xs)}; max={int(d.max())}; mean={d.mean():.8f}; bbox={bbox}')
            if len(xs):
                # Find the most changed region, rather than centering a sparse bounding box.
                cw, ch = min(320, size[0]), min(180, size[1])
                integral = np.pad(d.max(2).astype('uint64').cumsum(0).cumsum(1), ((1, 0), (1, 0)))
                sums = integral[ch:, cw:] - integral[:-ch, cw:] - integral[ch:, :-cw] + integral[:-ch, :-cw]
                y, x = map(int, np.unravel_index(sums.argmax(), sums.shape))
                crop = (x, y, x + cw, y + ch)
                sheet = Image.new('RGB', (1920, 540), '#15191e')
                draw = ImageDraw.Draw(sheet)
                draw.text((20, 12), f'{title}/{name}', font=font, fill='white')
                draw.text((20, 50), f'2x crop {crop}; bbox {bbox}', font=font, fill='white')
                diff = Image.fromarray(np.minimum(d.astype('uint16') * 4, 255).astype('uint8'))
                for i, (label, im) in enumerate([('main', a), ('main repeat' if 'repeat' in title else 'tip', b), ('difference x4', diff)]):
                    draw.text((i * 640 + 20, 100), label, font=font, fill='white')
                    sheet.paste(im.crop(crop).resize((cw * 2, ch * 2), Image.Resampling.NEAREST), (i * 640, 160))
                path = OUT / 'sheets' / title / name
                path.parent.mkdir(parents=True, exist_ok=True)
                sheet.save(path)
    (OUT / 'compare.txt').write_text('\n'.join(lines) + '\n')


def gpu(source, tip):
    snap(source, 'tip', tip, ['cargo', 'nextest', 'run', '-p', 'cubarium-gpu',
                            '--features', 'rtx', '-E', TESTS, '--no-tests=fail'], log=OUT / 'tests.txt')
    reports, pictures = {}, {}
    for label, size in [('smoke', (160, 90)), ('1080p', (1920, 1080)), ('4k', (3840, 2160))]:
        for arm in ('main', 'tip'):
            for fine in ('off', 'skin', 'live'):
                child = capture(source, arm, size, 'fine_voxel_capture', lambda d: [
                    'app-vram', d, '--config', OUT / 'app.toml', '--models', MODELS,
                    '--rig', RIG, '--arm', fine, '--size', f'{size[0]}x{size[1]}'],
                    OUT / 'allocations' / label / arm / fine)
                reports.setdefault((label, fine), {})[arm] = child
        for arm in ('main', 'tip', 'main-repeat'):
            for example in ('free_water_capture', 'wrap_capture'):
                if arm == 'main-repeat' and example == 'free_water_capture':
                    continue
                config, save = (FREE_CONFIG, FREE_SAVE) if example == 'free_water_capture' else (OUT / 'app.toml', WRAP_SAVE)
                pictures[label, arm, example] = capture(source, arm, size, example,
                    lambda d: [d, config, save, *map(str, size)],
                    OUT / 'stills' / label / arm / example,
                    {'FWC_WATERS': 'weather,today', 'FWC_SKIP_TIMING': '1'})
        allocations(reports)
    pairs = []
    for label, size in [('smoke', (160, 90)), ('1080p', (1920, 1080)), ('4k', (3840, 2160))]:
        for example in ('free_water_capture', 'wrap_capture'):
            pairs.append((f'{label}/{example}', pictures[label, 'main', example], pictures[label, 'tip', example], size))
        pairs.append((f'{label}/wrap-repeat', pictures[label, 'main', 'wrap_capture'], pictures[label, 'main-repeat', 'wrap_capture'], size))
    compare(pairs)
    (OUT / 'timings.txt').write_text('Timing phase omitted: allocation and image comparison only.\n')
    (OUT / 'DONE').write_text('Read allocations.tsv, compare.txt, inputs.json and sheets/ for any differences.\n')


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('phase', choices=('worker', 'prebuild', 'gpu'))
    p.add_argument('--source', type=Path, default=Path(__file__).resolve().parents[3])
    p.add_argument('--base')
    p.add_argument('--tip')
    p.add_argument('--arm')
    p.add_argument('--task-out', type=Path)
    a = p.parse_args()
    if a.phase == 'worker':
        worker(a.arm)
    elif a.phase == 'prebuild':
        prebuild(a.source, a.base, a.tip)
    else:
        try:
            gpu(a.source, a.tip)
            if a.task_out:
                a.task_out.mkdir(parents=True, exist_ok=True)
                (a.task_out / 'DONE').write_text(f'Complete: {OUT}\n')
        except Exception as e:
            (OUT / 'FAILED').write_text(f'{type(e).__name__}: {e}\n')
            if a.task_out:
                a.task_out.mkdir(parents=True, exist_ok=True)
                (a.task_out / 'FAILED').write_text(f'{type(e).__name__}: {e}\n')
            raise


if __name__ == '__main__':
    main()
