#!/usr/bin/env python3
"""One labd job: isolated builds, shared rect evidence, then exclusive A/B/A timings.

Usage: vram-layer-a.py prebuild|run|timing OUT BASE TIP MARKER
Both renderer commits get the same tip-owned measurement-only example overlay.
Settled views hold their state for two quiet windows (481 redraws). The far app
arm keeps only the named herd; normal views retain all of the saved world's animals.
"""

import csv
from contextlib import contextmanager
import fcntl
import hashlib
import json
import os
import shutil
from pathlib import Path
import subprocess
import sys

TREE = Path(__file__).resolve().parents[2]
MAIN = Path('/home/wrysk/wryskware/cubarium')
FREE = MAIN / 'runs/free-water-2026-10-23'
WRAP = MAIN / 'runs/wrap-core-2026-10-23/torus512/save'
MODELS = MAIN / 'art/gen/runs/fine-voxel-2026-10-23/models'
RIG = MAIN / 'art/gen/runs/frondgrazer-rig-2026-10-24/rig'
EXAMPLES = ('free_water_capture', 'wrap_capture', 'layer_b_capture', 'fine_voxel_capture')
SIZES = ((1920, 1080), (3840, 2160))
ROLL_FILTER = 'test(/wrap::a_torus_and_its_rolled_copy_draw_the_same_picture/)'
OWN_FILTER = 'test(/core_tests::.*::layer_a_/) | test(/layer_b::tests::/)'
HARNESS = [f'crates/cubarium/examples/{name}.rs' for name in EXAMPLES]
HARNESS += ['crates/cubarium/examples/support/layer_a_study.rs']


def run(argv, log, *, cwd=TREE, env=None, limit=7200):
    argv = list(map(str, argv))
    print('+', ' '.join(argv), flush=True)
    log.parent.mkdir(parents=True, exist_ok=True)
    with log.open('w') as stream:
        subprocess.run(argv, cwd=cwd, env=os.environ | {'RAYON_NUM_THREADS': '4'} | (env or {}),
                       stdout=stream, stderr=subprocess.STDOUT, check=True, timeout=limit)


def snap(commit, out, command, artifacts=False):
    argv = [sys.executable, TREE / 'scripts/lab/labkit/snaprun.py', '--repo', TREE,
            '--commit', commit, '--slots', '/build/labd/slots', '--slot-count', '3',
            '--slot-wait-s', '1800', '--seed', TREE / 'target', '--profile', 'release', '--out', out]
    if artifacts:
        for name in EXAMPLES:
            argv += ['--artifact', f'{name}=release/examples/{name}']
    return [*argv, '--', *command]


def prebuild(out, commits):
    out.mkdir(parents=True, exist_ok=True)
    (out / 'commits.json').write_text(json.dumps(commits, indent=2) + '\n')
    inputs = out / 'inputs'
    inputs.mkdir(exist_ok=True)
    for name in HARNESS:
        dest = inputs / 'harness' / name
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_bytes(subprocess.check_output(['git', 'show', f'{commits["tip"]}:{name}'], cwd=TREE))
    (inputs / 'free.toml').write_bytes((FREE / 'fw-config.toml').read_bytes())
    config = 'config/desktop/terrarium-512.toml'
    configs = [subprocess.check_output(['git', 'show', f'{sha}:{config}'], cwd=TREE)
               for sha in commits.values()]
    if configs[0] != configs[1]:
        raise RuntimeError('the two arms have different torus configs')
    (inputs / 'torus.toml').write_bytes(configs[0])
    manifest = {'models': str(MODELS), 'rig': str(RIG), 'saves': {}, 'configs': {}}
    for path in (FREE / 'world', WRAP):
        # Hash the named save files without copying the saved worlds.
        manifest['saves'][str(path)] = {
            str(p.relative_to(path)): hashlib.sha256(p.read_bytes()).hexdigest()
            for p in sorted(path.rglob('*')) if p.is_file()
        } if path.is_dir() else hashlib.sha256(path.read_bytes()).hexdigest()
    for p in inputs.glob('*.toml'):
        manifest['configs'][p.name] = hashlib.sha256(p.read_bytes()).hexdigest()
    manifest['harness_overlay'] = {p: hashlib.sha256((inputs / 'harness' / p).read_bytes()).hexdigest() for p in HARNESS}
    if not MODELS.is_dir() or not RIG.is_dir():
        raise RuntimeError('missing fine model or rig assets')
    (inputs / 'manifest.json').write_text(json.dumps(manifest, indent=2) + '\n')
    for arm, sha in commits.items():
        run(snap(sha, out / 'bin' / arm,
                 [sys.executable, __file__, 'build-worker', out, arm], artifacts=True),
            out / f'build-{arm}.log', limit=14400)


