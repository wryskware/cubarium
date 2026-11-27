#!/usr/bin/env python3
"""Add independently published animal measurements to the World 5 app bench windows."""
import json
import math
import os
import subprocess
import sys
from pathlib import Path


def motion_hold(draws, start, end):
    """Longest time one sampled moving body stayed at one displayed position."""
    held = None
    best = None
    identity = None
    since = start
    for draw in draws:
        at = draw['wall_s']
        if at >= end:
            break
        mover = draw['moving_id']
        current = (draw['generation'], mover, draw['position']) if mover is not None else None
        if at >= start and held is not None:
            elapsed = at - max(start, since)
            if best is None or elapsed > best:
                best, identity = elapsed, held[1]
        if current != held:
            held, since = current, at
    if held is not None:
        elapsed = end - max(start, since)
        if best is None or elapsed > best:
            best, identity = elapsed, held[1]
    return best, identity


def summarize(out):
    windows = json.loads((out / 'windows.json').read_text())['windows']
    summary_file = out / 'summary.json'
    summary = json.loads(summary_file.read_text())
    events = []
    for line in (out / 'game.log').read_text().splitlines():
        if line.startswith('RENDER_METER '):
            try:
                event = json.loads(line.removeprefix('RENDER_METER '))
            except json.JSONDecodeError:
                continue  # driver.py counts torn meter lines
            if event['event'].startswith('pose_'):
                events.append(event)
    draws = sorted((e for e in events if e['event'] == 'pose_draw'), key=lambda e: e['wall_s'])
    for window, row in zip(windows, summary['windows'], strict=True):
        start, end = window['wall_start'], window['wall_end']
        ev = [e for e in events if start <= e['wall_s'] < end]
        for kind in ('published', 'applied'):
            samples = [e for e in ev if e['event'] == 'pose_' + kind]
            row['pose_' + kind + '_s'] = len(samples) / row['seconds']
            row['pose_ticks_' + kind + '_s'] = len({(e['generation'], e['tick']) for e in samples}) / row['seconds']
        posts = [e['ms'] for e in ev if e['event'] == 'pose_post']
        row['pose_post_ms'] = sum(posts) / len(posts) if posts else None
        ages = sorted(e['age_ms'] for e in ev if e['event'] == 'pose_draw')
        row['pose_age_ms_p95'] = ages[math.ceil(.95 * len(ages)) - 1] if ages else None
        row['pose_skipped'] = sum(e['skipped'] for e in ev if e['event'] == 'pose_applied')
        row['moving_pose_hold_s_max'], row['moving_pose_hold_id'] = motion_hold(draws, start, end)
    summary_file.write_text(json.dumps(summary, indent=2) + '\n')


def bench(phase, out):
    out.mkdir(parents=True, exist_ok=True)
    commit = out / 'source-commit'
    if phase == 'prepare':
        commit.write_text(subprocess.check_output(['git', 'rev-parse', 'HEAD'], text=True))
    env = dict(os.environ, RENDER_BENCH_COMMIT=commit.read_text().strip())
    driver = Path(__file__).with_name('driver.py')
    subprocess.run([sys.executable, str(driver), phase, '--out', str(out)], env=env, check=True)
    if phase == 'run':
        summarize(out)


if __name__ == '__main__':
    bench(sys.argv[1], Path(sys.argv[2]))
