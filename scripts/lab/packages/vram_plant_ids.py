#!/usr/bin/env python3
"""VRAM-PLANT-IDS: isolated prebuild, shared comparisons, exclusive 4K timing."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess

import vram_floors as shared

MAIN = shared.MAIN
OUT = MAIN / 'runs/vram-plant-ids-2026-10-25'
CACHE = Path('/build/labd/vram-plant-ids-2026-10-25')
SCRIPT = Path(__file__).resolve()
shared.OUT, shared.CACHE = OUT, CACHE
TESTS = ('test(/free_fit_tests/) | '
         'test(/the_plant_visibility_keeps_the_last_cell_and_counting_picture/) | '
         'test(/the_plant_pass_draws_a_resting_cell_in_place_and_nothing_at_grow_in_zero/) | '
         'test(/the_split_plant_shade_draws_the_single_pass_picture_with_and_past_its_room/) | '
         'test(/counting_off_records_nothing_and_on_counts_without_changing_the_picture/) | '
         'test(/the_plants_hardware_sun_draws_the_marchs_picture/)')
TEST_ARGV = ['cargo', 'nextest', 'run', '-p', 'cubarium-gpu', '-p', 'cubarium',
             '--features', 'cubarium/rtx', '-E', TESTS, '--no-tests=fail']
SIZES = [('smoke', (160, 90)), ('1080p', (1920, 1080)), ('4k', (3840, 2160))]


def instrument(text, name):
    """Identical harness-only edits in both leased snapshots; normal captures unchanged."""
    text = text.replace('SimConfig::with_threads(8)', 'SimConfig::with_threads(4)')
    if name == 'wrap_capture':
        old = 'let mut sides = vec![side("torus", &cfg, &sim, size, &mut log)?, side("ring", &ring_cfg, &sim, size, &mut log)?];'
        new = '''let mut sides = vec![side("torus", &cfg, &sim, size, &mut log)?];
    if std::env::var_os("VPI_TIMING").is_none() {
        sides.push(side("ring", &ring_cfg, &sim, size, &mut log)?);
    }'''
        assert text.count(old) == 1
        text = text.replace(old, new)
        old = 'for (vname, camera) in &views {'
        new = old + '\n        if std::env::var_os("VPI_TIMING").is_some() && *vname != "normal" { continue; }'
        assert text.count(old) == 1
        text = text.replace(old, new)
    else:
        old = 'for (name, camera) in &views {'
        assert text.count(old) >= 2
        text = text.replace(old, old + '\n                if std::env::var_os("VPI_TIMING").is_some() && *name != "lake" { continue; }')
        # Also report the visibility subpass without changing the measured work.
        text = text.replace('plants {:.3}, figures', 'plants {:.3} (vis {:.3}), figures')
        text = text.replace('        t.plants,\n', '        t.plants,\n        t.plant_vis,\n')
        text = text.replace('        plants: med(&|t| t.plants),',
                            '        plants: med(&|t| t.plants),\n        plant_vis: med(&|t| t.plant_vis),')
    return text


def worker(arm):
    paths = [Path(f'crates/cubarium/examples/{n}.rs') for n in shared.EXAMPLES[1:]]
    originals = {p: p.read_bytes() for p in paths}
    try:
        for path, original in originals.items():
            path.write_text(instrument(original.decode(), path.stem))
        args = ['cargo', 'build', '--release', '-p', 'cubarium', '--features', 'rtx']
        for name in shared.EXAMPLES:
            args += ['--example', name]
        shared.run(args, log=OUT / f'{arm}-build.log', seconds=3600)
    finally:
        for path, original in originals.items():
            path.write_bytes(original)
    if arm == 'tip':
        shared.run([*TEST_ARGV, '--no-run'], log=OUT / 'tests-build.log', seconds=3600)


def prebuild(source, base, tip):
    OUT.mkdir(parents=True, exist_ok=True)
    relative = 'config/desktop/terrarium-512.toml'
    config = subprocess.check_output(['git', '-C', source, 'show', f'{base}:{relative}'])
    if config != subprocess.check_output(['git', '-C', source, 'show', f'{tip}:{relative}']):
        raise ValueError('app configurations differ')
    (OUT / 'app.toml').write_bytes(config)
    files = [OUT / 'app.toml', shared.FREE_CONFIG, shared.FREE_SAVE / 'world.bin',
             shared.WRAP_SAVE / 'world.bin']
    inputs = {'base': base, 'tip': tip, 'samples': 4,
              'timing_order': ['main', 'tip', 'main-repeat'],
              'note': 'Same capture-only CPU-pool/view-selector/timing-report edits in both snapshots; renderer changes only on tip.',
              'files': {str(p): hashlib.sha256(p.read_bytes()).hexdigest() for p in files}}
    (OUT / 'inputs.json').write_text(json.dumps(inputs, indent=2) + '\n')
    for arm, commit in [('main', base), ('tip', tip)]:
        shared.snap(source, arm, commit, ['python3', SCRIPT, 'worker', '--arm', arm], True)


def gpu(source, tip):
    reports, pictures = {}, {}
    # First GPU work is the bounded 160x90 capture, before full-resolution allocations/tests.
    for label, size in SIZES:
        for arm in ('main', 'tip'):
            for fine in ('off', 'skin', 'live'):
                child = shared.capture(source, arm, size, 'fine_voxel_capture', lambda d: [
                    'app-vram', d, '--config', OUT / 'app.toml', '--models', shared.MODELS,
                    '--rig', shared.RIG, '--arm', fine, '--size', f'{size[0]}x{size[1]}'],
                    OUT / 'allocations' / label / arm / fine)
                reports.setdefault((label, fine), {})[arm] = child
        for arm in ('main', 'tip', 'main-repeat'):
            for example in ('free_water_capture', 'wrap_capture'):
                if arm == 'main-repeat' and example == 'free_water_capture':
                    continue
                config, save = ((shared.FREE_CONFIG, shared.FREE_SAVE) if example == 'free_water_capture'
                                else (OUT / 'app.toml', shared.WRAP_SAVE))
                child = shared.capture(source, arm, size, example,
                    lambda d: [d, config, save, *map(str, size)],
                    OUT / 'stills' / label / arm / example,
                    {'FWC_WATERS': 'weather,today', 'FWC_SKIP_TIMING': '1'})
                group, count = ('frames', 16) if example == 'free_water_capture' else ('panels', 8)
                if len(list((child / group).glob('*.png'))) != count:
                    raise ValueError(f'{child}: expected {count} panels')
                pictures[label, arm, example] = child
        shared.allocations(reports)
        if label == 'smoke':
            shared.snap(source, 'tip', tip, [*TEST_ARGV, '--test-threads', '1'], log=OUT / 'tests.txt')
    pairs = []
    for label, size in SIZES:
        for example in ('free_water_capture', 'wrap_capture'):
            pairs.append((f'{label}/{example}', pictures[label, 'main', example], pictures[label, 'tip', example], size))
        pairs.append((f'{label}/wrap-repeat', pictures[label, 'main', 'wrap_capture'], pictures[label, 'main-repeat', 'wrap_capture'], size))
    shared.compare(pairs)
    (OUT / 'COMPARE_DONE').write_text('Read allocations.tsv, compare.txt, tests.txt and sheets/. Baseline wrap-repeat rows measure water noise.\n')


def timing(source, task_out):
    lines = ['4K, MSAA 4; main/tip/main, exclusive 5090; median of five frames after two warmups.',
             'frame_ms/plant_ms/plant_vis_ms; captures are separate from this timing phase.']
    (OUT / 'timings.txt').write_text('\n'.join(lines) + '\n')
    for arm in ('main', 'tip', 'main-repeat'):
        for example in ('wrap_capture', 'free_water_capture'):
            config, save = ((shared.FREE_CONFIG, shared.FREE_SAVE) if example == 'free_water_capture'
                            else (OUT / 'app.toml', shared.WRAP_SAVE))
            child = shared.capture(source, arm, (3840, 2160), example,
                lambda d: [d, config, save, '3840', '2160'], OUT / 'timing' / arm / example,
                {'VPI_TIMING': '1', 'FWC_TIMING_ONLY': '1', 'FWC_WATERS': 'weather', 'WRAP_WATERS': 'weather'})
            log = child / ('times.txt' if example == 'free_water_capture' else 'wrap.txt')
            # The frame row carries "(zoom"; the water diagnostics share its view prefix.
            marker = r'time lake weather\S* \(zoom' if example == 'free_water_capture' else r'normal torus weather \(zoom'
            rows = [line for line in log.read_text().splitlines() if re.match(marker, line)]
            if len(rows) != 1:
                raise ValueError(f'{log}: missing unique timing row')
            row = rows[0]
            frame = re.search(r'frame ([0-9.]+) ms', row)
            plants = re.search(r'plants ([0-9.]+)', row)
            vis = re.search(r'vis ([0-9.]+)', row)
            if not frame or not plants or not vis:
                raise ValueError(f'{log}: incomplete timing values: {row}')
            lines += [f'{arm}/{example}: frame_ms={frame[1]} plant_ms={plants[1]} plant_vis_ms={vis[1]}', row]
            (OUT / 'timings.txt').write_text('\n'.join(lines) + '\n')
    message = 'Read allocations.tsv, compare.txt, tests.txt, timings.txt, inputs.json and sheets/ for any differences.\n'
    (OUT / 'DONE').write_text(message)
    if task_out:
        task_out.mkdir(parents=True, exist_ok=True)
        (task_out / 'DONE').write_text(f'Complete: {OUT}\n')


def spec(source, base, tip):
    common = ['python3', str(SCRIPT)]
    args = ['--source', str(source), '--base', base, '--tip', tip]
    return {'kind': 'command', 'name': 'vram-plant-ids-2026-10-25', 'repo': str(source), 'commit': tip,
            'hosts': ['desktop'], 'cwd': str(source), 'threads': 4, 'mem_gb': 48,
            'gpu': '5090', 'gpu_share': True, 'vram_gb': 14, 'timeout_h': 3,
            'prebuild': [*common, 'prebuild', *args],
            'argv': [*common, 'gpu', *args, '--task-out', '{out}'],
            'timing': [*common, 'timing', *args, '--task-out', '{out}'],
            'timing_max_min': 15, 'done_marker': 'DONE', 'fail_marker': 'FAILED'}


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('phase', choices=('worker', 'prebuild', 'gpu', 'timing', 'spec'))
    p.add_argument('--source', type=Path, default=SCRIPT.parents[3])
    p.add_argument('--base')
    p.add_argument('--tip')
    p.add_argument('--arm')
    p.add_argument('--task-out', type=Path)
    a = p.parse_args()
    if a.phase == 'spec':
        print(json.dumps(spec(a.source, a.base, a.tip), indent=2))
        return
    try:
        if a.phase == 'worker':
            worker(a.arm)
        elif a.phase == 'prebuild':
            prebuild(a.source, a.base, a.tip)
        elif a.phase == 'gpu':
            gpu(a.source, a.tip)
        else:
            timing(a.source, a.task_out)
    except Exception as e:
        OUT.mkdir(parents=True, exist_ok=True)
        (OUT / 'FAILED').write_text(f'{type(e).__name__}: {e}\n')
        if a.task_out:
            a.task_out.mkdir(parents=True, exist_ok=True)
            (a.task_out / 'FAILED').write_text(f'{type(e).__name__}: {e}\n')
        raise


if __name__ == '__main__':
    main()
