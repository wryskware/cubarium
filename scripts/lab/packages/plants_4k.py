#!/usr/bin/env python3
"""One labd chain: isolated CPU builds, GPU tests/captures, comparisons, DONE.

python plants_4k.py prebuild|run OUT BASE TIP MAIN SOURCE
No live checkout is built or changed. Capture-only freezing applies to every
isolated arm; the production patch only changes plant dispatch construction.
"""
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys

ORIGINAL = Path('/home/wrysk/wryskware/cubarium/runs/app-locked-ortho-2026-10-25-b')
CASES = ('torus-1080', 'torus-4k', 'strip-4k')
PACKAGE = 'scripts/lab/packages/'


def run(argv, cwd=None, env=None, log=None):
    print('+', ' '.join(map(str, argv)), flush=True)
    if log:
        Path(log).parent.mkdir(parents=True, exist_ok=True)
    with open(log, 'w') if log else open(os.devnull, 'w') as stream:
        subprocess.run(list(map(str, argv)), cwd=cwd, env=os.environ | (env or {}),
                       stdout=stream if log else None, stderr=subprocess.STDOUT if log else None, check=True)


def snapshot(mode, arm, commit, out, tip, source):
    build_arm = 'base' if arm == 'base-repeat' else arm
    slots = Path('/build/labd') / f'{out.name}-slots' / build_arm
    destination = out / 'build' / build_arm
    destination.mkdir(parents=True, exist_ok=True)
    run(['python3', source / 'scripts/lab/labkit/snaprun.py', '--repo', source,
         '--commit', commit, '--slots', slots, '--slot-count', '1', '--seed', source / 'target',
         '--out', destination, '--', 'python3', Path(__file__).resolve(),
         f'worker-{mode}', arm, out, tip, source])


def recorded_cameras(out):
    for case in CASES:
        cameras = []
        names = ('locked-side0',) if case.startswith('strip') else ('locked-side0', 'locked-side1', 'locked-top', 'free-pan')
        for line in (ORIGINAL / case / 'shots.log').read_text().splitlines():
            if not line.startswith('STILL '):
                continue
            name = next((n for n in names if f'/{n}.png ' in line), None)
            if name is None:
                continue
            def value(key):
                return re.search(r'"' + key + r'": ([^,}]+)', line).group(1).strip()
            focus = re.search(r'"drawn_focus": \(([^)]+)\)', line).group(1)
            cameras.append(dict(name=name, focus=[float(n) for n in focus.split(',')],
                                yaw=float(value('drawn_yaw')), pitch=float(value('drawn_pitch')),
                                zoom=float(value('drawn_zoom')), perspective=value('perspective') == 'true'))
        assert {c['name'] for c in cameras} == set(names), case
        (out / f'{case}.json').write_text(json.dumps(cameras, indent=2) + '\n')


def worker_build(arm, out, tip, source):
    tree = Path.cwd()
    def authored(name):
        return subprocess.check_output(['git', '-C', str(source), 'show', f'{tip}:{PACKAGE}{name}'])
    (tree / 'crates/cubarium/examples/wrap_capture.rs').write_bytes(authored('plants_4k_probe.rs'))
    (tree / 'game/tests/plants_4k_shots.gd').write_bytes(authored('plants_4k_shots.gd'))
    # All arms use the same capture clock. Keep animation time out of pixel comparisons.
    clock = 'core.set_presentation_seconds(Some(now.saturating_duration_since(self.opened).as_secs_f64()));'
    for name in ('free_cam.rs', 'voxel.rs'):
        path = tree / 'crates/cubarium/src/sink/gpu' / name
        text = path.read_text()
        assert clock in text, path
        path.write_text(text.replace(clock, 'let _ = now; core.set_presentation_seconds(Some(0.0));'))
    # Load the exact saved tick in the app as well as in the headless probe.
    path = tree / 'game/main.gd'
    path.write_text(path.read_text().replace('session.resume()', 'session.pause()')
                    .replace('set_player_paused(false)', 'set_player_paused(true)'))
    for font in (source / 'game/fonts').glob('*.ttf'):
        shutil.copy2(font, tree / 'game/fonts' / font.name)
    logdir = out / 'build' / arm
    run(['cargo', 'build', '--release', '-j', '4', '-p', 'cubarium', '--features', 'rtx',
         '--example', 'wrap_capture'], log=logdir / 'probe.log')
    if arm != 'main':
        # CPU-only prebuild. Import the Godot project in the GPU phase below.
        run(['cargo', 'build', '--release', '-j', '4', '-p', 'cubarium-godot'],
            log=logdir / 'extension.log')
        (tree / 'game/bin').mkdir(exist_ok=True)
        shutil.copy2(tree / 'target/release/libcubarium_godot.so', tree / 'game/bin/libcubarium_godot.so')
        (tree / 'game/.godot').mkdir(exist_ok=True)
        (tree / 'game/.godot/extension_list.cfg').write_text('res://cubarium.gdextension\n')
    if arm == 'fixed':
        run(['cargo', 'test', '--release', '-p', 'cubarium-gpu', '--features', 'rtx', '--lib', '--no-run', '-j', '4'],
            log=logdir / 'test-build.log')
    (logdir / 'tree.txt').write_text(str(tree) + '\n')


