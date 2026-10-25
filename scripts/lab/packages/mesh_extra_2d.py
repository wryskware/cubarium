#!/usr/bin/env python3
"""MESH-EXTRA-2D: one labd job, CPU prebuild then headless base/tip/base captures."""
import argparse
import csv
import hashlib
import io
import json
import os
from pathlib import Path
import shutil
import subprocess
import time

BASE = 'b6d6e6b3d410ad1357fed97bc53d3fc3ae344a4e'
MAIN = Path('/home/wrysk/wryskware/cubarium')
DEFAULT_OUT = MAIN / 'runs/mesh-extra-2d-2026-10-25'
FREE_SAVE = MAIN / 'runs/free-water-2026-10-23/world'
FREE_CONFIG = FREE_SAVE.parent / 'fw-config.toml'
WRAP_SAVE = MAIN / 'runs/wrap-core-2026-10-23/torus512/save'
EXAMPLES = ('wrap_capture', 'free_water_capture', 'haze_capture')
FIELDS = ('panel', 'width', 'height', 'pixels', 'pixel_x', 'pixel_y', 'pixel_z',
          'jobs', 'job_x', 'job_y', 'job_z', 'limit', 'mesh_extra_ms', 'mesh_plan_ms',
          'mesh_jobs_ms', 'water_shade_ms', 'water_extra_ms', 'frame_ms')


def run(argv, *, cwd=None, log=None, seconds=270):
    print('+', ' '.join(map(str, argv)), flush=True)
    with open(log, 'w') if log else open(os.devnull, 'w') as stream:
        subprocess.run(list(map(str, argv)), cwd=cwd, check=True, timeout=seconds,
                       stdout=stream if log else None,
                       stderr=subprocess.STDOUT if log else None)


def git(source, *args):
    return subprocess.check_output(['git', '-C', str(source), *args], timeout=60)


def replace_once(text, old, new):
    if text.count(old) != 1:
        raise ValueError(f'capture instrumentation anchor count {text.count(old)}: {old!r}')
    return text.replace(old, new, 1)


def instrument(text, name):
    # Inner documentation must precede module declarations.
    at = text.index('\nuse ')
    text = text[:at] + '\n#[path = "support/mesh_extra_probe.rs"]\nmod mesh_extra_probe;\n' + text[at:]
    text = text.replace('SimConfig::with_threads(8)', 'SimConfig::with_threads(4)')
    text = replace_once(text, '        extra: med(&|t| t.extra),',
                        '        extra: med(&|t| t.extra),\n        extra_plan: med(&|t| t.extra_plan),\n        extra_jobs: med(&|t| t.extra_jobs),')
    if name == 'wrap_capture':
        anchor = '            let (rgba, t) = steady(&mut s.core, &s.sink, camera, s.look, size)?;'
        text = replace_once(text, anchor, anchor + '\n            mesh_extra_probe::record(&s.core, s.sink.renderer_parts().0, &format!("{vname}-{}", s.name), size, &t)?;')
    elif name == 'haze_capture':
        anchor = '            let (rgba, t) = steady(&mut s.core, &s.sink, camera, s.look, size)?;'
        text = replace_once(text, anchor, anchor + '\n            mesh_extra_probe::record(&s.core, s.sink.renderer_parts().0, &format!("{vname}-{name}"), size, &t)?;')
    else:
        # Time each phase at its exact camera; retain the existing three-frame
        # picture and optional diagnostic calls in the original capture loop.
        anchor = '            cubarium_gpu::target::write_png(&out.join("frames").join'
        text = replace_once(text, anchor,
                            '            let (_, t) = steady(&mut core, &sink, &view, look, size)?;\n'
                            '            mesh_extra_probe::record(&core, gpu, &format!("{name}-{phase}"), size, &t)?;\n' + anchor)
    return text


def worker(source, out, tip, arm):
    """Only the leased snapshot is edited. Main's shader/renderer algorithms stay intact."""
    tree = Path.cwd()
    originals = {}

    def write(relative, content):
        path = tree / relative
        originals[path] = path.read_bytes() if path.exists() else None
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(content)

    try:
        helper = 'scripts/lab/packages/mesh_extra_probe.rs'
        write('crates/cubarium/examples/support/mesh_extra_probe.rs', git(source, 'show', f'{tip}:{helper}'))
        for name in EXAMPLES:
            relative = f'crates/cubarium/examples/{name}.rs'
            text = git(source, 'show', f'{tip}:{relative}').decode()
            write(relative, instrument(text, name).encode())
        if arm == 'base':
            relative = 'crates/cubarium-gpu/src/wgpu_backend/mesh_core.rs'
            text = (tree / relative).read_text()
            write(relative, replace_once(text, 'pub mod water;', 'pub mod water;\nmod list_probe;').encode())
            relative = 'crates/cubarium-gpu/src/wgpu_backend/mesh_core/list_probe.rs'
            write(relative, git(source, 'show', f'{tip}:{relative}'))
        argv = ['timeout', '270', 'cargo', 'build', '--release', '-p', 'cubarium', '--features', 'rtx']
        for name in EXAMPLES:
            argv += ['--example', name]
        run(argv, log=out / f'{arm}-build.log', seconds=275)
    finally:
        for path, content in originals.items():
            if content is None:
                path.unlink(missing_ok=True)
            else:
                path.write_bytes(content)


