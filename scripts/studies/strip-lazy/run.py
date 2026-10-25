#!/usr/bin/env python3
"""Headless labd proof: exact pixels and allocator reports, one process per case."""
import fcntl
import json
import os
from pathlib import Path
import subprocess
import sys

ROOT, OUT, LANE = Path(sys.argv[1]), Path(sys.argv[2]), sys.argv[3]
SAVES = Path(os.environ['STRIP_LAZY_SAVES'])
assert SAVES.is_absolute(), 'STRIP_LAZY_SAVES must be an absolute save-library path'
assert 'STRIP_LAZY_LOAD_ONLY' not in os.environ, 'capture job must render'
BUILD = OUT / 'build' / LANE
SIZE = (1920, 1080) if LANE == '5080' else (3840, 2160)
TEST = 'sink::gpu::voxel::hosted::strip_lazy_study::strip_lazy_capture_study'


def run(cmd, **kw):
    print('+', ' '.join(map(str, cmd)), flush=True)
    subprocess.run(list(map(str, cmd)), check=True, timeout=270, **kw)


def tree(arm):
    return Path((BUILD / f'{arm}-tree.txt').read_text().strip())


def lock_tree(arm):
    path = tree(arm)
    stream = path.with_suffix('.lock').open('a')
    fcntl.flock(stream, fcntl.LOCK_SH)
    expected = json.loads((BUILD / 'commits.json').read_text())['baseline' if arm == 'base' else 'tip']
    actual = subprocess.check_output(['git', '-C', path, 'rev-parse', 'HEAD'], text=True, timeout=10).strip()
    assert actual == expected, (actual, expected)
    return stream


def binary(arm):
    meta = json.loads((BUILD / f'{arm}-binaries.json').read_text())
    bins = meta['rust-binaries'].values()
    matches = [b['binary-path'] for b in bins if b['binary-name'] == 'cubarium' and b['kind'] == 'lib']
    assert len(matches) == 1, matches
    return matches[0]


def allocated(path):
    # MemoryReport::table prints rounded totals, but every allocation remains listed by label.
    return Path(path).read_text().splitlines()[0]


locks = [lock_tree(arm) for arm in ['base', 'tip']]
if LANE == '5080':
    with (OUT / 'tests.log').open('w') as log:
        run(['cargo', 'nextest', 'run', '--binaries-metadata', BUILD / 'tip-binaries.json',
             '--cargo-metadata', BUILD / 'tip-cargo.json', '--workspace-remap', tree('tip'),
             '--test-threads', '1', '--no-fail-fast', '-E',
             'test(/sink::gpu::voxel::hosted::/) | test(strip_lazy_uploads_then_draws_the_eager_picture)'],
            cwd=tree('tip'), stdout=log, stderr=subprocess.STDOUT)

lines = []
for world, view in [('torus', 'free'), ('ring', 'strip'), ('ring', 'free')]:
    case = OUT / f'{SIZE[0]}x{SIZE[1]}' / f'{world}-{view}'
    for arm in ['base', 'tip']:
        dest = case / arm
        dest.mkdir(parents=True, exist_ok=True)
        env = os.environ | dict(STRIP_LAZY_ROOT=str(ROOT), STRIP_LAZY_SAVES=str(SAVES),
                                STRIP_LAZY_OUT=str(dest),
                                STRIP_LAZY_WORLD=world, STRIP_LAZY_VIEW=view,
                                STRIP_LAZY_WIDTH=str(SIZE[0]), STRIP_LAZY_HEIGHT=str(SIZE[1]))
        with (dest / 'capture.log').open('w') as log:
            run(['python3', ROOT / 'scripts/run-study.py', '--slot', '1', '--', binary(arm),
                 '--exact', TEST, '--ignored', '--nocapture', '--test-threads=1'],
                cwd=tree(arm), env=env, stdout=log, stderr=subprocess.STDOUT)
    # The repository's exact pixel comparator fails on any changed channel.
    run(['python3', ROOT / 'scripts/gpu-parity.py', 'compare', case / 'base', case / 'tip',
         '--report', case / 'comparison.json'])
    for stage in ['installed', 'drawn']:
        lines.append(f'{world}-{view} {stage}: base {allocated(case / "base" / (stage + "-memory.txt"))}; tip {allocated(case / "tip" / (stage + "-memory.txt"))}')
    if world == 'torus':
        assert (case / 'tip/raster.txt').read_text() == '1x1\n', 'torus built strip targets'
(OUT / f'memory-{LANE}.txt').write_text('\n'.join(lines) + '\n')
(OUT / f'DONE-{LANE}').write_text('exact captures and allocator reports passed\n')
print('\n'.join(lines))
