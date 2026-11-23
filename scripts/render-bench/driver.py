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
# The app's slot the bench loads (tests/render_meter.gd), and where its save comes from:
# RENDER_BENCH_SAVE names a save folder to bench instead of the live autosave, which moves
# on whenever the world is played (a pinned copy keeps runs comparable).
SLOT = 'World 5 (autosave)'
SAVE = Path(os.environ.get('RENDER_BENCH_SAVE') or Path.home() / '.local/share/godot/app_userdata/Cubarium/saves' / SLOT)


def summary(out):
    windows = json.loads((out / 'windows.json').read_text())
    rows = [json.loads(s) for s in (out / 'frames.jsonl').read_text().splitlines()]
    # Another thread's print can land inside a RENDER_METER line (--print-world-fps does):
    # such a line is dropped and counted, never a reason to lose the whole run.
    events, torn = [], 0
    for s in (out / 'game.log').read_text().splitlines():
        if s.startswith('RENDER_METER '):
            try:
                events.append(json.loads(s.split('RENDER_METER ', 1)[1]))
            except json.JSONDecodeError:
                torn += 1
    result = {'flood_m3': windows['flood_m3'], 'size': os.environ.get('RENDER_BENCH_SIZE', '160x90'),
              'torn_meter_lines': torn, 'windows': []}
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
        def window_mean(key, count):
            # Optional cumulative timing/count pairs may first appear mid-window.
            # A missing timing is unknown, including when its count is nonzero.
            samples = [r for r in before + data if key in r and count in r
                       and r[key] is not None and r[count] is not None]
            prior = [r for r in samples if r['t_ms'] < w['start_ms']]
            inside = [r for r in samples if r['t_ms'] >= w['start_ms']]
            if not inside:
                return None
            end, begin = inside[-1], prior[-1] if prior else {}
            n1, n0 = end[count], begin.get(count, 0)
            return (end[key] * n1 - begin.get(key, 0) * n0) / (n1 - n0) if n1 > n0 else None
        # RF-PROOF: RENDER_METER encoder/encode events carry ms, phases and optional
        # list_records/list_bytes (per packet). Producer events carry ms. Frame
        # producer_ms/producer_updates and post_ms/post_updates are cumulative means
        # and counts like step_ms; list/scrub frame counters are interval deltas.
        # Missing instrumentation remains null/empty, never an invented zero.
        encoded = [e for e in ev if e['event'] in ('encoder', 'encode') and e.get('ms') is not None]
        enc_ms = [e['ms'] for e in encoded]
        enc_laps = [e.get('phases') or {} for e in encoded]
        enc_names = sorted({k for laps in enc_laps for k in laps})
        producers = [e['ms'] for e in ev if e['event'] == 'producer' and e.get('ms') is not None]
        producer_ms = window_mean('producer_ms', 'producer_updates')
        if producer_ms is None and producers:
            producer_ms = statistics.mean(producers)
        def list_values(key):
            values = [e[key] for e in encoded if e.get(key) is not None]
            return values or [r[key] for r in data if r.get(key) is not None]
        lists = {key: list_values(key) for key in ('list_records', 'list_bytes')}
        scrub = [r['scrub_fixed_texels'] for r in data if r.get('scrub_fixed_texels') is not None]
        plant_cells = [r['plant_cell_count'] for r in data if r.get('plant_cell_count') is not None]
        # RF-SWITCH 4b: memory as the frame rows sample it (MiB; last and max in the window).
        rss = [r['rss_mib'] for r in data if r.get('rss_mib') is not None]
        vram = [r['vram_mib'] for r in data if r.get('vram_mib') is not None]
        passes = sorted({k for r in data for k in (r.get('passes') or {})})
        gpu_ms = {}
        for key in passes:
            measured = [r for r in data if (r.get('passes') or {}).get(key) is not None and r.get('pass_free_n', 0) > 0]
            n = sum(r['pass_free_n'] for r in measured)
            gpu_ms[key] = sum(r['passes'][key] * r['pass_free_n'] for r in measured) / n if n else None
        result['windows'].append(dict(name=w['name'], seconds=seconds,
            command=w['command'], weather_start=w['weather_start'], weather_end=w['weather_end'],
            world_pictures_s=total('free_uploads') / seconds, camera_pictures_s=total('free_frames') / seconds,
            world_versions_s=total('adoptions') / seconds, installed_chunks=total('installed_chunks'),
            pack_phases_ms_p50=pack_phases_p50,
            encoder_ms_p50=statistics.median(enc_ms) if enc_ms else None,
            encoder_ms_mean=statistics.mean(enc_ms) if enc_ms else None,
            encoder_ms_max=max(enc_ms, default=None),
            encoder_phases_ms_p50={k: statistics.median(laps.get(k, 0.0) for laps in enc_laps) for k in enc_names},
            producer_ms=producer_ms, post_ms=window_mean('post_ms', 'post_updates'),
            list_records=sum(lists['list_records']) if lists['list_records'] else None,
            list_records_max=max(lists['list_records'], default=None),
            list_bytes=sum(lists['list_bytes']) if lists['list_bytes'] else None,
            list_bytes_max=max(lists['list_bytes'], default=None),
            scrub_fixed_texels=sum(scrub) if scrub else None,
            plant_cell_count=plant_cells[-1] if plant_cells else None,
            plant_cell_count_max=max(plant_cells, default=None),
            rss_mib=rss[-1] if rss else None, rss_mib_max=max(rss, default=None),
            vram_mib=vram[-1] if vram else None, vram_mib_max=max(vram, default=None),
            sim_ticks_s=(data[-1]['tick'] - before[-1]['tick']) / seconds, target_ticks_s=20,
            pack_ms_p50=statistics.median(packs) if packs else None, pack_ms_max=max(packs, default=None),
            presenter_wait_ms_mean=statistics.mean(waits) if waits else None, presenter_wait_ms_max=max(waits, default=None),
            whole_paths=total('whole_paths'), full_uploads=total('full_uploads'), remeshed_chunks=total('remeshed_chunks'),
            mesh_all_reclasses=total('mesh_all_reclasses'),
            step_ms=window_mean('step_ms', 'session_stepped'), feed_ms=window_mean('feed_ms', 'feed_updates'),
            session_ms_scope='window means reconstructed from cumulative session means and counts; fresh single-world session',
            gpu_pass_ms=gpu_ms,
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
    # RF-SWITCH 4c: the window's size (plan §8, P-39's 4K run): RENDER_BENCH_SIZE=WxH, else 160x90.
    size = os.environ.get('RENDER_BENCH_SIZE', '160x90')
    if not re.fullmatch(r'[1-9][0-9]{1,4}x[1-9][0-9]{1,4}', size):
        raise SystemExit(f'RENDER_BENCH_SIZE must be WxH, not {size!r}')
    env = dict(os.environ, XDG_DATA_HOME=str(out / 'data'), XDG_CACHE_HOME=str(out / 'cache'),
               CARGO_TARGET_DIR=str(ROOT / 'target'), CARGO_BUILD_JOBS='4', CUBARIUM_CPUS='',
               CUBARIUM_GODOT_GPU='0', CUBARIUM_HIDDEN_SCREEN=size,
               CUBARIUM_FRAME_LOG=str(out / 'frames.jsonl'), CUBARIUM_PACK_LAPS='1',
               CUBARIUM_PIPELINE_CACHE=str(out / 'pipelines'), __GL_SHADER_DISK_CACHE_PATH=str(out / 'nvidia'),
               RENDER_BENCH_SAVES=str(out / 'data/godot/app_userdata/Cubarium/saves'),
               RENDER_BENCH_WINDOWS=str(out / 'windows.json'))
    try:
        expected = os.environ.get('RENDER_BENCH_COMMIT')
        if expected and subprocess.check_output(['git', 'rev-parse', 'HEAD'], cwd=ROOT, text=True).strip() != expected:
            raise RuntimeError('worktree HEAD changed since submission')
        if args.phase == 'prepare':
            # The fonts are untracked, so a worktree has none: copy the main checkout's, wherever this
            # tree sits (the main checkout owns the common git dir).
            common = subprocess.check_output(['git', 'rev-parse', '--path-format=absolute', '--git-common-dir'], cwd=ROOT, text=True).strip()
            fonts = Path(common).parent / 'game/fonts'
            if fonts.resolve() != (ROOT / 'game/fonts').resolve():
                shutil.copytree(fonts, ROOT / 'game/fonts', dirs_exist_ok=True)
            shutil.copytree(SAVE, Path(env['RENDER_BENCH_SAVES']) / SLOT, dirs_exist_ok=True)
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
        # RF-VRAM: RENDER_BENCH_ARGS, more arguments for the app (e.g. --print-world-fps).
        extra = os.environ.get('RENDER_BENCH_ARGS', '').split()
        with (out / 'game.log').open('w') as log:
            subprocess.run(['timeout', '--kill-after=10', '600', 'scripts/run-study.py', '--slot', '0', '--',
                            'scripts/hidden.sh', 'scripts/run-game.sh', '--resolution', size,
                            '--script', 'res://tests/render_meter.gd', *extra], cwd=ROOT, env=env, stdout=log, stderr=subprocess.STDOUT, check=True)
        summary(out)
        (out / 'DONE').write_text('PASS\n')
    except Exception as error:
        (out / 'FAILED').write_text(str(error) + '\n')
        raise

if __name__ == '__main__':
    main()
