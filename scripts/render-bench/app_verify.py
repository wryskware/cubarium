#!/usr/bin/env python3
"""APP-VERIFY: the real Godot app on a staged copy of a saved world, one settled window.

    app_verify.py run OUT --tree TREE --save SAVE --lib SO [--picture 2560x1440] [--window 640x360]
                  [--settle 30] [--seconds 30] [--orbit 12] [--scale 100] [--no-frame-log]
    app_verify.py read OUT          # prints the figures (and writes OUT/app-verify.json)

`run` is the labd job's argv (spec app-verify-3070.json): TREE holds game/, assets/, config/ and
scripts/; SO is the release extension, installed into TREE's game/bin and imported there with this
host's Godot (headless); SAVE is a save folder, copied into private data under OUT. The app runs under scripts/hidden.sh (Xvfb) with private XDG folders, so nothing is read from
or written to anyone's own saves or settings. The settings are those of the probe's `base` arm
(/build/scratch/VEG-3070/run-arms3.sh): Smooth at 100 %, mapped shadows (CUBARIUM_RTX=0 and
ray_queries off), fine vines on, speed 1x, the camera turning 12 degrees a second, the app's
opening view; set both in the private settings file and by the app's launch flags.

The Godot loop: a 60 Hz loop (max_fps 60, vsync off) and, with --window smaller than --picture, a
full-size root viewport shown in a small window (game/tests/app_verify_meter.gd), because Xvfb's
copy of a full-size swapchain held earlier runs to about 7 frames a second at 4K
(scripts/render-bench/README.md). `read` states whether Godot's loop ran near 60 a second, so a
result limited by it shows as such.

`--scale N` sets the render scale (the settings file and the launch flag; 100 unless given).
`--no-frame-log` leaves CUBARIUM_FRAME_LOG unset: the frame log's rows cost the renderer's
presenter thread about 4 ms a picture on the RTX 3070 machine, so where that thread is the limit a
logged run reads low. Without the log the rates (pictures shown, ticks, Godot's loop) come from the
meter's own counts at the window's edges; card time a picture and the per-frame figures are absent.
"""
import argparse
import json
import math
import os
from pathlib import Path
import re
import shutil
import statistics
import subprocess
import sys

SLOT = 'Verify forest'
SETTINGS = """[view]
sampling=2
antialiasing="smooth"
render_scale={scale}
vine_fine=true
sun_shadows="map"
ray_queries=false
fixed_camera=false
frame_handoff=true

[shell]
waking_seen=true
boot_stream_seen=true
"""


def size(text):
    if not re.fullmatch(r'[1-9][0-9]{1,4}x[1-9][0-9]{1,4}', text):
        raise argparse.ArgumentTypeError(f'want WxH, not {text!r}')
    return text


def quantile(values, q):
    ordered = sorted(values)
    return ordered[math.ceil(q * len(ordered)) - 1] if ordered else None


def card(out, label):
    """What else is on the card, for the record (the 3070 lane is shared)."""
    try:
        text = subprocess.run(['nvidia-smi', '--query-gpu=name,utilization.gpu,memory.used,memory.total',
                               '--format=csv,noheader'], capture_output=True, text=True, timeout=20).stdout
        apps = subprocess.run(['nvidia-smi', '--query-compute-apps=pid,process_name,used_memory',
                               '--format=csv,noheader'], capture_output=True, text=True, timeout=20).stdout
        full = subprocess.run(['nvidia-smi'], capture_output=True, text=True, timeout=20).stdout
    except (OSError, subprocess.TimeoutExpired) as error:
        text, apps, full = f'nvidia-smi failed: {error}', '', ''
    (out / f'card-{label}.txt').write_text(text + '\n' + apps + '\n' + full)


