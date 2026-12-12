#!/usr/bin/env python3
"""labd-only build/run driver for the real saved-world app benchmark."""
import argparse
import json
import math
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
# STEP3-MEASURE: the frame budget the summary states each window's frame time against (60/s).
BUDGET_MS = 1000 / 60


def quantile(values, q):
    """The nearest-rank quantile of `values` (None when there are none)."""
    ordered = sorted(values)
    return ordered[math.ceil(q * len(ordered)) - 1] if ordered else None


def read_log(path):
    """RENDER_METER events and the PLANT_* lines of a game log, in log order.

    Another thread's print can land inside a RENDER_METER line (--print-world-fps does):
    such a line is dropped and counted, never a reason to lose the whole run. PLANT_GPU lines
    (CUBARIUM_PLANT_TIMES=1, a revision that has the plant meter) carry no clock of their own:
    each takes the wall time of the newest timestamped meter event printed before it.
    """
    events, plants, torn, wall = [], [], 0, None
    for s in path.read_text(errors='replace').splitlines():
        if s.startswith('RENDER_METER '):
            try:
                e = json.loads(s.split('RENDER_METER ', 1)[1])
            except json.JSONDecodeError:
                torn += 1
                continue
            # Some logs include raw GPU spans without a host clock. They
            # cannot be assigned to a window or date a subsequent plant event.
            if e.get('wall_s') is not None:
                events.append(e)
                wall = e['wall_s']
        elif s.startswith('PLANT_GPU ') and wall is not None:
            parts = s.split()
            if len(parts) == 5:
                plants.append(dict(wall_s=wall, stage=parts[1], ms=float(parts[2]), items=int(parts[3])))
    return events, plants, torn


def motion(draws, start, end):
    """STEP3-MEASURE: what the pose draws in [start, end) showed of moving animals.

    A motion picture is a draw at which the sampled moving body stands somewhere new against
    the previous draw of that same body (same generation): a body interpolated between two
    samples gives one at every draw it moved. Samples dropped before a draw (`pose_applied`
    events' `skipped`) were never drawn, so they never count. A pose-only motion picture is
    one whose frame uploaded no world bytes. Also the longest time the sampled body held one
    displayed position (the window's edges bound it).
    """
    pictures = pose_only = 0
    last = {}
    held, since, best, identity = None, start, None, None
    for d in draws:
        at = d['wall_s']
        if at >= end:
            break
        mover = d.get('moving_id')
        key = (d.get('generation'), mover)
        position = tuple(d['position']) if mover is not None and d.get('position') is not None else None
        if at >= start and mover is not None and position is not None:
            if key in last and last[key] != position:
                pictures += 1
                pose_only += (d.get('world_upload_bytes') or 0) == 0
        if mover is not None and position is not None:
            last[key] = position
        current = key + (position,) if mover is not None else None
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
    return pictures, pose_only, best, identity