def prebuild(source, out, tip):
    out.mkdir(parents=True, exist_ok=True)
    commits = {'base': BASE, 'tip': tip}
    inputs = {'commits': commits, 'source': str(source), 'samples': 4,
              'order': ['base1', 'tip', 'base2'], 'files': {}}
    for name, path in [('free_config', FREE_CONFIG), ('free_world', FREE_SAVE / 'world.bin'),
                       ('wrap_world', WRAP_SAVE / 'world.bin')]:
        inputs['files'][name] = {'path': str(path), 'sha256': hashlib.sha256(path.read_bytes()).hexdigest()}
    cfg = 'config/desktop/terrarium-512.toml'
    config = git(source, 'show', f'{BASE}:{cfg}')
    if config != git(source, 'show', f'{tip}:{cfg}'):
        raise ValueError('wrap configurations differ between arms')
    (out / 'wrap.toml').write_bytes(config)
    inputs['files']['wrap_config'] = {'path': str(out / 'wrap.toml'), 'sha256': hashlib.sha256(config).hexdigest()}
    (out / 'inputs.json').write_text(json.dumps(inputs, indent=2) + '\n')
    for arm, commit in commits.items():
        argv = ['python3', source / 'scripts/lab/labkit/snaprun.py', '--repo', source,
                '--commit', commit, '--slots', f'/build/labd/mesh-extra-2d-2026-10-25-{arm}',
                '--slot-count', '1', '--slot-wait-s', '0', '--seed', source / 'target',
                '--out', out / 'bin' / arm]
        for name in EXAMPLES:
            argv += ['--artifact', f'{name}=release/examples/{name}']
        argv += ['--', 'python3', Path(__file__).resolve(), 'worker', '--source', source,
                 '--out', out, '--tip', tip, '--arm', arm]
        # Detached labd prebuild, never a foreground agent tool call.
        run(argv, seconds=1200)


def wait_free(out):
    """Job-local admission check: Blender's allocations are outside labd's budget."""
    for _ in range(360):
        result = subprocess.check_output(['nvidia-smi', '--query-gpu=name,memory.free',
                                          '--format=csv,noheader,nounits'], timeout=10).decode()
        free = [int(line.rsplit(',', 1)[1]) for line in result.splitlines() if '5090' in line]
        if len(free) != 1:
            raise ValueError('could not identify exactly one RTX 5090')
        if free[0] >= 16000:
            return
        with (out / 'vram-wait.log').open('a') as stream:
            stream.write(f'{time.time():.0f}: 5090 free {free[0]} MiB; waiting for 16000\n')
        time.sleep(10)
    raise TimeoutError('5090 did not have 16000 MiB free within one hour')


def capture(source, out, arm, resolution, size, example, smoke=False):
    binary = out / 'bin' / ('tip' if arm == 'tip' else 'base') / 'artifact' / example
    dest = out / ('smoke' if smoke else resolution) / arm / example
    dest.parent.mkdir(parents=True, exist_ok=True)
    config, save = ((FREE_CONFIG, FREE_SAVE) if example == 'free_water_capture' else (out / 'wrap.toml', WRAP_SAVE))
    for attempt in range(1, 4):
        if size[1] >= 2160:
            wait_free(out)
        dest.mkdir(exist_ok=True)
        log = dest.parent / f'{example}-try{attempt}.log'
        argv = [source / 'scripts/hidden.sh', source / 'scripts/run-study.py', '--slot', '1', '--',
                binary, dest, config, save, *map(str, size)]
        if example == 'haze_capture':
            argv += ['smoke' if smoke else 'stills']
        try:
            run(argv, log=log, seconds=1800)
            if not (dest / 'DONE').exists():
                raise ValueError(f'{dest}: capture did not write DONE')
            return parse_records(log, arm, resolution, example)
        except subprocess.CalledProcessError:
            text = log.read_text()
            if size[1] < 2160 or attempt == 3 or not any(s in text.lower() for s in ('out of memory', 'outofmemory', 'allocation failed', 'memory allocation')):
                raise
            # Only this job's partial capture is removed before retrying for VRAM.
            shutil.rmtree(dest)
    raise AssertionError('capture retry loop ended without result')