def run(args):
    out = args.out.resolve()
    tree = args.tree.resolve()
    out.mkdir(parents=True, exist_ok=True)
    try:
        if not shutil.which('xvfb-run'):
            raise RuntimeError('xvfb-run is missing on this host (package xorg-server-xvfb): '
                               'scripts/hidden.sh cannot give the app a hidden display')
        godot = shutil.which('godot') or shutil.which('godot4')
        if not godot:
            raise RuntimeError('Godot executable missing')
        data, config, cache = out / 'data', out / 'config', out / 'cache'
        saves = data / 'godot/app_userdata/Cubarium/saves'
        saves.mkdir(parents=True, exist_ok=True)
        shutil.copytree(args.save, saves / SLOT, dirs_exist_ok=True)
        settings = out / 'settings.cfg'
        settings.write_text(SETTINGS.format(scale=args.scale))
        env = dict(os.environ, XDG_DATA_HOME=str(data), XDG_CONFIG_HOME=str(config), XDG_CACHE_HOME=str(cache),
                   CUBARIUM_RTX='0',
                   CUBARIUM_PIPELINE_CACHE=os.environ.get('CUBARIUM_PIPELINE_CACHE') or str(out / 'pipelines'),
                   CUBARIUM_HIDDEN_SCREEN=args.window,
                   APP_VERIFY_SAVES=str(saves), APP_VERIFY_SLOT=SLOT, APP_VERIFY_SETTINGS=str(settings),
                   APP_VERIFY_PICTURE=args.picture, APP_VERIFY_SETTLE=str(args.settle),
                   APP_VERIFY_SECONDS=str(args.seconds), APP_VERIFY_ORBIT_DPS=str(args.orbit),
                   APP_VERIFY_RESULT=str(out / 'meter.json'))
        env.pop('CUBARIUM_FRAME_LOG', None)
        (out / 'frames.jsonl').unlink(missing_ok=True)
        if not args.no_frame_log:
            env['CUBARIUM_FRAME_LOG'] = str(out / 'frames.jsonl')
        # Godot's card: the host's own (index 0, or its profile's) unless the job names one. On the desktop
        # index 0 is the display card, which cannot present on Xvfb: a run there passes --godot-gpu 1.
        env.pop('CUBARIUM_GODOT_GPU', None)
        if args.godot_gpu is not None:
            env['CUBARIUM_GODOT_GPU'] = str(args.godot_gpu)
        # Install the staged release extension into this job's own tree (never a checkout's game/bin),
        # register it and import the project with this host's Godot, headless (no window) and bounded.
        wrapper = out / 'godot-bounded'
        wrapper.write_text('#!/bin/sh\nexec timeout --kill-after=10 240 ' + godot + ' "$@"\n')
        wrapper.chmod(0o755)
        with (out / 'import.log').open('w') as log:
            subprocess.run(['bash', 'scripts/build-godot-ext.sh', '--lib', str(args.lib.resolve())], cwd=tree,
                           env=dict(env, GODOT_BIN=str(wrapper)), stdout=log, stderr=subprocess.STDOUT, check=True)
        if not (tree / 'game/.godot/global_script_class_cache.cfg').exists():
            raise RuntimeError(f'the headless import made no class cache; see {out}/import.log')
        card(out, 'before')
        command = ['timeout', '--signal=TERM', '--kill-after=20', str(args.timeout),
                   'scripts/hidden.sh', 'scripts/run-game.sh', '--resolution', args.window,
                   '--script', 'res://tests/app_verify_meter.gd',
                   '--', '--antialiasing', 'smooth', '--render-scale', str(args.scale), '--vine-fine', 'on',
                   '--sun-shadows', 'map', '--no-hdr']
        (out / 'command.txt').write_text(' '.join(command) + '\n')
        with (out / 'game.log').open('w') as log:
            code = subprocess.run(command, cwd=tree, env=env, stdout=log, stderr=subprocess.STDOUT).returncode
        card(out, 'after')
        if code != 0:
            raise RuntimeError(f'the app exited {code}; see {out}/game.log')
        summary = read(out)
        print(json.dumps(summary, indent=2))
        (out / 'APP-VERIFY-DONE').write_text('PASS\n')
    except Exception as error:
        (out / 'APP-VERIFY-FAILED').write_text(f'{error}\n')
        raise


