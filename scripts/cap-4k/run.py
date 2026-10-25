#!/usr/bin/env python3
"""CAP-4K rerun: paired inputs, isolated builds, identical cameras on main and tip."""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tomllib

SAVE = Path('/home/wrysk/wryskware/cubarium/runs/free-water-2026-10-23/world')
CONFIG = SAVE.parent / 'fw-config.toml'
COMPOSE = Path('/home/wrysk/wryskware/cubarium/art/gen/runs/rc-lod-2026-10-20/tools/compose.py')


def run(argv, *, cwd=None, env=None, log=None):
    print('+', ' '.join(map(str, argv)), flush=True)
    with open(log, 'w') if log else open(os.devnull, 'w') as stream:
        subprocess.run(list(map(str, argv)), cwd=cwd, env=os.environ | (env or {}),
                       stdout=stream if log else None,
                       stderr=subprocess.STDOUT if log else None, check=True)


def git(repo, *args):
    return subprocess.check_output(['git', '-C', str(repo), *args])


def saved_geometry(path):
    """Read the postcard envelope's named CBOR config; never migrate a save."""
    import cbor2
    data = path.read_bytes()
    if data[:4] == bytes.fromhex('28b52ffd'):
        data = subprocess.check_output(['zstd', '-dc', str(path)])
    pos = 0

    def varint():
        nonlocal pos
        value = shift = 0
        while True:
            byte = data[pos]
            pos += 1
            value |= (byte & 127) << shift
            if byte < 128:
                return value
            shift += 7

    schema, length = varint(), varint()
    return schema, geometry(cbor2.loads(data[pos:pos + length]))


def geometry(world):
    return {k: world[k] for k in ('width', 'height', 'depth', 'voxel_m')}


def paired(config, save):
    expected = geometry(tomllib.loads(config.read_text())['world'])
    schema, actual = saved_geometry(save / 'world.bin')
    if expected != actual:
        raise ValueError(f'{config}: {expected} differs from {save}: {actual}')
    return dict(config=str(config), save=str(save), schema=schema, geometry=actual,
                config_sha256=hashlib.sha256(config.read_bytes()).hexdigest(),
                world_sha256=hashlib.sha256((save / 'world.bin').read_bytes()).hexdigest())


def worker(arm, out, source, tip):
    """Runs only inside a task-owned snaprun tree, with no live build output."""
    tree = Path.cwd()
    # Main predates the terrarium cameras and automatic scale in these examples.
    # Share the tip's capture code; adapt only calls to CAP-4K's new cap API.
    originals = {}
    try:
        for name in ('rc_lod_capture', 'free_water_capture'):
            relative = f'crates/cubarium/examples/{name}.rs'
            path = tree / relative
            originals[path] = path.read_bytes()
            text = git(source, 'show', f'{tip}:{relative}').decode()
            # These captures never step the simulation. Keep its idle worker
            # pools within this job's four-thread budget on both arms.
            text = text.replace('SimConfig::with_threads(8)', 'SimConfig::with_threads(4)')
            if arm == 'main':
                text = text.replace('core.effective_shade_cap(size.1)', 'ShadeCap::default()')
                text = text.replace('ShadeCap::default().for_height(size.1)',
                                    'ShadeCap { under_px: 2.0, ..ShadeCap::default() }')
            path.write_text(text)
        if arm == 'tip':
            run(['cargo', 'nextest', 'run', '-p', 'cubarium-gpu', 'lod'], log=out / 'tests.txt')
        run(['cargo', 'build', '--release', '-p', 'cubarium', '--features', 'rtx',
             '--example', 'rc_lod_capture', '--example', 'free_water_capture'],
            log=(out if arm == 'tip' else out / arm) / 'build.log')
        wide_config, wide_save = out / 'wide.toml', out / 'wide-world'

        def capture(example, args, env=None, slot=0):
            run([tree / 'scripts/hidden.sh', tree / 'scripts/run-study.py', '--slot', str(slot), '--',
                 tree / 'target/release/examples' / example, *args], env=env)

        # The old wide save is schema 25 (current is 29). Found once with current
        # code, without extra sim ticks, then use that exact save for both renderers.
        if arm == 'tip':
            capture('free_water_capture', [out / 'wide-founded', wide_config, wide_save, '3840', '2160'],
                    {'FWC_FOUND_TICKS': '0', 'FWC_SEED': '5'})
        paired(wide_config, wide_save)
        root = out if arm == 'tip' else out / arm
        config = out / 'terrarium.toml'
        capture('rc_lod_capture', [root / 'terrarium', config, SAVE, 'terrarium', '3840', '2160'])
        run(['python3', COMPOSE, root / 'terrarium/sheet.png', root / 'terrarium'])
        capture('free_water_capture', [root / 'fwc', config, SAVE, '3840', '2160'], {'FWC_CAP': '1'})
        capture('rc_lod_capture', [root / 'wide', wide_config, wide_save, 'wide', '3840', '2160'],
                {'RC_LOD_RTX': '1'})
        run(['python3', COMPOSE, root / 'wide/sheet.png', root / 'wide'])
    finally:
        for path, content in originals.items():
            path.write_bytes(content)