def parse_records(log, arm, resolution, example):
    records = []
    for line in log.read_text().splitlines():
        if not line.startswith('MESH_LIST\t'):
            continue
        values = line.split('\t')[1:]
        if len(values) != len(FIELDS):
            raise ValueError(f'{log}: malformed probe {line}')
        record = dict(zip(FIELDS, values))
        for field in FIELDS[1:]:
            record[field] = float(record[field]) if field.endswith('_ms') else int(record[field])
        record.update(arm=arm, resolution=resolution, example=example)
        for prefix, count in [('pixel', 'pixels'), ('job', 'jobs')]:
            record[prefix + '_needed'] = (record[count] + 63) // 64
            record[prefix + '_ran'] = (record[count] > 0 and all(
                0 < record[prefix + '_' + axis] <= record['limit'] for axis in 'xyz'))
            record[prefix + '_overflow'] = any(record[prefix + '_' + axis] > record['limit'] for axis in 'xyz')
        records.append(record)
    expected = 8 if example in ('wrap_capture', 'free_water_capture') else 16
    # The haze smoke mode deliberately keeps just one panel.
    if resolution != 'smoke' and len(records) != expected:
        raise ValueError(f'{log}: expected {expected} panel records, got {len(records)}')
    return records


def write_tables(out, records):
    (out / 'dispatches.json').write_text(json.dumps(records, indent=2) + '\n')
    fields = ('arm', 'resolution', 'example', 'panel', 'mesh_extra_ms', 'mesh_plan_ms',
              'mesh_jobs_ms', 'water_shade_ms', 'water_extra_ms', 'frame_ms')
    stream = io.StringIO()
    writer = csv.DictWriter(stream, fieldnames=fields, extrasaction='ignore', delimiter='\t')
    writer.writeheader()
    writer.writerows(records)
    (out / 'timings.txt').write_text('Base/tip/base; medians of five frames after two warmups; milliseconds.\n' + stream.getvalue())
    fields = ('resolution', 'example', 'panel', 'pixels', 'pixel_needed', 'pixel_x', 'pixel_y',
              'pixel_ran', 'jobs', 'job_needed', 'job_x', 'job_y', 'job_ran', 'mesh_extra_ms')
    stream = io.StringIO()
    writer = csv.DictWriter(stream, fieldnames=fields, extrasaction='ignore', delimiter='\t')
    writer.writeheader()
    writer.writerows(r for r in records if r['arm'] == 'base1' and (
        (r['example'] == 'wrap_capture' and r['panel'].startswith(('whole-', 'maximum-'))) or
        (r['example'] == 'free_water_capture' and r['panel'].startswith('whole-'))))
    (out / 'main-overflow.tsv').write_text(stream.getvalue())