def read(out):
    """The window's figures from meter.json (window edges) and frames.jsonl (one row a Godot frame)."""
    out = Path(out)
    meter = json.loads((out / 'meter.json').read_text())
    if 'error' in meter:
        raise RuntimeError(f"meter: {meter['error']}")
    start, end = meter['start'], meter['end']
    seconds = (end['t_ms'] - start['t_ms']) / 1000
    # Without the frame log (--no-frame-log) only the meter's own counts are there.
    log = out / 'frames.jsonl'
    logged = log.exists()
    rows = [json.loads(s) for s in log.read_text().splitlines() if s.strip()] if logged else []
    data = [r for r in rows if start['t_ms'] < r['t_ms'] <= end['t_ms']]
    total = lambda key: sum(float(r.get(key) or 0) for r in data)
    passes = total('pass_free_n')
    godot_gpu = [r['godot']['render_gpu_ms'] for r in data if (r.get('godot') or {}).get('render_gpu_ms') is not None]
    frame_ms = [r['frame_ms'] for r in data if r.get('frame_ms') is not None]
    display = len(data) / seconds
    result = dict(
        seconds=seconds,
        frame_log=logged,
        # Pictures Godot accepted a second: frames taken from the renderer (the frame log's `took`),
        # and the view's own count of pictures shown (`frames_shown`), which should agree.
        fresh_pictures_s=sum(1 for r in data if r.get('took')) / seconds if logged else None,
        frames_shown_s=(end['frames_shown'] - start['frames_shown']) / seconds,
        # Pictures the renderer finished a second (the camera's free frames).
        camera_pictures_s=total('free_frames') / seconds if logged else None,
        world_pictures_s=total('free_uploads') / seconds if logged else None,
        ticks_s=(end['tick'] - start['tick']) / seconds,
        # Card time a picture: the camera's and world's measured GPU work over the timed camera
        # pictures (as driver.py's gpu_work_ms_per_picture).
        gpu_ms_per_picture=total('free_gpu_ms') / passes if passes else None,
        # Godot's own loop: frames a second, its frame time, and its own GPU time a frame.
        godot_frames_s=(end['godot_frames'] - start['godot_frames']) / seconds,
        godot_frames_drawn_s=(end['frames_drawn'] - start['frames_drawn']) / seconds,
        frame_log_rows_s=display if logged else None,
        godot_frame_ms_p50=quantile(frame_ms, .5), godot_frame_ms_p95=quantile(frame_ms, .95),
        godot_render_gpu_ms_p50=quantile(godot_gpu, .5),
        godot_loop_limit=None,
        handoff_modes=sorted({str(r.get('handoff_mode')) for r in data}) if logged else None,
        bridge_ms_mean=statistics.mean(r['bridge_ms'] for r in data) if data and all('bridge_ms' in r for r in data) else None,
        present_wait_ms_mean=total('present_wait_ms') / max(total('present_calls'), 1) if data else None,
        # The renderer's own rate from the meter's counts (there with or without the frame log).
        settings={k: meter.get(k) for k in ('antialiasing', 'render_scale', 'sun_shadows', 'vine_fine', 'speed',
                                              'orbit_deg_s', 'settle_s', 'max_fps', 'vsync', 'content_scale')},
        sizes={k: meter.get(k) for k in ('window', 'viewport', 'view_size', 'raster')},
        first_picture_s=meter.get('first_picture_s'),
        frame_path=meter.get('frame_path'), handoff_state=meter.get('handoff_state'))
    # The renderer's own cumulative counts at the window's edges (there with or without the log):
    # pictures finished, card time a picture, the largest passes and the presenter's laps.
    a, b = start.get('stats') or {}, end.get('stats') or {}
    if a and b:
        delta = lambda key: float(b.get(key) or 0) - float(a.get(key) or 0)
        timed, drawn = delta('pass_free_n'), delta('free_frames')
        result['meter_pictures_s'] = drawn / seconds
        result['meter_gpu_ms_per_picture'] = delta('free_gpu_ms') / timed if timed else None
        result['meter_passes_ms'] = dict(sorted(
            ((k[5:-3], round(delta(k) / timed, 3)) for k in b if k.startswith('pass_') and k.endswith('_ms') and timed),
            key=lambda kv: -kv[1])[:14])
        result['meter_present_laps_ms'] = {k[12:-3]: round(delta(k) / drawn, 3) for k in b
                                           if k.startswith('present_lap_') and drawn}
    # Godot's loop is the limit when it runs well under its 60 a second and every loop took a picture.
    shown = result['fresh_pictures_s'] if logged else result['frames_shown_s']
    result['godot_loop_limit'] = bool(result['godot_frames_s'] < 55 and shown >= 0.9 * result['godot_frames_s'])
    (out / 'app-verify.json').write_text(json.dumps(result, indent=2) + '\n')
    return result