def build_worker(out, arm):
    # Archive the real commit's GPU tests BEFORE overlaying example-only measurement code.
    run(['cargo', 'nextest', 'archive', '--release', '-p', 'cubarium-gpu', '--lib',
         '--archive-file', out / f'gpu-tests-{arm}.tar.zst'], out / f'build-tests-{arm}.log',
        cwd=Path.cwd(), limit=14400)
    command = ['cargo', 'build', '--release', '-p', 'cubarium', '--features', 'rtx']
    for name in EXAMPLES:
        command += ['--example', name]
    with measurement_overlay(out):
        run(command, out / f'cargo-{arm}.log', cwd=Path.cwd(), limit=14400)


@contextmanager
def measurement_overlay(out):
    # snaprun normally SHARES same-commit slots. Upgrade its inherited lease while
    # overlaying examples, then restore source before other jobs can join this slot.
    leases = []
    for entry in Path('/proc/self/fd').iterdir():
        try:
            target = entry.resolve(strict=True)
        except FileNotFoundError:
            continue
        if target.parent == Path('/build/labd/slots') and target.suffix == '.lock' and target.stem.isdigit():
            leases.append(int(entry.name))
    if len(leases) != 1:
        raise RuntimeError(f'expected one inherited snaprun lease, got {leases}')
    fd = leases[0]
    # Conversions can briefly release the old lock; block slot selection across them.
    with Path('/build/labd/slots/pool.lock').open('a') as pool:
        fcntl.flock(pool, fcntl.LOCK_EX)
        fcntl.flock(fd, fcntl.LOCK_EX)
    before = {}
    try:
        for name in HARNESS:
            dest = Path.cwd() / name
            before[dest] = dest.read_bytes() if dest.exists() else None
            dest.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(out / 'inputs/harness' / name, dest)
        yield
    finally:
        for dest, data in before.items():
            if data is None:
                dest.unlink()
            else:
                dest.write_bytes(data)
        with Path('/build/labd/slots/pool.lock').open('a') as pool:
            fcntl.flock(pool, fcntl.LOCK_EX)
            fcntl.flock(fd, fcntl.LOCK_SH)


def capture(out, arm, name, child, args, env=None):
    child.mkdir(parents=True, exist_ok=True)
    command = [sys.executable, TREE / 'scripts/run-study.py', '--slot', '1', '--',
               out / 'bin' / arm / 'artifact' / name, *args]
    (child / 'command.json').write_text(json.dumps(list(map(str, command)), indent=2) + '\n')
    run(command, child / 'capture.log', env={'CUBARIUM_LAYER_A_TRACE': '1'} | (env or {}))


def font(size):
    from PIL import ImageFont
    return ImageFont.truetype('/usr/share/fonts/TTF/DejaVuSans.ttf', size)


