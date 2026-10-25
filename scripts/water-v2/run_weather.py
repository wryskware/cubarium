#!/usr/bin/env python3
"""WATER-V2B: CPU prebuild, shared pictures, then exclusive timing in ONE labd job.

run_weather.py {prebuild|shared|timing} OUT BASE TIP SOURCE
Snapshots/build metadata and image helpers are shared with WATER-V2's harness.
"""
import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

spec = importlib.util.spec_from_file_location('water_v2', Path(__file__).with_name('run.py'))
v2 = importlib.util.module_from_spec(spec)
spec.loader.exec_module(v2)


def capture(out, source, arm, example, dest, size, env):
    dest.mkdir(parents=True, exist_ok=True)
    build = out / 'build' / ('tip' if arm == 'tip' else 'base') / 'artifact'
    tree = Path(json.loads((build / 'meta.json').read_text())['tree'])
    config, save = ((v2.FREE_CONFIG, v2.FREE_SAVE) if example == 'free_water_capture' else
                    (source / 'config/desktop/terrarium-512.toml', v2.TORUS_SAVE))
    argv = ['timeout', '270', source / 'scripts/run-study.py', '--slot', '1', '--',
            build / example, dest, config, save, *map(str, size)]
    for attempt in range(1, 4):
        if size[1] >= 2160:
            v2.wait_for_vram()
        log = dest / f'run-{attempt}.log'
        try:
            v2.run(argv, cwd=tree, env=env, log=log)
            return
        except subprocess.CalledProcessError:
            text = log.read_text(errors='replace').lower()
            if attempt == 3 or not any(s in text for s in ('out of memory', 'outofmemory', 'allocation failed')):
                raise


def compare(out):
    # Full RGB byte comparisons, with base/base noise at the nonrepeatable wrap views.
    v2.compare(out)
    report = out / 'compare.txt'
    report.write_text(report.read_text().replace('with the default switch', 'with look = today'))
    for size in v2.SIZES:
        res = 'x'.join(map(str, size))
        for group, folder in [('fwc', 'frames'), ('wrap', 'panels')]:
            base = out / 'base' / f'{group}-{res}' / folder
            assert list(base.glob('*.png')), base
            for png in base.glob('*.png'):
                tip = out / 'tip' / f'{group}-{res}' / folder / f'{png.stem}-today.png'
                again = out / 'base2' / f'{group}-{res}' / folder / png.name
                assert tip.exists() and again.exists(), (tip, again)
                if group == 'wrap':
                    a, b = v2.load(png), v2.load(tip)
                    diff, stats = v2.metrics(a, b)
                    if stats['pixels']:
                        v2.diff_sheet(out / 'sheets' / f'today-diff-{res}-{png.stem}.png',
                                      f'{res} {png.stem}', a, b, diff)


def shared(out, base, tip, source):
    # Bounded small first run exercises both weather endpoints and validates WGSL.
    capture(out, source, 'tip', 'free_water_capture', out / 'smoke', (160, 90),
            {'FWC_WATERS': 'weather-calm,weather-storm', 'FWC_SKIP_TIMING': '1'})
    for size in v2.SIZES:
        res = 'x'.join(map(str, size))
        for arm in ('base', 'tip', 'base2'):
            for example, group in [('free_water_capture', 'fwc'), ('wrap_capture', 'wrap')]:
                env = {'FWC_SKIP_TIMING': '1'}
                if arm == 'tip':
                    env |= {'FWC_WATERS': 'today', 'WRAP_WATERS': 'today'}
                capture(out, source, arm, example, out / arm / f'{group}-{res}', size, env)
    compare(out)
    capture(out, source, 'tip', 'free_water_capture', out / 'weather', (3840, 2160),
            {'FWC_WATERS': 'weather-calm,weather-windy,weather-storm', 'FWC_SKIP_TIMING': '1'})
    v2.LABELS |= {'weather-calm': 'WEATHER - CALM', 'weather-windy': 'WEATHER - WINDY',
                  'weather-storm': 'WEATHER - STORM'}
    v2.grid_sheet(out / 'sheets/default-weather.png', 'Free camera default view - 4K', [
        ('today', out / 'tip/fwc-3840x2160/frames/whole-p0-today.png'),
        *[(name, out / 'weather/frames' / f'whole-p0-{name}.png') for name in
          ('weather-calm', 'weather-windy', 'weather-storm')]])
    capture(out, source, 'tip', 'free_water_capture', out / 'sweep', (3840, 2160),
            {'FWC_WATERS': 'weather', 'FWC_TIMING_ONLY': '1', 'FWC_SKIP_TIMING': '1',
             'FWC_WEATHER_SWEEP': '1'})
    (out / 'SHARED_DONE').write_text('Pictures, byte comparisons, weather sheet and sweep complete.\n')


def timing(out, base, tip, source):
    rows = [f'WATER-V2B exclusive RTX 5090 timing: main {base}; tip {tip}',
            'GPU ms, medians of five after two; primary = mesh; frame = sum of pass medians.',
            'Main/tip/main order per resolution. Today + weather calm/storm on tip.',
            'These are the exclusive rows; ignore timestamps from the shared picture phase.']
    for size in v2.SIZES:
        res = 'x'.join(map(str, size))
        for arm in ('base', 'tip', 'base2'):
            waters = ('today', 'weather-calm', 'weather-storm') if arm == 'tip' else ('today',)
            # Separate processes keep each arm's sky/weather history independent.
            for water in waters:
                env = {'FWC_TIMING_ONLY': '1', 'WRAP_NORMAL_WHOLE': '1'}
                if arm == 'tip':
                    env |= {'FWC_WATERS': water, 'WRAP_WATERS': water}
                for example, group, filename in [('free_water_capture', 'fwc', 'times.txt'),
                                                 ('wrap_capture', 'wrap', 'wrap.txt')]:
                    dest = out / 'timing' / arm / f'{group}-{res}-{water}'
                    capture(out, source, arm, example, dest, size, env)
                    for line in (dest / filename).read_text().splitlines():
                        if 'frame ' in line and ('time ' in line or '(zoom ' in line):
                            rows.append(f'{res} {arm} {group} {water}: {line}')
                    (out / 'timings.txt').write_text('\n'.join(rows) + '\n')
    assert len(rows) > 4, 'no timing rows parsed'
    for arm in ('tip', 'base'):
        shutil.rmtree(out / 'build' / arm / 'artifact')
    (out / 'DONE').write_text('WATER-V2B pictures, comparison and exclusive timings complete.\n')
    if os.environ.get('LABD_OUT'):
        Path(os.environ['LABD_OUT'], 'DONE').write_text('WATER-V2B complete.\n')


if __name__ == '__main__':
    mode, output, base, tip, repo = sys.argv[1:]
    out, source = Path(output), Path(repo)
    if mode == 'prebuild':
        v2.prebuild(out, base, tip, source)
    elif mode == 'shared':
        shared(out, base, tip, source)
    elif mode == 'timing':
        timing(out, base, tip, source)
    else:
        raise SystemExit(__doc__)
