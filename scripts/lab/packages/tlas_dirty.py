#!/usr/bin/env python3
"""One labd job: isolated CPU prebuild, then headless base/tip/base exactness captures."""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys

BASE = '35e66dc6'
MAIN = Path('/home/wrysk/wryskware/cubarium')
FREE_SAVE = MAIN / 'runs/free-water-2026-10-23/world'
FREE_CFG = FREE_SAVE.parent / 'fw-config.toml'
WRAP_SAVE = MAIN / 'runs/wrap-core-2026-10-23/torus512/save'
EXAMPLES = ('free_water_capture', 'wrap_capture')


def run(argv, *, log=None, env=None, cwd=None, seconds=270):
    print('+', ' '.join(map(str, argv)), flush=True)
    with open(log, 'w') if log else open(os.devnull, 'w') as stream:
        subprocess.run(list(map(str, argv)), check=True, cwd=cwd,
                       env=os.environ | (env or {}), timeout=seconds,
                       stdout=stream if log else None,
                       stderr=subprocess.STDOUT if log else None)


def git(repo, *args):
    return subprocess.check_output(['git', '-C', str(repo), *args]).decode().strip()


def worker(source, out, tip, arm):
    """Only snaprun's leased, task-owned checkout is edited; baseline changes are counters."""
    tree = Path.cwd()
    originals = {}
    try:
        names = [f'crates/cubarium/examples/{name}.rs' for name in EXAMPLES]
        names += ['crates/cubarium/examples/support/tlas_capture.rs']
        for relative in names:
            path = tree / relative
            originals[path] = path.read_bytes() if path.exists() else None
            text = subprocess.check_output(['git', '-C', str(source), 'show', f'{tip}:{relative}']).decode()
            text = text.replace('SimConfig::with_threads(8)', 'SimConfig::with_threads(4)')
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text)
        if arm == 'base':
            path = tree / 'crates/cubarium-gpu/src/wgpu_backend/mesh_core/rtx.rs'
            originals[path] = path.read_bytes()
            text = path.read_text()
            old = '    pub instances: usize,'
            assert text.count(old) == 1
            text = text.replace(old, old + '\n    pub slots_written: usize,\n    pub slots_total: usize,')
            old = '        out.instances = instances;'
            assert text.count(old) == 1
            # Instrument assignments in the original full-rewrite loop. No build/shade change.
            text = text.replace(old, old + '\n        out.slots_total = 2 * n * (1 + 2 * self.side_laps as usize) * (1 + 2 * self.side_laps_z as usize);\n        out.slots_written = out.slots_total;')
            path.write_text(text)
        args = ['cargo', 'build', '--release', '-p', 'cubarium', '--features', 'rtx']
        for name in EXAMPLES:
            args += ['--example', name]
        run(args, log=out / f'{arm}-build.log')
    finally:
        for path, content in originals.items():
            if content is None:
                path.unlink(missing_ok=True)
            else:
                path.write_bytes(content)


def prebuild(source, out, tip):
    out.mkdir(parents=True, exist_ok=True)
    commits = {'base': git(source, 'rev-parse', BASE), 'tip': tip}
    inputs = {'commits': commits, 'config': str(FREE_CFG), 'save': str(FREE_SAVE),
              'wrap_save': str(WRAP_SAVE), 'edit': 'remove top solid voxel at width/2+3, depth/2+3, without ticks'}
    for name, path in [('free_config', FREE_CFG), ('free_world', FREE_SAVE / 'world.bin'),
                       ('wrap_world', WRAP_SAVE / 'world.bin')]:
        inputs[name + '_sha256'] = hashlib.sha256(path.read_bytes()).hexdigest()
    (out / 'inputs.json').write_text(json.dumps(inputs, indent=2) + '\n')
    for arm in ('base', 'tip'):
        artifacts = out / 'bin' / arm
        args = ['python3', source / 'scripts/lab/labkit/snaprun.py', '--repo', source,
                '--commit', commits[arm], '--slots', f'/build/labd/tlas-dirty-2026-10-25-{arm}',
                '--slot-count', '1', '--seed', source / 'target', '--out', artifacts]
        for name in EXAMPLES:
            args += ['--artifact', f'{name}=release/examples/{name}']
        args += ['--', 'python3', Path(__file__).resolve(), 'worker', source, out, tip, arm]
        # This detached prebuild may span two bounded Cargo commands plus snapshot setup.
        run(args, seconds=1200)