def compare(out):
    import numpy as np
    from PIL import Image
    lines = ['Main vs tip: absolute RGB channel differences (0..255), mean and p99.']
    for group in ('terrarium/panels', 'fwc/frames', 'fwc/cap', 'wide/panels'):
        left, right = out / 'main' / group, out / group
        names = {p.name for p in left.glob('*.png')}
        if not names or names != {p.name for p in right.glob('*.png')}:
            raise ValueError(f'{group}: image set mismatch')
        for name in sorted(names):
            a = np.asarray(Image.open(left / name).convert('RGB'), dtype=np.int16)
            b = np.asarray(Image.open(right / name).convert('RGB'), dtype=np.int16)
            if a.shape != b.shape or a.shape[:2] != (2160, 3840):
                raise ValueError(f'{group}/{name}: capture size mismatch')
            diff = np.abs(a - b).ravel()
            # The Rust capture helpers use sorted[len * 99 / 100].
            hist = np.bincount(diff, minlength=256)
            p99 = int(np.searchsorted(hist.cumsum(), len(diff) * 99 // 100, side='right'))
            lines.append(f'{group}/{name}: mean {diff.mean():.6f}/255, p99 {p99}, max {diff.max()}')
    return lines


def main(out, baseline, tip, source):
    out.mkdir(parents=True, exist_ok=True)
    for arm in ('main', 'tip'):
        (out / arm).mkdir(exist_ok=True)
    inputs = dict(main=baseline, tip=tip, terrarium=paired(CONFIG, SAVE))
    (out / 'terrarium.toml').write_bytes(CONFIG.read_bytes())
    # Use the shipped hyphenated filename. Both arms get byte-identical inputs.
    wide = git(source, 'show', f'{tip}:config/desktop/terrarium-wide.toml')
    if wide != git(source, 'show', f'{baseline}:config/desktop/terrarium-wide.toml'):
        raise ValueError('wide configs differ between arms')
    (out / 'wide.toml').write_bytes(wide)
    (out / 'inputs.json').write_text(json.dumps(inputs, indent=2) + '\n')
    snap = source / 'scripts/lab/labkit/snaprun.py'
    for arm, commit in (('tip', tip), ('main', baseline)):
        run(['python3', snap, '--repo', source, '--commit', commit,
             '--slots', f'/build/labd/{out.name}-slots', '--slot-count', '1',
             '--seed', source / 'target',
             '--out', out / arm, '--', 'python3', Path(__file__).resolve(),
             'worker', arm, out, source, tip])
    inputs['wide'] = paired(out / 'wide.toml', out / 'wide-world')
    (out / 'inputs.json').write_text(json.dumps(inputs, indent=2) + '\n')
    lines = ['CAP-4K 3840x2160', f'main {baseline}', f'tip {tip}', *compare(out)]
    for arm, root in (('main', out / 'main'), ('tip', out)):
        for group, filename in (('terrarium', 'lod.txt'), ('fwc', 'times.txt'), ('wide', 'lod.txt')):
            lines += [f'\n{arm} {group}', (root / group / filename).read_text()]
    (out / 'summary.txt').write_text('\n'.join(lines) + '\n')
    (out / 'DONE').write_text('tests and 4K main/tip captures and comparisons complete\n')
    # Command tasks put their logs and required completion marker in OUT/run.
    (out / 'run').mkdir(exist_ok=True)
    (out / 'run/DONE').write_text('cap-4k verification complete\n')


if __name__ == '__main__':
    if sys.argv[1] == 'worker':
        worker(sys.argv[2], Path(sys.argv[3]), Path(sys.argv[4]), sys.argv[5])
    else:
        main(Path(sys.argv[1]), sys.argv[2], sys.argv[3], Path(sys.argv[4]))