def worker_draw(arm, out, tip, source):
    tree = Path.cwd()
    test_error = None
    if arm == 'fixed':
        smoke = out / 'smoke'
        smoke.mkdir(exist_ok=True)
        run([tree / 'scripts/run-study.py', '--slot', '0', '--',
             tree / 'target/release/examples/wrap_capture', smoke,
             tree / 'config/desktop/terrarium.toml', ORIGINAL / 'seed/torus-saves/Torus shots',
             out / 'torus-4k.json', '160', '90'], log=smoke / 'gpu.log')
        expression = ('test(/plant_dispatch_visits/) | test(/the_life_shaders_validate/) | '
                      'test(/the_hardware_sun_plant_shader_validates/) | '
                      'test(/the_split_plant_shade_draws_the_single_pass_picture_with_and_past_its_room/)')
        try:
            run(['cargo', 'nextest', 'run', '--release', '-j', '4', '-p', 'cubarium-gpu', '--features', 'rtx',
                 '--lib', '-E', expression], log=out / 'tests.log')
        except subprocess.CalledProcessError as error:
            test_error = error
    variants = ('fixed', 'single-pass') if arm == 'fixed' else (arm,)
    for variant in variants:
        for case in CASES:
            w, h = (1920, 1080) if case.endswith('1080') else (3840, 2160)
            slot = ORIGINAL / 'seed' / ('saves/Autosave' if case.startswith('strip') else 'torus-saves/Torus shots')
            dest = out / 'core' / variant / case
            dest.mkdir(parents=True, exist_ok=True)
            command = [tree / 'scripts/run-study.py', '--slot', '0', '--',
                       tree / 'target/release/examples/wrap_capture', dest,
                       tree / 'config/desktop/terrarium.toml', slot, out / f'{case}.json', str(w), str(h)]
            run(command, env={'PLANTS4K_UNSPLIT': '1'} if variant == 'single-pass' else {}, log=dest / 'gpu.log')
    if arm in ('main', 'base-repeat'):
        return
    run([shutil.which('godot') or 'godot4', '--headless', '--path', tree / 'game', '--import'],
        log=out / 'app' / arm / 'import.log')
    for case in CASES:
        w, h = (1920, 1080) if case.endswith('1080') else (3840, 2160)
        dest = out / 'app' / arm / case
        dest.mkdir(parents=True, exist_ok=True)
        seed = ORIGINAL / 'seed'
        slot_name = 'Autosave' if case.startswith('strip') else 'Torus shots'
        saves = dest / 'saves'
        saves.mkdir()
        shutil.copytree(seed / ('saves' if case.startswith('strip') else 'torus-saves') / slot_name, saves / slot_name)
        cfg = dest / 'shell.cfg'
        shutil.copy2(seed / ('shell.cfg' if case.startswith('strip') else 'torus.cfg'), cfg)
        # Every Godot window lives only on the wrapper's private Xvfb display.
        run([tree / 'scripts/hidden.sh', tree / 'scripts/run-study.py', '--slot', '0', '--',
             tree / 'scripts/run-game.sh', '--resolution', f'{w}x{h}',
             '--script', 'res://tests/plants_4k_shots.gd', '--', '--out', dest, '--saves', saves,
             '--cfg', cfg, '--slot', slot_name, '--cameras', out / f'{case}.json'],
            env={'CUBARIUM_GODOT_GPU': '1'}, log=dest / 'gpu.log')
    if test_error:
        raise test_error


