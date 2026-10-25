#!/usr/bin/env python3
"""PAD-1S: CPU prebuild in pinned slots, then one headless labd GPU phase."""
import ast
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import time

SOURCE = Path(__file__).resolve().parents[2]
MAIN = Path('/home/wrysk/wryskware/cubarium')
OUTPUT = MAIN / 'runs/pad-1s-2026-10-25'
HOSTED = 'crates/cubarium/src/sink/gpu/hosted.rs'
STUDY = 'scripts/pad-1s/fixed_study.rs'
TEST_PREFIX = 'sink::gpu::voxel::hosted::tests::'
CASES = [('smoke', '96,54,4'), ('1080p', '1920,1080,7'),
         ('4k-auto', '3840,2160,13'), ('4k-s14', '3840,2160,14')]


def git(*args):
    return subprocess.check_output(['git', '-C', SOURCE, *args], timeout=270)


def run(argv, *, log, env=None, cwd=SOURCE):
    log.parent.mkdir(parents=True, exist_ok=True)
    print('+', ' '.join(map(str, argv)), flush=True)
    with log.open('w') as stream:
        subprocess.run(['timeout', '270', *map(str, argv)], cwd=cwd,
                       env=os.environ | (env or {}), stdout=stream,
                       stderr=subprocess.STDOUT, check=True, timeout=275)