def step3_fields(w, seconds, events, plants, has):
    """STEP3-MEASURE: the step 3 window fields. A counter the revision never printed (`has`
    names the event kinds anywhere in the log) is None, never zero."""
    start, end = w['wall_start'], w['wall_end']
    ev = [e for e in events if start <= e['wall_s'] < end]
    row = {}
    # Camera frames: the presenter's finished free frames (a measurement hook; the app's
    # display loop is `display_frame_ms_*` from the frame rows).
    frames = [e for e in ev if e['event'] == 'free_frame']
    stamps = [e['wall_s'] for e in frames]
    gaps = [(b - a) * 1000 for a, b in zip(stamps, stamps[1:])]
    gpu = [e['ms'] for e in frames if e.get('ms') is not None and e['ms'] >= 0]
    on = 'free_frame' in has
    row.update(camera_frames_logged=len(frames) if on else None,
               camera_frame_gap_ms_p50=quantile(gaps, .5) if on else None,
               camera_frame_gap_ms_p95=quantile(gaps, .95) if on else None,
               camera_frame_gap_ms_max=max(gaps, default=None) if on else None,
               camera_frame_gpu_ms_p50=quantile(gpu, .5) if on else None,
               camera_frame_gpu_ms_p95=quantile(gpu, .95) if on else None,
               camera_frame_gpu_ms_max=max(gpu, default=None) if on else None)
    # The sim's own tick time, one event per tick (a measurement hook).
    ticks = [e['ms'] for e in ev if e['event'] == 'tick']
    on = 'tick' in has
    row.update(tick_ms_p50=quantile(ticks, .5) if on else None, tick_ms_p95=quantile(ticks, .95) if on else None,
               tick_ms_max=max(ticks, default=None) if on else None, ticks_logged=len(ticks) if on else None)
    # The allocator's live and reserved bytes, sampled with the app's own VRAM samples.
    vram = [e for e in ev if e['event'] == 'vram']
    on = 'vram' in has
    row.update(vram_live_mib_last=vram[-1]['live_mib'] if on and vram else None,
               vram_live_mib_max=max((e['live_mib'] for e in vram), default=None) if on else None,
               vram_reserved_mib_last=vram[-1]['reserved_mib'] if on and vram else None,
               vram_reserved_mib_max=max((e['reserved_mib'] for e in vram), default=None) if on else None)
    # Independently published animal poses (step 3 A). Absent on a revision before it.
    on = any(k.startswith('pose_') for k in has)
    if on:
        for kind in ('published', 'applied'):
            samples = [e for e in ev if e['event'] == 'pose_' + kind]
            row['pose_' + kind + '_s'] = len(samples) / seconds
            row['pose_ticks_' + kind + '_s'] = len({(e['generation'], e['tick']) for e in samples}) / seconds
        posts = [e['ms'] for e in ev if e['event'] == 'pose_post']
        row['pose_post_ms'] = statistics.mean(posts) if posts else None
        drawn = [e for e in ev if e['event'] == 'pose_draw']
        ages = [e['age_ms'] for e in drawn]
        row['pose_age_ms_p50'] = quantile(ages, .5)
        row['pose_age_ms_p95'] = quantile(ages, .95)
        row['pose_skipped'] = sum(e['skipped'] for e in ev if e['event'] == 'pose_applied')
        # Distinct samples that reached a draw: a dropped sample never does.
        row['pose_samples_drawn_s'] = len({(e['generation'], e['seq']) for e in drawn}) / seconds
        row['pose_draws_s'] = len(drawn) / seconds
        # Motion pictures can only be seen while the sampled moving body is drawn on screen.
        row['pose_draws_with_mover_s'] = sum(1 for e in drawn if e.get('moving_id') is not None) / seconds
        draws = sorted((e for e in events if e['event'] == 'pose_draw'), key=lambda e: e['wall_s'])
        pictures, pose_only, hold, ident = motion(draws, start, end)
        row['motion_pictures_s'] = pictures / seconds
        row['pose_only_motion_pictures_s'] = pose_only / seconds
        row['moving_pose_hold_s_max'], row['moving_pose_hold_id'] = hold, ident
    else:
        for k in ('pose_published_s', 'pose_ticks_published_s', 'pose_applied_s', 'pose_ticks_applied_s',
                  'pose_post_ms', 'pose_age_ms_p50', 'pose_age_ms_p95', 'pose_skipped', 'pose_samples_drawn_s',
                  'pose_draws_s', 'pose_draws_with_mover_s', 'motion_pictures_s', 'pose_only_motion_pictures_s', 'moving_pose_hold_s_max',
                  'moving_pose_hold_id'):
            row[k] = None
    # The plant meter's GPU stages (expand, fork, bytes, cull, occupancy, resolve): GPU ms
    # per camera frame and the items each counted (occupancy and resolve: plant light pages).
    inside = [p for p in plants if start <= p['wall_s'] < end]
    if plants:
        n = len(frames) if frames else None
        stages = {}
        for p in inside:
            s = stages.setdefault(p['stage'], dict(submissions=0, items=0, ms=0.0))
            s['submissions'] += 1
            s['items'] += p['items']
            s['ms'] += p['ms']
        for s in stages.values():
            s['ms_per_camera_frame'] = s['ms'] / n if n else None
        row['plant_meter'] = stages
    else:
        row['plant_meter'] = None
    return row