def compare(out):
    import numpy as np
    from PIL import Image, ImageDraw, ImageFont
    font = ImageFont.truetype('/usr/share/fonts/TTF/DejaVuSans.ttf', 30)
    small = ImageFont.truetype('/usr/share/fonts/TTF/DejaVuSans.ttf', 24)
    sheets = out / 'sheets'
    sheets.mkdir(exist_ok=True)
    lines = []
    for kind, left, right in (('core', 'base', 'fixed'), ('core', 'base', 'base-repeat'),
                              ('core', 'fixed', 'single-pass'), ('core', 'main', 'single-pass'),
                              ('app', 'base', 'fixed')):
        for case in CASES:
            cams = json.loads((out / f'{case}.json').read_text())
            for cam in cams:
                name = cam['name']
                lp, rp = (out / kind / arm / case / f'{name}.png' for arm in (left, right))
                if not lp.exists() or not rp.exists():
                    lines.append(f'{kind} {case} {name}: MISSING {lp if not lp.exists() else rp}')
                    continue
                a = np.array(Image.open(lp).convert('RGB'), dtype=np.int16)
                b = np.array(Image.open(rp).convert('RGB'), dtype=np.int16)
                assert a.shape == b.shape
                delta = np.abs(a - b)
                mask = delta.max(axis=2) != 0
                ys, xs = np.where(mask)
                bbox = None if not len(xs) else (int(xs.min()), int(ys.min()), int(xs.max()) + 1, int(ys.max()) + 1)
                label = f'{kind} {case} {name}: {left} vs {right}'
                lines.append(f'{label}: {"DIFFER" if bbox else "IDENTICAL"} pixels {int(mask.sum())} max {int(delta.max())} mean {float(delta.mean()):.6f} bbox {bbox}')
                if right in ('base-repeat', 'single-pass') and left != 'main' and not bbox:
                    continue
                sheet = Image.new('RGB', (2880, 684), '#171b20')
                draw = ImageDraw.Draw(sheet)
                draw.text((18, 12), label, font=font, fill='white')
                pictures = [Image.fromarray(a.astype('uint8')), Image.fromarray(b.astype('uint8')),
                            Image.fromarray(np.clip(delta * 4, 0, 255).astype('uint8'))]
                for i, (title, picture) in enumerate(zip((left, right, 'difference x4'), pictures)):
                    draw.text((i * 960 + 18, 65), title, font=font, fill='white')
                    sheet.paste(picture.resize((960, 540), Image.Resampling.LANCZOS), (i * 960, 114))
                filename = f'{kind}-{case}-{name}-{left}-vs-{right}'
                sheet.save(sheets / f'{filename}.png')
                if bbox:
                    # Centre a 384-square crop on the greatest total channel error.
                    y, x = np.unravel_index(delta.sum(axis=2).argmax(), mask.shape)
                    x0, y0 = max(0, min(int(x) - 192, a.shape[1] - 384)), max(0, min(int(y) - 192, a.shape[0] - 384))
                    crop = Image.new('RGB', (2304, 880), '#171b20')
                    d = ImageDraw.Draw(crop)
                    d.text((18, 12), label, font=small, fill='white')
                    for i, (title, picture) in enumerate(zip((left, right, 'difference x4'), pictures)):
                        d.text((i * 768 + 18, 65), title, font=font, fill='white')
                        crop.paste(picture.crop((x0, y0, x0 + 384, y0 + 384)).resize((768, 768), Image.Resampling.NEAREST), (i * 768, 112))
                    crop.save(sheets / f'{filename}-crop2x.png')
    (out / 'compare.txt').write_text('\n'.join(lines) + '\n')
    counts = []
    for path in sorted((out / 'core').glob('*/*/counts.txt')):
        counts += [str(path.relative_to(out)), path.read_text()]
    (out / 'counts.txt').write_text('\n'.join(counts))
    (out / 'timings.txt').write_text('Shared 5090: indicative only; execution order base/fixed/base-repeat/main.\n' + '\n'.join(counts))
    # Explicitly surface any 1080p change and disagreement with the original single pass.
    critical = [l for l in lines if 'DIFFER' in l and l.startswith('core ') and
                ('fixed vs single-pass' in l or ('torus-1080' in l and 'base vs fixed' in l))]
    (out / 'review.txt').write_text('\n'.join(critical) + ('\n' if critical else 'No core 1080p change or single-pass disagreement.\n'))
    if any('MISSING' in line for line in lines):
        raise RuntimeError('missing panels; see compare.txt')


def main(mode, out, base, tip, main_commit, source):
    out.mkdir(parents=True, exist_ok=True)
    commits = [('base', base), ('fixed', tip), ('main', main_commit)]
    if mode == 'prebuild':
        recorded_cameras(out)
        (out / 'commits.json').write_text(json.dumps(dict(commits), indent=2) + '\n')
        failures = []
        for arm, commit in commits:
            try:
                snapshot('build', arm, commit, out, tip, source)
                (out / 'build' / arm / 'READY').write_text(commit + '\n')
            except Exception as error:
                failures.append(f'build {arm}: {error}')
        (out / 'prebuild-failures.json').write_text(json.dumps(failures) + '\n')
        return
    failures = json.loads((out / 'prebuild-failures.json').read_text())
    # One uninterrupted chain; failures of an arm do not discard other arms' evidence.
    for arm, commit in [('base', base), ('fixed', tip), ('base-repeat', base), ('main', main_commit)]:
        build_arm = 'base' if arm == 'base-repeat' else arm
        if not (out / 'build' / build_arm / 'READY').exists():
            continue
        try:
            snapshot('draw', arm, commit, out, tip, source)
        except Exception as error:
            failures.append(f'{arm}: {error}')
    try:
        compare(out)
    except Exception as error:
        failures.append(f'compare: {error}')
    (out / 'failures.txt').write_text('\n'.join(failures) + '\n')
    result = 'FAILED: ' + '; '.join(failures) if failures else 'captures, counts, tests and comparisons complete'
    (out / 'DONE').write_text(result + '\n')
    (out / 'run').mkdir(exist_ok=True)
    (out / 'run/DONE').write_text(result + '\n')
    raise SystemExit(bool(failures))


if __name__ == '__main__':
    if sys.argv[1].startswith('worker-'):
        _, mode, arm, out, tip, source = sys.argv
        (worker_build if mode == 'worker-build' else worker_draw)(arm, Path(out), tip, Path(source))
    else:
        _, mode, out, base, tip, main_commit, source = sys.argv
        assert mode in ('prebuild', 'run'), mode
        main(mode, Path(out), base, tip, main_commit, Path(source))