def show(result):
    s = result
    f = lambda v, n=1: '-' if v is None else f'{v:.{n}f}'
    print(f"window {f(s['seconds'])} s; picture {s['sizes']['view_size']} (viewport {s['sizes']['viewport']}, "
          f"window {s['sizes']['window']}); settings {s['settings']}")
    print(f"pictures Godot accepted /s  {f(s['fresh_pictures_s'])}   (frames_shown delta {f(s['frames_shown_s'])}/s)"
          "   <- set beside the probe's pictures/s")
    print(f"pictures renderer finished /s {f(s['camera_pictures_s'])}")
    print(f"ticks /s                      {f(s['ticks_s'])}   <- set beside the probe's ticks/s")
    print(f"card time a picture           {f(s['gpu_ms_per_picture'], 2)} ms")
    print(f"Godot loop                    {f(s['godot_frames_s'])} frames/s, frame p50 {f(s['godot_frame_ms_p50'])} ms, "
          f"p95 {f(s['godot_frame_ms_p95'])} ms, Godot GPU p50 {f(s['godot_render_gpu_ms_p50'], 2)} ms; "
          f"limit: {'YES, the Godot loop held the pictures' if s['godot_loop_limit'] else 'no'}")
    print(f"handoff {s['handoff_modes']} state {s['handoff_state']!r}; bridge {f(s['bridge_ms_mean'], 2)} ms/frame")
    if 'meter_pictures_s' in s:
        print(f"renderer's own counts: {f(s['meter_pictures_s'])} pictures/s, card {f(s['meter_gpu_ms_per_picture'], 2)} ms a picture")
        print(f"  passes, ms a picture: {s['meter_passes_ms']}")
        print(f"  presenter laps, ms a picture: {s['meter_present_laps_ms']}")


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = p.add_subparsers(dest='phase', required=True)
    r = sub.add_parser('run')
    r.add_argument('out', type=Path)
    r.add_argument('--tree', type=Path, required=True)
    r.add_argument('--save', type=Path, required=True)
    r.add_argument('--lib', type=Path, required=True, help='the release libcubarium_godot.so to install')
    r.add_argument('--picture', type=size, default='2560x1440')
    r.add_argument('--window', type=size, default='640x360')
    r.add_argument('--settle', type=float, default=30.0)
    r.add_argument('--seconds', type=float, default=30.0)
    r.add_argument('--orbit', type=float, default=12.0)
    r.add_argument('--scale', type=int, default=100, choices=range(25, 101), metavar='25..100',
                   help='the render scale, percent')
    r.add_argument('--no-frame-log', action='store_true',
                   help='leave the frame log off (its rows cost the presenter thread); rates from the meter only')
    r.add_argument('--timeout', type=int, default=480, help='bound on the whole app run, seconds')
    r.add_argument('--godot-gpu', type=int, help="Godot's --gpu-index (default: the host's own)")
    q = sub.add_parser('read')
    q.add_argument('out', type=Path)
    a = p.parse_args()
    if a.phase == 'run':
        run(a)
    else:
        show(read(a.out))


if __name__ == '__main__':
    sys.exit(main())