def budget(row):
    """STEP3-MEASURE: the window's achieved frame time against 16.7 ms and what is largest in
    it (per-pass GPU means; the sim's tick), stated, with no proposal."""
    cam = row.get('camera_pictures_s')
    passes = {k: v for k, v in (row.get('gpu_pass_ms') or {}).items()
              if v is not None and k.startswith('free_') and not k.endswith('_cpu')
              and k not in ('free_water_build', 'free_water_extra', 'free_water_raster', 'free_water_shade')}
    top = sorted(passes.items(), key=lambda kv: -kv[1])[:4]
    tick = row.get('tick_ms_p50') if row.get('tick_ms_p50') is not None else row.get('step_ms')
    frame_ms = 1000 / cam if cam else None
    gpu_ms = row.get('camera_frame_gpu_ms_p50')
    work = row.get('gpu_work_ms_per_picture')
    out = dict(budget_ms=BUDGET_MS, camera_frame_ms=frame_ms, camera_frame_gpu_ms_p50=gpu_ms,
               gpu_work_ms_per_picture=work,
               over_budget_ms=frame_ms - BUDGET_MS if frame_ms is not None else None,
               largest_passes_ms=dict(top), sim_tick_ms=tick, sim_ticks_s=row.get('sim_ticks_s'))
    if frame_ms is None:
        out['statement'] = f"{row['name']}: no camera frames measured"
        return out
    passes_text = ', '.join(f'{k.removeprefix("free_")} {v:.1f}' for k, v in top)
    gpu_text = f'camera GPU {gpu_ms:.1f} ms (p50), ' if gpu_ms is not None else ''
    if work is not None:
        gpu_text += f'camera and world GPU work {work:.1f} ms per picture (mean), '
    tick_text = f'; sim tick {tick:.0f} ms ({row["sim_ticks_s"]:.1f} ticks/s of 20)' if tick is not None and row.get('sim_ticks_s') is not None else ''
    out['statement'] = (f"{row['name']}: a camera frame every {frame_ms:.1f} ms ({cam:.1f}/s) against {BUDGET_MS:.1f}; "
                        f"{gpu_text}largest passes {passes_text} ms{tick_text}")
    return out


def memory(windows, events):
    """STEP3-MEASURE: live and reserved MiB (the allocator; app samples) at the install
    (before the first window), in each window, and the largest of the run."""
    vram = [e for e in events if e['event'] == 'vram']
    if not vram:
        return None
    first = windows[0]['wall_start'] if windows else math.inf
    install = [e for e in vram if e['wall_s'] < first]
    pick = lambda rows: dict(live_mib_last=rows[-1]['live_mib'], live_mib_max=max(e['live_mib'] for e in rows),
                             reserved_mib_last=rows[-1]['reserved_mib'], reserved_mib_max=max(e['reserved_mib'] for e in rows),
                             samples=len(rows)) if rows else None
    out = {'install': pick(install), 'run': pick(vram)}
    for w in windows:
        out[w['name']] = pick([e for e in vram if w['wall_start'] <= e['wall_s'] < w['wall_end']])
    return out