def compare(out, records):
    import numpy as np
    from PIL import Image, ImageDraw, ImageFont
    by_key = {(r['arm'], r['resolution'], r['example'], r['panel']): r for r in records}
    lines, changed, unexpected = [], [], []
    for resolution, size in [('1080p', (1920, 1080)), ('4k', (3840, 2160))]:
        for example in EXAMPLES:
            folder = 'frames' if example == 'free_water_capture' else 'panels'
            dirs = {arm: out / resolution / arm / example / folder for arm in ('base1', 'tip', 'base2')}
            names = {p.name for p in dirs['base1'].glob('*.png')}
            expected = 16 if example == 'haze_capture' else 8
            if len(names) != expected or any(names != {p.name for p in dirs[arm].glob('*.png')} for arm in ('tip', 'base2')):
                raise ValueError(f'{resolution}/{example}: missing or mismatched panels')
            for name in sorted(names):
                paths = {arm: dirs[arm] / name for arm in dirs}
                images = {arm: np.asarray(Image.open(path).convert('RGBA')) for arm, path in paths.items()}
                if any(a.shape != (size[1], size[0], 4) for a in images.values()):
                    raise ValueError(f'{resolution}/{example}/{name}: wrong dimensions')
                a, b, repeat = (images[arm] for arm in ('base1', 'tip', 'base2'))
                noise = np.any(a != repeat, axis=2)
                mask = np.any(a != b, axis=2)
                record = by_key['base1', resolution, example, Path(name).stem]
                overflow = record['pixel_overflow'] or record['job_overflow']
                key = f'{resolution}/{example}/{name}'
                for arm, target in [('tip', b), ('base2', repeat)]:
                    delta = np.abs(a.astype(np.int16) - target.astype(np.int16))
                    pixels = int(np.count_nonzero(np.any(delta, axis=2)))
                    channels = int(np.count_nonzero(delta))
                    same = paths['base1'].read_bytes() == paths[arm].read_bytes()
                    lines.append(f'{key} base1/{arm}: {"IDENTICAL" if same else "DIFFER"} pixels={pixels} channels={channels} png_bytes_equal={same} max={int(delta.max())} main_overflow={overflow} main_repeat_pixels={int(noise.sum())}')
                if mask.any():
                    changed.append((key, paths, int(mask.sum()), int(noise.sum())))
                    if not overflow:
                        unexpected.append(key)
    (out / 'compare.txt').write_text('\n'.join(lines) + '\n')
    (out / 'verdict.txt').write_text(
        ('REVIEW REQUIRED: differences where main dispatch fits:\n' + '\n'.join(unexpected)) if unexpected else
        'PASS: every panel whose main dispatch fits is byte-identical; overflow changes are for owner review.')
    # One readable sheet: the most changed region of every changed panel, enlarged 2x.
    font_path = '/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf'
    font = ImageFont.truetype(font_path, 24)
    label_font = ImageFont.truetype(font_path, 28)
    cw, ch, band = 256, 160, 96
    row_h = ch * 2 + band
    sheet = Image.new('RGB', (cw * 6, max(1, len(changed)) * row_h), '#171b21')
    draw = ImageDraw.Draw(sheet)
    if not changed:
        draw.text((24, 28), 'Every panel is byte-identical to main.', font=label_font, fill='white')
    for row, (key, paths, count, noise) in enumerate(changed):
        a = np.asarray(Image.open(paths['base1']).convert('RGB'))
        b = np.asarray(Image.open(paths['tip']).convert('RGB'))
        diff = np.abs(a.astype(np.int16) - b.astype(np.int16))
        weights = diff.sum(axis=2, dtype=np.int64)
        # Score all crop-sized tiles, including the right and bottom edges.
        candidates = [(int(weights[y:y+ch, x:x+cw].sum()), x, y)
                      for y in list(range(0, a.shape[0] - ch + 1, ch)) + [a.shape[0] - ch]
                      for x in list(range(0, a.shape[1] - cw + 1, cw)) + [a.shape[1] - cw]]
        _, x, y = max(candidates)
        top = row * row_h
        draw.text((12, top + 6), f'{key}   changed {count:,} px; main repeat {noise:,} px; crop {x},{y}', font=font, fill='white')
        for col, (label, array) in enumerate([('today', a), ('with the pass', b), ('difference ×4', np.clip(diff * 4, 0, 255).astype(np.uint8))]):
            draw.text((col * cw * 2 + 12, top + 46), label, font=label_font, fill='white')
            crop = Image.fromarray(array[y:y+ch, x:x+cw]).resize((cw * 2, ch * 2), Image.Resampling.NEAREST)
            sheet.paste(crop, (col * cw * 2, top + band))
    sheet.save(out / 'sheet.png')
    return unexpected


def gpu(source, out):
    records = []
    for arm in ('base1', 'tip'):
        for example in EXAMPLES:
            capture(source, out, arm, 'smoke', (160, 90), example, smoke=True)
    for resolution, size in [('1080p', (1920, 1080)), ('4k', (3840, 2160))]:
        for arm in ('base1', 'tip', 'base2'):
            for example in EXAMPLES:
                records += capture(source, out, arm, resolution, size, example)
                write_tables(out, records)
    unexpected = compare(out, records)
    # Executables were staging for this job, not retained build deliverables.
    for arm in ('base', 'tip'):
        for example in EXAMPLES:
            (out / 'bin' / arm / 'artifact' / example).unlink()
    reason = 'captures, overflow table, base/tip/base timings and comparisons complete; '
    reason += 'review verdict.txt before merge\n' if unexpected else 'read compare.txt and sheet.png\n'
    (out / 'DONE').write_text(reason)
    # labd's run task has its own marker directory.
    (out / 'run').mkdir(exist_ok=True)
    (out / 'run/DONE').write_text(reason)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('phase', choices=('prebuild', 'worker', 'gpu'))
    parser.add_argument('--source', type=Path, required=True)
    parser.add_argument('--out', type=Path, default=DEFAULT_OUT)
    parser.add_argument('--tip')
    parser.add_argument('--arm', choices=('base', 'tip'))
    args = parser.parse_args()
    if args.phase == 'prebuild':
        prebuild(args.source, args.out, args.tip)
    elif args.phase == 'worker':
        worker(args.source, args.out, args.tip, args.arm)
    else:
        gpu(args.source, args.out)


if __name__ == '__main__':
    main()