def wait_free(mib, limit_s=3600):
    """Wait (bounded) until GPU 0 has `mib` MiB free."""
    for _ in range(limit_s // 10):
        free = int(subprocess.check_output(
            ['nvidia-smi', '-i', '0', '--query-gpu=memory.free', '--format=csv,noheader,nounits'],
            timeout=30).split()[0])
        if free >= mib:
            return
        time.sleep(10)
    raise RuntimeError(f'no {mib} MiB free on the 5090 within {limit_s} s')


def build_arm(arm, tip):
    """Only called inside a leased snaprun slot; no live source/build mutation."""
    tree = Path.cwd()
    root = OUTPUT / 'bin' / arm
    root.mkdir(parents=True, exist_ok=True)
    hosted = tree / HOSTED
    originals = {hosted: hosted.read_bytes()}
    try:
        if arm == 'main':
            # Same capture harness on both commits. Main's shim is exactly its
            # production origin formula; its production renderer stays unchanged.
            study = tree / STUDY
            study.parent.mkdir(parents=True, exist_ok=True)
            study.write_bytes(git('show', f'{tip}:{STUDY}'))
            text = hosted.read_text()
            start = text.index('#[cfg(test)]\nmod tests {')
            shim = '''#[cfg(test)]
fn detail_origin(center: [f32; 2], factor: u32, w: u32, h: u32, _s: u32) -> (i32, i32) {
    let f = factor as f32;
    ((center[0] * f - w as f32 * 0.5).floor() as i32,
     (center[1] * f - h as f32 * 0.5).floor() as i32)
}

'''
            text = text[:start] + shim + text[start:]
            end = text.rfind('\n}')
            text = text[:end] + '\n    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../' + STUDY + '"));\n' + text[end:]
            hosted.write_text(text)
        # Both arms load saved worlds without stepping. Cap their idle pools to
        # this job's allocation, within run-study's inherited L3 group.
        for name in ('free_water_capture', 'wrap_capture', 'fixed_walk_probe'):
            path = tree / f'crates/cubarium/examples/{name}.rs'
            originals[path] = path.read_bytes()
            text = path.read_text().replace('SimConfig::with_threads(8)', 'SimConfig::with_threads(4)')
            if name == 'fixed_walk_probe':
                text = text.replace('root.join("config/desktop/terrarium.toml")',
                                    'PathBuf::from(' + json.dumps(str(OUTPUT / 'timing-world.toml')) + ')')
            path.write_text(text)
        run(['cargo', 'build', '--release', '-p', 'cubarium', '--features', 'rtx',
             '--example', 'fixed_walk_probe', '--example', 'free_water_capture',
             '--example', 'wrap_capture'], cwd=tree, log=root / 'build.log')
        for name in ('fixed_walk_probe', 'free_water_capture', 'wrap_capture'):
            run(['objcopy', '--strip-debug', tree / 'target/release/examples' / name, root / name],
                cwd=tree, log=root / f'{name}-copy.log')
        build_log = root / 'test-build.jsonl'
        run(['cargo', 'test', '--release', '-p', 'cubarium', '--features', 'rtx',
             '--lib', '--no-run', '--message-format=json'], cwd=tree, log=build_log)
        executables = []
        for line in build_log.read_text().splitlines():
            try:
                item = json.loads(line)
            except json.JSONDecodeError:
                continue
            if (item.get('reason') == 'compiler-artifact' and item.get('executable')
                    and item.get('profile', {}).get('test') and item['target']['name'] == 'cubarium'):
                executables.append(item['executable'])
        if len(executables) != 1:
            raise ValueError(f'{arm}: expected one library test binary, got {executables}')
        run(['objcopy', '--strip-debug', executables[0], root / 'tests'], cwd=tree,
            log=root / 'tests-copy.log')
        (root / 'build-inputs.json').write_text(json.dumps({
            'commit': subprocess.check_output(['git', 'rev-parse', 'HEAD'], cwd=tree).decode().strip(),
            'harness_tip': tip,
            'harness_sha256': hashlib.sha256((tree / STUDY).read_bytes()).hexdigest(),
        }, indent=2) + '\n')
    finally:
        for path, content in originals.items():
            path.write_bytes(content)


def prebuild(base, tip):
    OUTPUT.mkdir(parents=True, exist_ok=True)
    (OUTPUT / 'commits.txt').write_text(f'main={base}\ntip={tip}\n')
    # Fail before any GPU allocation if a required paired input is absent.
    saves = [MAIN / 'runs/free-water-2026-10-23/world',
             MAIN / 'runs/wrap-core-2026-10-23/torus512/save']
    for save in saves:
        if not (save / 'world.bin').is_file():
            raise ValueError(f'missing saved world: {save}')
    for relative in ('config/desktop/terrarium.toml', 'config/desktop/terrarium-512.toml'):
        if git('show', f'{base}:{relative}') != git('show', f'{tip}:{relative}'):
            raise ValueError(f'capture config differs between arms: {relative}')
    timing_config = (SOURCE / 'config/desktop/terrarium.toml').read_text()
    (OUTPUT / 'timing-world.toml').write_text('threads = 4\n' + timing_config)
    for arm, commit in [('main', base), ('tip', tip)]:
        # snaprun owns the slot lease for the complete bounded build worker.
        # The prebuild task is CPU-only and has its own labd timeout.
        subprocess.run(['python3', SOURCE / 'scripts/lab/labkit/snaprun.py',
                        '--repo', SOURCE, '--commit', commit,
                        '--slots', '/build/labd/pad-1s-slots', '--slot-count', '1',
                        '--slot-wait-s', '0', '--seed', SOURCE / 'target',
                        '--out', OUTPUT / 'build' / arm, '--',
                        'python3', Path(__file__).resolve(), 'build-arm', arm, tip], check=True)
    # Known CPU-only geometry tests: no device is opened in prebuild.
    for test in ('detail_crop_covers_subpixel_pan_bounds',
                 'detail_crop_covers_the_fitted_screen_when_aspects_differ'):
        run([OUTPUT / 'bin/tip/tests', '--exact', TEST_PREFIX + test, '--nocapture'],
            log=OUTPUT / f'{test}.log')
        if '1 passed' not in (OUTPUT / f'{test}.log').read_text():
            raise ValueError(f'CPU test did not execute: {test}')
    top = (SOURCE / 'config/desktop/terrarium.toml').read_text().split('[world]', 1)[0]
    (OUTPUT / 'present-auto.toml').write_text(top)
    (OUTPUT / 'present-s14.toml').write_text(re.sub(r'^px_per_voxel\s*=.*$', 'px_per_voxel = 14', top, flags=re.M))
    inputs = []
    for path in [MAIN / 'runs/free-water-2026-10-23/fw-config.toml',
                 *(s / 'world.bin' for s in saves)]:
        inputs.append({'path': str(path), 'sha256': hashlib.sha256(path.read_bytes()).hexdigest()})
    (OUTPUT / 'inputs.json').write_text(json.dumps(inputs, indent=2) + '\n')
    (OUTPUT / 'PREBUILT').write_text('isolated main/tip binaries and CPU geometry tests complete\n')


def gpu(base, tip, marker):
    if not (OUTPUT / 'PREBUILT').is_file():
        raise ValueError('prebuild marker absent')
    if (OUTPUT / 'commits.txt').read_text() != f'main={base}\ntip={tip}\n':
        raise ValueError('prebuild commit mismatch')
    slot = 0

    def capture(argv, log, env=None):
        # Blender, ComfyUI and vLLM hold the 5090 outside labd: wait for room before each
        # capture and retry an out-of-memory failure (torus-vis gpu-4k.sh pattern).
        nonlocal slot
        for attempt in range(4):
            wait_free(10000)
            try:
                run([SOURCE / 'scripts/run-study.py', '--slot', str(slot), '--', *argv],
                    log=log, env=env)
                break
            except subprocess.CalledProcessError:
                if attempt == 3:
                    raise
                print(f'capture failed (attempt {attempt + 1}); retrying after a pause', flush=True)
                time.sleep(30)
        slot += 1

    # Bounded tiny probes before full-resolution GPU work.
    for case, spec in CASES:
        for arm in ('main', 'tip'):
            dest = OUTPUT / 'fixed' / case / arm
            capture([OUTPUT / 'bin' / arm / 'tests', '--exact',
                     TEST_PREFIX + 'pad_1s_fixed_view_pan_study', '--ignored', '--nocapture'],
                    dest / 'run.log', {'PAD_STUDY_SCREEN': spec, 'PAD_STUDY_OUT': str(dest)})
            if '1 passed' not in (dest / 'run.log').read_text():
                raise ValueError(f'fixed study did not execute: {case}/{arm}')
    fw_save = MAIN / 'runs/free-water-2026-10-23/world'
    fw_config = fw_save.parent / 'fw-config.toml'
    wrap_save = MAIN / 'runs/wrap-core-2026-10-23/torus512/save'
    wrap_config = SOURCE / 'config/desktop/terrarium-512.toml'
    for label, w, h in [('smoke', 160, 90), ('1080p', 1920, 1080), ('4k', 3840, 2160)]:
        for arm in ('main', 'tip', 'main-repeat'):
            binary_arm = 'main' if arm == 'main-repeat' else arm
            for example, config, save, group in [
                ('free_water_capture', fw_config, fw_save, 'free'),
                ('wrap_capture', wrap_config, wrap_save, 'wrap'),
            ]:
                dest = OUTPUT / group / label / arm
                capture([OUTPUT / 'bin' / binary_arm / example, dest, config, save, str(w), str(h)],
                        dest / 'run.log')
    timings = []
    for case, size, present in [('1080p', '1920x1080', 'present-auto.toml'),
                                ('4k-auto', '3840x2160', 'present-auto.toml'),
                                ('4k-s14', '3840x2160', 'present-s14.toml')]:
        for zoom in (1, 4):
            for arm in ('main-a', 'tip', 'main-b'):
                binary_arm = 'tip' if arm == 'tip' else 'main'
                log = OUTPUT / 'timing' / f'{case}-z{zoom}-{arm}.log'
                capture([OUTPUT / 'bin' / binary_arm / 'fixed_walk_probe',
                         '--present', OUTPUT / present, '--screen', size,
                         '--zoom', str(zoom), '--seconds', '20'], log)
                text = log.read_text()
                names = re.search(r'pass_names=(\[.*\])', text)
                values = re.search(r'passes_ms=(\[.*\])', text)
                projection = re.search(r'fixed-walk-probe: screen=.*', text)
                if not (names and values and projection):
                    raise ValueError(f'incomplete timing output: {log}')
                parsed = dict(zip(ast.literal_eval(names[1]), ast.literal_eval(values[1])))
                timings.append(f'{case} z{zoom} {arm}: {projection[0]}; ' +
                               ', '.join(f'{name}={parsed[name]:.4f} ms' for name in
                                         ('fixed_walk', 'fixed_after_walk', 'fixed_bloom', 'fixed_world')))
                (OUTPUT / 'timings.txt').write_text('\n'.join(timings) + '\n')
    compare()
    # Only task-owned copied executables are temporary; reports/images remain.
    shutil.rmtree(OUTPUT / 'bin')
    (OUTPUT / 'DONE').write_text(f'complete main={base} tip={tip}; review sheets and motion for visibility\n')
    marker.mkdir(parents=True, exist_ok=True)
    (marker / 'DONE').write_text('PAD-1S complete; evidence in ' + str(OUTPUT) + '\n')


def compare():
    import numpy as np
    from PIL import Image, ImageDraw, ImageFont
    font = ImageFont.truetype('/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf', 24)
    sheets = OUTPUT / 'sheets'
    sheets.mkdir(exist_ok=True)
    lines = ['RGB channel differences (0..255); bbox is [left, top, right-exclusive, bottom-exclusive].',
             'Filter panels use a CPU f32 reference of the current Godot linear-light box filter.',
             'Inspect sheets and motion before deciding visibility; nonzero counts alone do not decide it.',
             '4K whole ring/torus water may vary on main itself: use noise/wrap/4k/whole-* as the noise floor.']

    def pair(a_path, b_path, key, noise=False):
        a_img, b_img = Image.open(a_path).convert('RGB'), Image.open(b_path).convert('RGB')
        a, b = np.asarray(a_img, dtype=np.int16), np.asarray(b_img, dtype=np.int16)
        if a.shape != b.shape:
            raise ValueError(f'{key}: mismatched image dimensions')
        d = np.abs(a - b)
        changed = d.max(axis=2) > 0
        yy, xx = np.nonzero(changed)
        bbox = [int(xx.min()), int(yy.min()), int(xx.max()+1), int(yy.max()+1)] if len(xx) else None
        edge = changed.copy()
        if min(edge.shape) > 32:
            edge[16:-16, 16:-16] = False
        line = (f'{key}: {"DIFFER" if len(xx) else "IDENTICAL"} pixels={len(xx)} '
                f'max={d.max()} mean={d.mean():.8f} bbox={bbox} edge16_pixels={edge.sum()} '
                f'{"BASE-BASE-NOISE" if noise else "MAIN-TIP"}')
        lines.append(line)
        if not len(xx):
            return
        height, width = changed.shape
        score = d.sum(axis=2, dtype=np.int32)
        # Highest total error in a 256x192 region, then the worst edge pixel.
        candidates = [(int(score[y:y+192, x:x+256].sum()), x, y)
                      for y in range(0, height, 192) for x in range(0, width, 256)]
        _, cx, cy = max(candidates)
        edge_score = score.copy()
        if min(edge_score.shape) > 32:
            edge_score[16:-16, 16:-16] = -1
        ey, ex = np.unravel_index(edge_score.argmax(), edge_score.shape)
        origins = [(cx, cy), (int(ex)-128, int(ey)-96)]
        canvas = Image.new('RGB', (1536, 1024), '#151820')
        draw = ImageDraw.Draw(canvas)
        draw.text((16, 8), key, font=font, fill='white')
        draw.text((16, 42), f'changed {len(xx)}  max {d.max()}/255  mean {d.mean():.6f}  bbox {bbox}', font=font, fill='white')
        diff_img = Image.fromarray(np.minimum(d * 4, 255).astype('uint8'))
        for row, (x, y) in enumerate(origins):
            x, y = max(0, min(x, width-256)), max(0, min(y, height-192))
            box = (x, y, min(x+256, width), min(y+192, height))
            top = 100 + row * 460
            for col, (label, im) in enumerate([('main repeat' if noise else 'main', a_img),
                                               ('main' if noise else 'tip', b_img), ('difference x4', diff_img)]):
                draw.text((col*512+12, top), f'{label} | {"most error" if row == 0 else "edge"} ({x},{y})', font=font, fill='white')
                crop = im.crop(box)
                canvas.paste(crop.resize((crop.width*2, crop.height*2), Image.Resampling.NEAREST), (col*512, top+40))
        filename = key.replace('/', '__').replace('.png', '') + '.png'
        canvas.save(sheets / filename)

    for group, cases, folder in [('fixed', [c[0] for c in CASES], ''),
                                  ('free', ['smoke', '1080p', '4k'], 'frames'),
                                  ('wrap', ['smoke', '1080p', '4k'], 'panels')]:
        for case in cases:
            root = OUTPUT / group / case
            names = sorted(p.name for p in (root / 'main' / folder).glob('*.png'))
            if not names or set(names) != {p.name for p in (root / 'tip' / folder).glob('*.png')}:
                raise ValueError(f'{group}/{case}: empty or mismatched panels')
            for name in names:
                pair(root / 'main' / folder / name, root / 'tip' / folder / name, f'{group}/{case}/{name}')
                if group != 'fixed':
                    pair(root / 'main-repeat' / folder / name, root / 'main' / folder / name,
                         f'noise/{group}/{case}/{name}', noise=True)
            (OUTPUT / 'compare.txt').write_text('\n'.join(lines) + '\n')
    # Historical subpixel pan offsets at fit and 4x, shown full size side by side.
    movies = OUTPUT / 'motion'
    movies.mkdir(exist_ok=True)
    for case, _ in CASES:
        for zoom, frames in [(1, 6), (4, 8)]:
            work = movies / f'{case}-z{zoom}-frames'
            work.mkdir(exist_ok=True)
            for i in range(frames):
                images = [Image.open(OUTPUT / 'fixed' / case / arm / f'z{zoom}-filter-{i:02}.png').convert('RGB')
                          for arm in ('main', 'tip')]
                w, h = images[0].size
                # Give the tiny smoke frames enough space for readable labels.
                if w < 512:
                    images = [im.resize((512, int(h*512/w)), Image.Resampling.NEAREST) for im in images]
                    w, h = images[0].size
                canvas = Image.new('RGB', (w*2, h+60), '#151820')
                draw = ImageDraw.Draw(canvas)
                for col, (arm, image) in enumerate(zip(('main', 'tip'), images)):
                    canvas.paste(image, (col*w, 60))
                    draw.text((col*w+12, 12), f'{arm} | {case} z{zoom} pan {i} | CPU filter reference', font=font, fill='white')
                canvas.save(work / f'{i:02}.png')
            run(['ffmpeg', '-v', 'error', '-y', '-framerate', '4', '-i', work / '%02d.png',
                 '-c:v', 'libx264', '-threads', '4', '-pix_fmt', 'yuv444p', '-crf', '12',
                 movies / f'{case}-z{zoom}.mp4'], log=movies / f'{case}-z{zoom}.log')
            shutil.rmtree(work)


if __name__ == '__main__':
    phase, *args = sys.argv[1:]
    if phase == 'build-arm':
        build_arm(*args)
    else:
        base, tip = args[:2]
        # The queued job must keep using the exact reviewed harness.
        for relative in ('scripts/pad-1s/job.py', STUDY):
            if (SOURCE / relative).read_bytes() != git('show', f'{tip}:{relative}'):
                raise ValueError(f'queued harness changed: {relative}')
        if phase == 'prebuild':
            prebuild(base, tip)
        elif phase == 'gpu':
            gpu(base, tip, Path(args[2]))
        else:
            raise ValueError(phase)