def summary(out):
    windows = json.loads((out / 'windows.json').read_text())
    rows = [json.loads(s) for s in (out / 'frames.jsonl').read_text().splitlines() if s.strip()]
    events, plants, torn = read_log(out / 'game.log')
    has = {e['event'] for e in events}
    result = {'flood_m3': windows['flood_m3'], 'size': os.environ.get('RENDER_BENCH_SIZE', '160x90'),
              'torn_meter_lines': torn, 'budget_ms': BUDGET_MS,
              'counters_absent': sorted(k for k in ('free_frame', 'tick', 'vram', 'pose_draw') if k not in has)
              + ([] if plants else ['plant_meter']),
              'memory': memory(windows['windows'], events), 'windows': []}
    for w in windows['windows']:
        data = [r for r in rows if w['start_ms'] <= r['t_ms'] < w['end_ms']]
        before = [r for r in rows if r['t_ms'] < w['start_ms']]
        seconds = (w['end_ms'] - w['start_ms']) / 1000
        head = dict(name=w['name'], seconds=seconds, command=w['command'],
                    weather_start=w['weather_start'], weather_end=w['weather_end'])
        if not data or seconds <= 0:
            # STEP3-MEASURE: an empty window is recorded as one, every measure unknown (None),
            # never zero, and never a reason to lose the other windows.
            row = dict(head, empty=True)
            row.update({k: None for k in ('world_pictures_s', 'camera_pictures_s', 'world_versions_s', 'sim_ticks_s',
                                          'fresh_pictures_s', 'gpu_work_ms_per_picture')})
            row.update(step3_fields(w, max(seconds, 1e-9), [], [], set()))
            row['budget'] = budget(row)
            result['windows'].append(row)
            continue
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
        # STEP3-MEASURE: the app's display loop (one frame row per Godot frame).
        display = [r['frame_ms'] for r in data if r.get('frame_ms') is not None]
        passes = sorted({k for r in data for k in (r.get('passes') or {})})
        gpu_ms = {}
        for key in passes:
            count = 'feed_pass_n' if key.startswith('feed_') else 'pass_fixed_n' if key.startswith('fixed_') else 'pass_free_n'
            measured = [r for r in data if (r.get('passes') or {}).get(key) is not None and r.get(count, 0) > 0]
            n = sum(r[count] for r in measured)
            gpu_ms[key] = sum(r['passes'][key] * r[count] for r in measured) / n if n else None
        # The GPU world can submit between camera frames. Include those intervals
        # in total work, keeping the camera-only quantiles for the frame tail.
        samples = total('pass_free_n')
        complete = samples and all('feed_pass_n' in r and 'free_gpu_ms' in r for r in data)
        row = dict(head,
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
            display_frames_s=len(display) / seconds,
            fresh_pictures_s=total('took') / seconds if all('took' in r for r in data) else None,
            gpu_work_ms_per_picture=total('free_gpu_ms') / samples if complete else None,
            display_frame_ms_p95=quantile(display, .95), display_frame_ms_max=max(display, default=None),
            sim_ticks_s=(data[-1]['tick'] - before[-1]['tick']) / seconds if before else None, target_ticks_s=20,
            pack_ms_p50=statistics.median(packs) if packs else None, pack_ms_max=max(packs, default=None),
            presenter_wait_ms_mean=statistics.mean(waits) if waits else None, presenter_wait_ms_max=max(waits, default=None),
            whole_paths=total('whole_paths'), full_uploads=total('full_uploads'), remeshed_chunks=total('remeshed_chunks'),
            mesh_all_reclasses=total('mesh_all_reclasses'),
            step_ms=window_mean('step_ms', 'session_stepped'), feed_ms=window_mean('feed_ms', 'feed_updates'),
            session_ms_scope='window means reconstructed from cumulative session means and counts; fresh single-world session',
            gpu_pass_ms=gpu_ms,
            longest_world_picture_gap_s=max(b-a for a,b in zip(pictures, pictures[1:])),
            gap_resolution='upload-submit wall timestamps; includes window edge gaps')
        row.update(step3_fields(w, seconds, events, plants, has))
        row['budget'] = budget(row)
        result['windows'].append(row)
    (out / 'summary.json').write_text(json.dumps(result, indent=2) + '\n')


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('phase', choices=['prepare', 'ready', 'run'])
    parser.add_argument('--out', type=Path, required=True)
    # STEP3-MEASURE: the source tree whose app this runs (default this checkout): a
    # paired bench points it at each revision's private tree, with this same driver.
    parser.add_argument('--root', type=Path, default=ROOT)
    args = parser.parse_args()
    out = args.out.resolve()
    root = args.root.resolve()
    out.mkdir(parents=True, exist_ok=True)
    # RF-SWITCH 4c: the window's size (plan §8, P-39's 4K run): RENDER_BENCH_SIZE=WxH, else 160x90.
    size = os.environ.get('RENDER_BENCH_SIZE', '160x90')
    if not re.fullmatch(r'[1-9][0-9]{1,4}x[1-9][0-9]{1,4}', size):
        raise SystemExit(f'RENDER_BENCH_SIZE must be WxH, not {size!r}')
    env = dict(os.environ, XDG_DATA_HOME=str(out / 'data'), XDG_CACHE_HOME=str(out / 'cache'),
               XDG_CONFIG_HOME=str(out / 'config'),
               CARGO_TARGET_DIR=str(root / 'target'), CARGO_BUILD_JOBS='4', CUBARIUM_CPUS='',
               CUBARIUM_GODOT_GPU='0', CUBARIUM_HIDDEN_SCREEN=size,
               CUBARIUM_FRAME_LOG=str(out / 'frames.jsonl'), CUBARIUM_PACK_LAPS='1',
               CUBARIUM_PIPELINE_CACHE=str(out / 'pipelines'), __GL_SHADER_DISK_CACHE_PATH=str(out / 'nvidia'),
               RENDER_BENCH_SAVES=str(out / 'data/godot/app_userdata/Cubarium/saves'),
               RENDER_BENCH_WINDOWS=str(out / 'windows.json'))
    try:
        expected = os.environ.get('RENDER_BENCH_COMMIT')
        if expected and root == ROOT and subprocess.check_output(['git', 'rev-parse', 'HEAD'], cwd=ROOT, text=True).strip() != expected:
            raise RuntimeError('worktree HEAD changed since submission')
        if args.phase == 'prepare':
            # The fonts are untracked, so a worktree has none: copy the main checkout's, wherever this
            # tree sits (the main checkout owns the common git dir).
            common = subprocess.check_output(['git', 'rev-parse', '--path-format=absolute', '--git-common-dir'], cwd=ROOT, text=True).strip()
            fonts = Path(common).parent / 'game/fonts'
            if fonts.resolve() != (root / 'game/fonts').resolve():
                shutil.copytree(fonts, root / 'game/fonts', dirs_exist_ok=True)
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
                subprocess.run(['timeout', '3600', 'bash', 'scripts/build-godot-ext.sh', '--release'], cwd=root, env=env, stdout=log, stderr=subprocess.STDOUT, check=True)
            return
        if args.phase == 'ready':
            if not (root / 'game/bin/libcubarium_godot.so').exists():
                raise RuntimeError('worktree extension missing')
            return
        # RF-VRAM: RENDER_BENCH_ARGS, more arguments for the app (e.g. --print-world-fps).
        extra = os.environ.get('RENDER_BENCH_ARGS', '').split()
        with (out / 'game.log').open('w') as log:
            # RENDER_BENCH_TIMEOUT: a shorter bound for a hand-run proof (seconds; 600 by default).
            subprocess.run(['timeout', os.environ.get('RENDER_BENCH_TIMEOUT', '600'), 'scripts/run-study.py', '--slot', '0', '--',
                            'scripts/hidden.sh', 'scripts/run-game.sh', '--resolution', size,
                            '--script', 'res://tests/render_meter.gd', *extra], cwd=root, env=env, stdout=log, stderr=subprocess.STDOUT, check=True)
        summary(out)
        (out / 'DONE').write_text('PASS\n')
    except Exception as error:
        (out / 'FAILED').write_text(str(error) + '\n')
        raise

if __name__ == '__main__':
    main()
