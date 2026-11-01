#!/usr/bin/env python3
"""labd-only build/run driver for the real saved-world app benchmark."""
import argparse
import json
import os
from pathlib import Path
import re
import shutil
import statistics
import subprocess

ROOT = Path(__file__).resolve().parents[2]
SAVE = Path.home() / '.local/share/godot/app_userdata/Cubarium/saves/World 5 (autosave)'


def summary(out):
    windows = json.loads((out / 'windows.json').read_text())
    rows = [json.loads(s) for s in (out / 'frames.jsonl').read_text().splitlines()]
    events = [json.loads(s.split('RENDER_METER ', 1)[1]) for s in (out / 'game.log').read_text().splitlines() if s.startswith('RENDER_METER ')]
    result = {'flood_m3': windows['flood_m3'], 'windows': []}
    for w in windows['windows']:
        data = [r for r in rows if w['start_ms'] <= r['t_ms'] < w['end_ms']]
        before = [r for r in rows if r['t_ms'] < w['start_ms']]
        if not data or not before:
            raise RuntimeError('missing frame samples: ' + w['name'])
        seconds = (w['end_ms'] - w['start_ms']) / 1000
        total = lambda key: sum(r.get(key, 0) for r in data)
        ev = [e for e in events if w['wall_start'] <= e['wall_s'] < w['wall_end']]
        packs = [e['ms'] for e in ev if e['event'] == 'pack' and e['ms'] > 0]
        # RB-PACK: each phase's median over the window's packs (a pack without a phase
        # counts 0 for it); `#` phases are counts.
        laps = [e.get('phases') or {} for e in ev if e['event'] == 'pack' and e['ms'] > 0]
        names = sorted({k for l in laps for k in l})
        pack_phases_p50 = {k: statistics.median(l.get(k, 0.0) for l in laps) for k in names}
        waits = [e['ms'] for e in ev if e['event'] == 'present']
        pictures = [w['wall_start']] + [e['wall_s'] for e in ev if e['event'] == 'upload'] + [w['wall_end']]
        pass_n = total('pass_free_n')
        def window_mean(key, count):
            end, begin = data[-1], before[-1]
            n1, n0 = end.get(count, 0), begin.get(count, 0)
            return (end[key] * n1 - begin.get(key, 0) * n0) / (n1 - n0) if n1 > n0 else None
        result['windows'].append(dict(name=w['name'], seconds=seconds,
            command=w['command'], weather_start=w['weather_start'], weather_end=w['weather_end'],
            world_pictures_s=total('free_uploads') / seconds, camera_pictures_s=total('free_frames') / seconds,
            world_versions_s=total('adoptions') / seconds, installed_chunks=total('installed_chunks'),
            pack_phases_ms_p50=pack_phases_p50,
            sim_ticks_s=(data[-1]['tick'] - before[-1]['tick']) / seconds, target_ticks_s=20,
            pack_ms_p50=statistics.median(packs) if packs else None, pack_ms_max=max(packs, default=None),
            presenter_wait_ms_mean=statistics.mean(waits) if waits else None, presenter_wait_ms_max=max(waits, default=None),
            whole_paths=total('whole_paths'), full_uploads=total('full_uploads'), remeshed_chunks=total('remeshed_chunks'),
            mesh_all_reclasses=total('mesh_all_reclasses'),
            step_ms=window_mean('step_ms', 'session_stepped'), feed_ms=window_mean('feed_ms', 'feed_updates'),
            session_ms_scope='window means reconstructed from cumulative session means and counts; fresh single-world session',
            gpu_pass_ms={k:sum(r['passes'].get(k, 0) * r.get('pass_free_n', 0) for r in data) / max(pass_n, 1) for k in {k for r in data for k in r['passes']}},
            longest_world_picture_gap_s=max(b-a for a,b in zip(pictures, pictures[1:])),
            gap_resolution='upload-submit wall timestamps; includes window edge gaps'))
    (out / 'summary.json').write_text(json.dumps(result, indent=2) + '\n')


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('phase', choices=['prepare', 'ready', 'run'])
    parser.add_argument('--out', type=Path, required=True)
    args = parser.parse_args()
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    env = dict(os.environ, XDG_DATA_HOME=str(out / 'data'), XDG_CACHE_HOME=str(out / 'cache'),
               CARGO_TARGET_DIR=str(ROOT / 'target'), CARGO_BUILD_JOBS='4', CUBARIUM_CPUS='',
               CUBARIUM_GODOT_GPU='0', CUBARIUM_HIDDEN_SCREEN='160x90',
               CUBARIUM_FRAME_LOG=str(out / 'frames.jsonl'), CUBARIUM_PACK_LAPS='1',
               CUBARIUM_PIPELINE_CACHE=str(out / 'pipelines'), __GL_SHADER_DISK_CACHE_PATH=str(out / 'nvidia'),
               RENDER_BENCH_SAVES=str(out / 'data/godot/app_userdata/Cubarium/saves'),
               RENDER_BENCH_WINDOWS=str(out / 'windows.json'))
    try:
        expected = os.environ.get('RENDER_BENCH_COMMIT')
        if expected and subprocess.check_output(['git', 'rev-parse', 'HEAD'], cwd=ROOT, text=True).strip() != expected:
            raise RuntimeError('worktree HEAD changed since submission')
        if args.phase == 'prepare':
            shutil.copytree(ROOT.parent / 'cubarium/game/fonts', ROOT / 'game/fonts', dirs_exist_ok=True)
            shutil.copytree(SAVE, Path(env['RENDER_BENCH_SAVES']) / SAVE.name, dirs_exist_ok=True)
            # The extension builder imports headlessly. Bound this Godot invocation too.
            wrapper = out / 'godot-bounded'
            godot = shutil.which('godot') or shutil.which('godot4')
            if not godot:
                raise RuntimeError('Godot executable missing')
            wrapper.write_text('#!/bin/sh\nexec timeout --kill-after=10 240 ' + godot + ' "$@"\n')
            wrapper.chmod(0o755)
            env['GODOT_BIN'] = str(wrapper)
            with (out / 'build.log').open('w') as log:
                subprocess.run(['timeout', '3600', 'bash', 'scripts/build-godot-ext.sh', '--release'], cwd=ROOT, env=env, stdout=log, stderr=subprocess.STDOUT, check=True)
            return
        if args.phase == 'ready':
            if not (ROOT / 'game/bin/libcubarium_godot.so').exists():
                raise RuntimeError('worktree extension missing')
            return
        with (out / 'game.log').open('w') as log:
            subprocess.run(['timeout', '--kill-after=10', '600', 'scripts/run-study.py', '--slot', '0', '--',
                            'scripts/hidden.sh', 'scripts/run-game.sh', '--resolution', '160x90',
                            '--script', 'res://tests/render_meter.gd'], cwd=ROOT, env=env, stdout=log, stderr=subprocess.STDOUT, check=True)
        summary(out)
        (out / 'DONE').write_text('PASS\n')
    except Exception as error:
        (out / 'FAILED').write_text(str(error) + '\n')
        raise

if __name__ == '__main__':
    main()