def compare(out):
    from PIL import Image
    lines, differs, noise = [], False, []
    for resolution in ('1080p', '4k'):
        for example, group, count in [('free_water_capture', 'frames', 9), ('wrap_capture', 'panels', 10)]:
            left = out / 'base1' / resolution / example / group
            names = {p.name for p in left.glob('*.png')}
            if len(names) != count:
                raise ValueError(f'{left}: expected {count} panels, got {len(names)}')
            for arm in ('tip', 'base2'):
                right = out / arm / resolution / example / group
                if names != {p.name for p in right.glob('*.png')}:
                    raise ValueError(f'{right}: panel set differs')
            for name in sorted(names):
                baseline_unstable = ((left / name).read_bytes() !=
                                     (out / 'base2' / resolution / example / group / name).read_bytes())
                ignored = (resolution == '4k' and example == 'wrap_capture' and
                           name in ('whole-ring.png', 'whole-torus.png') and baseline_unstable)
                if ignored:
                    noise.append(f'{resolution}/{example}/{name}')
                for arm in ('tip', 'base2'):
                    right = out / arm / resolution / example / group
                    a, b = (left / name).read_bytes(), (right / name).read_bytes()
                    same = a == b
                    pixels = 0
                    if not same:
                        aa = Image.open(left / name).convert('RGBA').tobytes()
                        bb = Image.open(right / name).convert('RGBA').tobytes()
                        pixels = sum(aa[i:i+4] != bb[i:i+4] for i in range(0, len(aa), 4))
                    differs |= not same and not ignored
                    note = ' NOISE (base1 != base2 on this allowed 4K whole panel; excluded from parity gate)' if ignored else ''
                    lines.append(f'{arm}/{resolution}/{example}/{name}: {"IDENTICAL" if same else "DIFFER"} differing_pixels={pixels} png_bytes_equal={same}{note}')
    (out / 'compare.txt').write_text('\n'.join(lines) + '\n')
    if differs:
        raise ValueError('PNG parity failed: read compare.txt; do not merge')
    return noise


def capture(source, out):
    inputs = json.loads((out / 'inputs.json').read_text())
    tip = inputs['commits']['tip']
    # Keep configuration paired with the same save, and identical on both arms.
    wrap_cfg = out / 'wrap.toml'
    wrap_cfg.write_text(subprocess.check_output(['git', '-C', str(source), 'show',
                                                f'{tip}:config/desktop/terrarium-512.toml']).decode())
    cases = [('free_water_capture', FREE_CFG, FREE_SAVE), ('wrap_capture', wrap_cfg, WRAP_SAVE)]
    # First GPU work is a bounded low-resolution probe, before full-resolution capture.
    for arm in ('base', 'tip'):
        for example, config, save in cases:
            dest = out / 'smoke' / arm / example
            dest.mkdir(parents=True, exist_ok=True)
            env = {'TLAS_CAPTURE': '1'}
            if arm == 'tip':
                env['TLAS_REQUIRE_PARTIAL'] = '1'
            run([source / 'scripts/hidden.sh', source / 'scripts/run-study.py', '--slot', '0', '--',
                 out / 'bin' / arm / 'artifact' / example, dest, config, save, '160', '90'],
                env=env, log=dest / 'capture.log')
    timings = [json.dumps(inputs['commits']), 'Order: base1, tip, base2. RtxBuild CPU ms and slot writes are from the first edited frame.']
    try:
        for arm in ('base1', 'tip', 'base2'):
            binary_arm = 'tip' if arm == 'tip' else 'base'
            for res, width, height in [('1080p', 1920, 1080), ('4k', 3840, 2160)]:
                for example, config, save in cases:
                    dest = out / arm / res / example
                    dest.mkdir(parents=True, exist_ok=True)
                    env = {'TLAS_CAPTURE': '1'}
                    if arm == 'tip':
                        env['TLAS_REQUIRE_PARTIAL'] = '1'
                    run([source / 'scripts/hidden.sh', source / 'scripts/run-study.py', '--slot', '0', '--',
                         out / 'bin' / binary_arm / 'artifact' / example, dest, config, save, width, height],
                        env=env, log=dest / 'capture.log')
                    filename = 'times.txt' if example == 'free_water_capture' else 'wrap.txt'
                    timings += [f'\n{arm}/{res}/{example}', (dest / filename).read_text()]
        noise = compare(out)
        summary = 'All gated PNG bytes identical, including partial terrain updates; base/tip/base timings recorded.\n'
        if noise:
            summary += 'Baseline noise excluded: ' + ', '.join(noise) + '; see compare.txt.\n'
        (out / 'DONE').write_text(summary)
        (out / 'run').mkdir(exist_ok=True)
        (out / 'run/DONE').write_text('TLAS-DIRTY verification complete\n')
    finally:
        (out / 'timings.txt').write_text('\n'.join(timings) + '\n')


if __name__ == '__main__':
    mode, source, out, *args = sys.argv[1:]
    source, out = Path(source).resolve(), Path(out).resolve()
    if mode == 'worker':
        worker(source, out, args[0], args[1])
    elif mode == 'prebuild':
        prebuild(source, out, args[0])
    elif mode == 'capture':
        capture(source, out)
    else:
        raise SystemExit(f'unknown mode: {mode}')