def compare(a, b, label, sheets):
    import numpy as np
    from PIL import Image, ImageDraw
    raw_equal = a.read_bytes() == b.read_bytes()
    aa, bb = Image.open(a).convert('RGB'), Image.open(b).convert('RGB')
    if aa.size != bb.size:
        raise RuntimeError(f'{label}: image sizes differ')
    delta = np.abs(np.asarray(aa, dtype=np.int16) - np.asarray(bb, dtype=np.int16))
    ys, xs = np.nonzero(delta.max(axis=2))
    box = None if not len(xs) else (int(xs.min()), int(ys.min()), int(xs.max()) + 1, int(ys.max()) + 1)
    line = (f'{"IDENTICAL" if raw_equal else "DIFFER"} {label}: pixels={len(xs)} '
            f'max={delta.max()}/255 mean={delta.mean():.9f}/255 bbox={box} byte_equal={raw_equal}')
    if box:
        # Find the most-changed 128-pixel block, then show a 2x crop around it.
        score = delta.sum(axis=2)
        blocks = [(int(score[y:y+128, x:x+128].sum()), x, y)
                  for y in range(0, aa.height, 128) for x in range(0, aa.width, 128)]
        _, x, y = max(blocks)
        cw, ch = min(384, aa.width), min(256, aa.height)
        x = max(0, min(aa.width - cw, x + 64 - cw // 2))
        y = max(0, min(aa.height - ch, y + 64 - ch // 2))
        crop = (x, y, x + cw, y + ch)
        diff = Image.fromarray(np.minimum(delta * 4, 255).astype('uint8'))
        sheet = Image.new('RGB', (cw * 6, ch * 2 + 120), '#141324')
        draw = ImageDraw.Draw(sheet)
        draw.text((16, 8), label, font=font(24), fill='white')
        draw.text((16, 42), f'{len(xs)} pixels; max {delta.max()}/255; crop {crop}', font=font(22), fill='white')
        for i, (im, title) in enumerate(((aa, 'main'), (bb, 'main repeat' if label.startswith('noise/') else 'tip'), (diff, 'difference x4'))):
            draw.text((i * cw * 2 + 16, 82), title, font=font(26), fill='white')
            sheet.paste(im.crop(crop).resize((cw * 2, ch * 2), Image.Resampling.NEAREST), (i * cw * 2, 120))
        sheets.mkdir(parents=True, exist_ok=True)
        sheet.save(sheets / (label.replace('/', '-') + '.png'))
    return line


def compare_set(left, right, label, sheets):
    a = {p.name: p for p in left.glob('*.png')}
    b = {p.name: p for p in right.glob('*.png')}
    if not a or a.keys() != b.keys():
        raise RuntimeError(f'{label}: empty or mismatched capture lists')
    return [compare(a[n], b[n], f'{label}/{n}', sheets) for n in sorted(a)]


def motion(left, right, dest):
    from PIL import Image, ImageDraw
    paths = sorted(left.glob('*.png'))
    command = ['ffmpeg', '-y', '-loglevel', 'error', '-f', 'rawvideo', '-pix_fmt', 'rgb24',
               '-s', '1920x600', '-r', '6', '-i', '-', '-c:v', 'libx264', '-threads', '4',
               '-preset', 'medium', '-crf', '12', '-pix_fmt', 'yuv444p', str(dest)]
    with subprocess.Popen(command, stdin=subprocess.PIPE) as ff:
        try:
            for path in paths:
                frame = Image.new('RGB', (1920, 600), '#141324')
                draw = ImageDraw.Draw(frame)
                for i, (root, arm) in enumerate(((left, 'main'), (right, 'tip'))):
                    draw.text((i * 960 + 20, 12), f'{arm}: {path.stem}', font=font(28), fill='white')
                    with Image.open(root / path.name) as im:
                        frame.paste(im.convert('RGB').resize((960, 540)), (i * 960, 60))
                ff.stdin.write(frame.tobytes())
            ff.stdin.close()
            if ff.wait(timeout=300):
                raise RuntimeError('motion encoder failed')
        except BaseException:
            ff.kill()
            ff.wait()
            raise


def shared(out, commits):
    # Bounded first, including the changed SKIN and LIVE fragment paths.
    for arm in commits:
        child = out / arm / 'app-smoke'
        capture(out, arm, 'fine_voxel_capture', child,
                ['app-smoke', child, '--config', out / 'inputs/torus.toml',
                 '--models', MODELS, '--rig', RIG, '--only', 'films'])
        child = out / arm / 'herd-160x90'
        capture(out, arm, 'layer_b_capture', child,
                [child, out / 'inputs/free.toml', FREE / 'world', 160, 90], {'LAYER_A_SETTLE': '1'})
    test_results = {}
    for arm, group, expression in [('main', 'torus', ROLL_FILTER), ('tip', 'torus', ROLL_FILTER), ('tip', 'layer-a', OWN_FILTER)]:
        key = f'{arm}-{group}'
        try:
            run(['cargo', 'nextest', 'run', '--archive-file', out / f'gpu-tests-{arm}.tar.zst',
                 '--workspace-remap', TREE, '--test-threads', '1', '--no-fail-fast', '-E', expression],
                out / f'gpu-tests-{key}.log', limit=14400)
            test_results[key] = 0
        except subprocess.CalledProcessError as error:
            test_results[key] = error.returncode
    (out / 'gpu-tests.json').write_text(json.dumps(test_results, indent=2) + '\n')
    comparisons = compare_set(out / 'main/app-smoke', out / 'tip/app-smoke', 'app-smoke', out / 'sheets')
    memory = ['size\tview\tarm\tframe\tstep\tallocated\tlayer_a\tlayer_b']
    for w, h in SIZES:
        label = f'{w}x{h}'
        for arm in commits:
            root = out / arm / label
            child = root / 'free'
            capture(out, arm, 'free_water_capture', child,
                    [child, out / 'inputs/free.toml', FREE / 'world', w, h], {'FWC_SKIP_TIMING': '1', 'LAYER_A_SETTLE': '1'})
            child = root / 'wrap'
            capture(out, arm, 'wrap_capture', child, [child, out / 'inputs/torus.toml', WRAP, w, h], {'LAYER_A_SETTLE': '1'})
            for scene, config, save in (('herd-ring', 'free.toml', FREE / 'world'),
                                         ('herd-torus', 'torus.toml', WRAP)):
                child = root / scene
                capture(out, arm, 'layer_b_capture', child, [child, out / 'inputs' / config, save, w, h], {'LAYER_A_SETTLE': '1'})
                for row in (child / 'memory.tsv').read_text().splitlines()[1:]:
                    memory.append(f'{label}\t{scene}\t{arm}\t{row}')
        # Main vs main exposes the known whole-ring/torus water noise independently.
        child = out / 'main-repeat' / label / 'wrap'
        capture(out, 'main', 'wrap_capture', child, [child, out / 'inputs/torus.toml', WRAP, w, h], {'LAYER_A_SETTLE': '1'})
        comparisons += compare_set(out / 'main' / label / 'wrap/panels', child / 'panels',
                                   f'noise/{label}/wrap', out / 'noise-sheets')
        for group, directory in (('free', 'frames'), ('wrap', 'panels'),
                                 ('herd-ring', 'frames'), ('herd-torus', 'frames')):
            a, b = (out / arm / label / group / directory for arm in ('main', 'tip'))
            comparisons += compare_set(a, b, f'{label}/{group}', out / 'sheets')
            if group.startswith('herd-'):
                motion(a, b, out / f'{label}-{group}-main-tip.mp4')
    (out / 'compare.txt').write_text('\n'.join(comparisons) + '\n')
    (out / 'memory.tsv').write_text('\n'.join(memory) + '\n')
    for arm, commit in commits.items():
        # Run the unchanged live-vram.py from that exact commit, with its HEAD guard.
        run(snap(commit, out / 'vram-slot' / arm,
                 [sys.executable, __file__, 'live-worker', out, arm, commit]),
            out / f'app-vram-{arm}.log', limit=14400)
    for w, h in SIZES:
        for style in ('off', 'skin', 'live'):
            for root in ('app-vram', 'app-vram-far'):
                a, b = (out / arm / root / f'{w}x{h}-{style}' for arm in ('main', 'tip'))
                comparisons += compare_set(a, b, f'{w}x{h}/{root}/{style}', out / 'sheets')
    (out / 'compare.txt').write_text('\n'.join(comparisons) + '\n')
    with (out / 'app-vram-deltas.tsv').open('w') as stream:
        rows = csv.writer(stream, delimiter='\t')
        rows.writerow(('size', 'view', 'arm', 'phase', 'main_allocated', 'tip_allocated', 'delta', 'main_layer_a', 'tip_layer_a'))
        for w, h in SIZES:
            for view in ('app-vram', 'app-vram-far'):
                for arm in ('off', 'skin', 'live'):
                    for phase in ('before-quiet', 'after-quiet', 'drawn', 'settled'):
                        reports = [json.loads((out / name / view / f'{w}x{h}-{arm}' / f'{phase}-allocations.json').read_text())
                                   for name in ('main', 'tip')]
                        totals = [r['allocated_bytes'] for r in reports]
                        layer = [layer_bytes(r) for r in reports]
                        rows.writerow((f'{w}x{h}', view, arm, phase, *totals, totals[1] - totals[0], *layer))
    allocation_summary(out)
    (out / 'SHARED-DONE').write_text('read compare.txt, sheets/, memory.tsv, settled-allocations.tsv, app-vram-deltas.tsv and gpu-tests*.log\n')


def live_worker(out, arm, commit):
    for view in ('app-vram', 'app-vram-far'):
        run([sys.executable, 'scripts/studies/live-vram.py', '--binary',
             out / 'bin' / arm / 'artifact/fine_voxel_capture', '--commit', commit,
             '--out', out / arm / view, '--config', out / 'inputs/torus.toml',
             '--models', MODELS, '--rig', RIG], out / f'{view}-worker-{arm}.log', cwd=Path.cwd(), limit=14400,
            env={'LAYER_A_SETTLE': '1', 'CUBARIUM_LAYER_A_TRACE': '1'} | ({'LAYER_A_FAR': '1'} if view.endswith('-far') else {}))


def layer_bytes(report):
    return sum(a['bytes'] for a in report['allocations'] if a['label'].startswith('core animals A '))


def allocation_summary(out):
    lines = ['size\tview\tphase\tmain_layer_a\ttip_layer_a\tsaved_bytes']
    failures = []
    for w, h in SIZES:
        size = f'{w}x{h}'
        for group in ('free', 'wrap', 'herd-ring', 'herd-torus'):
            root = out / 'tip' / size / group / 'allocations'
            paths = sorted(root.glob('*.json'))
            if not paths or (group.startswith('herd-') and not (root / 'far-herd.json').is_file()):
                raise RuntimeError(f'{size} {group}: missing allocation evidence')
            for p in paths:
                base = json.loads((out / 'main' / size / group / 'allocations' / p.name).read_text())
                tip = json.loads(p.read_text())
                a, b = layer_bytes(base), layer_bytes(tip)
                lines.append(f'{size}\t{group}\t{p.stem}\t{a}\t{b}\t{a-b}')
                if group.startswith('herd-') and p.stem == 'far-herd' and b >= a // 4:
                    failures.append(f'{size} {group}: far herd never got a small layer: main {a}, tip {b}')
        for style in ('off', 'skin', 'live'):
            values = [layer_bytes(json.loads((out / arm / 'app-vram-far' / f'{size}-{style}' / 'settled-allocations.json').read_text())) for arm in ('main', 'tip')]
            if values[1] >= values[0] // 4:
                failures.append(f'{size} far {style}: main {values[0]}, tip {values[1]}')
    (out / 'settled-allocations.tsv').write_text('\n'.join(lines) + '\n')
    # Recorded, not raised here: the exclusive timing phase still runs, then fails the job.
    (out / 'tripwire.txt').write_text(''.join(f'{f}; read capture.log traces\n' for f in failures))


def timing(out, marker):
    lines = ['Exclusive 5090: main / tip / main-repeat. GPU timestamps; process-to-process scene variation applies.']
    for label, arm in (('main', 'main'), ('tip', 'tip'), ('main-repeat', 'main')):
        root = out / 'timing' / label
        child = root / 'app'
        capture(out, arm, 'fine_voxel_capture', child,
                ['app', child, '--config', out / 'inputs/torus.toml', '--models', MODELS,
                 '--rig', RIG, '--only', 'timing'])
        lines += [f'\n{label}: app herd, 4K and 1080p, off/SKIN/LIVE', (child / 'cost.txt').read_text()]
        for w, h in SIZES:
            child = root / f'free-{w}x{h}'
            capture(out, arm, 'free_water_capture', child,
                    [child, out / 'inputs/free.toml', FREE / 'world', w, h], {'FWC_TIMING_ONLY': '1', 'LAYER_A_SETTLE': '1'})
            lines += [f'\n{label}: saved sparse/dense views, {w}x{h}', (child / 'times.txt').read_text()]
    (out / 'timings.txt').write_text('\n'.join(lines) + '\n')
    tests = json.loads((out / 'gpu-tests.json').read_text())
    tripwire = (out / 'tripwire.txt').read_text().strip()
    if tripwire:
        raise RuntimeError(f'allocation tripwire (timings retained): {tripwire}')
    if tests['tip-layer-a'] or tests['main-torus'] not in (0, 100) or tests['tip-torus'] not in (0, 100):
        raise RuntimeError('GPU tests failed: read gpu-tests*.log; captures and timings retained')
    if tests['main-torus'] == 0 and tests['tip-torus'] != 0:
        raise RuntimeError('torus test regressed on tip; read gpu-tests*.log')
    verdict = 'baseline torus test also fails on main' if tests['main-torus'] else 'baseline torus test passes on main'
    (out / 'torus-verdict.txt').write_text(f'{verdict}; return codes {tests}; compare tip layer-A isolation test\n')
    note = 'complete: compare.txt, sheets/, settled-allocations.tsv, app-vram-deltas.tsv, memory.tsv, timings.txt, gpu-tests*.log, torus-verdict.txt; visibility remains to be reviewed\n'
    (out / 'DONE').write_text(note)
    marker.parent.mkdir(parents=True, exist_ok=True)
    marker.write_text(note)


if __name__ == '__main__':
    mode, out = sys.argv[1], Path(sys.argv[2]).resolve()
    if mode == 'build-worker':
        build_worker(out, sys.argv[3])
    elif mode == 'live-worker':
        live_worker(out, sys.argv[3], sys.argv[4])
    else:
        commits = dict(main=sys.argv[3], tip=sys.argv[4])
        try:
            if mode == 'prebuild':
                prebuild(out, commits)
            elif mode == 'run':
                shared(out, commits)
            elif mode == 'timing':
                timing(out, Path(sys.argv[5]))
            else:
                raise ValueError(f'unknown phase {mode}')
        except Exception as error:
            out.mkdir(parents=True, exist_ok=True)
            (out / 'FAILED').write_text(f'{mode}: {type(error).__name__}: {error}\n')
            raise
