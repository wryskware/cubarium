#!/usr/bin/env python3
"""CORE-3070: which part of the render core's pipeline compile crashes eidolon's RTX 3070.

Run only through labd. Each mode is one free_water_capture child (FWC_CORE_PROBE) on the
saved free-water world, so a driver segfault ends that mode only; its label and exit status
go to summary.txt. Every mode starts with the NVIDIA driver's disk cache off (and a fresh
cache path), so no mode sees another's compiled pipelines; "app cache on" gives the app's own
wgpu pipeline cache a fresh directory, "off" disables it (CUBARIUM_PIPELINE_CACHE="").
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import signal
import shutil
import subprocess
import sys
import time

# (label, FWC_CORE_PROBE, app pipeline cache on, CUBARIUM_SERIAL_COMPILES)
MODES = [
    ('refine-alone-nocache', 'serial:refine', False, False),
    ('primary-alone-nocache', 'serial:primary', False, False),
    ('refine+primary-concurrent-nocache', 'concurrent:refine,primary', False, False),
    ('full-serial-nocache', 'serial:full', False, True),
    ('full-serial-cache', 'serial:full', True, True),
    ('refine-alone-cache', 'serial:refine', True, False),
    ('full-parallel-cache', 'serial:full', True, False),
    ('primary-then-refine-one-thread-nocache', 'serial:primary,refine', False, False),
    ('refine+primary-concurrent-cache', 'concurrent:refine,primary', True, False),
    ('life-alone-nocache', 'serial:life', False, False),
    ('mesh-alone-serial-nocache', 'serial:mesh', False, True),
    ('rest-alone-nocache', 'serial:rest', False, False),
]
# The original three render-core captures (job 1025-195136), with serial compiles, run only
# when full-serial-nocache passed and time remains.
CAPTURES = [
    ('capture-wide-core-2560x720-serial', '2560x720', 'config/desktop/terrarium-wide.toml', 'wide-world', {'FWC_WIDE_MODE': 'core'}),
    ('capture-water-1920x1080-serial', '1920x1080', 'inputs/fw-config.toml', 'free-water-world', {'FWC_WATERS': 'weather-calm'}),
    ('capture-water-2560x1440-serial', '2560x1440', 'inputs/fw-config.toml', 'free-water-world', {'FWC_WATERS': 'weather-calm'}),
]
MODE_TIMEOUT = 300
DEADLINE_S = 46 * 60


def run_child(command, cwd, env, dest, timeout):
    dest.mkdir(parents=True, exist_ok=True)
    (dest / 'command.json').write_text(json.dumps(dict(command=command, env={k: v for k, v in env.items()
        if k.startswith(('FWC_', 'CUBARIUM_', '__GL_', 'MESA_'))}), indent=1) + '\n')
    start = time.monotonic()
    with (dest / 'run.log').open('w') as log:
        proc = subprocess.Popen(command, cwd=cwd, env=env, stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
        try:
            rc = proc.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            # Only this package's own child session, never other eidolon tasks.
            os.killpg(proc.pid, signal.SIGTERM)
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                os.killpg(proc.pid, signal.SIGKILL)
                proc.wait(timeout=5)
            rc = 124
    return rc, time.monotonic() - start


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary', type=Path, required=True)
    parser.add_argument('--tree', type=Path, required=True)
    parser.add_argument('--out', type=Path, required=True)
    parser.add_argument('--commit', required=True)
    parser.add_argument('--binary-sha256', required=True)
    args = parser.parse_args()
    begun = time.monotonic()
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    tree, binary = args.tree.resolve(), args.binary.resolve()
    if hashlib.sha256(binary.read_bytes()).hexdigest() != args.binary_sha256:
        raise RuntimeError('staged binary differs from the compiled artifact')
    identity = subprocess.run(['nvidia-smi', '--query-gpu=name,driver_version,memory.total,memory.free,utilization.gpu', '--format=csv'],
                              text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=15)
    (out / 'gpu-identity.txt').write_text(identity.stdout)
    if identity.returncode or 'RTX 3070' not in identity.stdout:
        raise RuntimeError('expected eidolon RTX 3070; inspect gpu-identity.txt')
    rows = [f'CORE-3070 compile probe; commit {args.commit}; free_water_capture --release --features rtx; 2 CPUs.',
            identity.stdout.strip(),
            'Driver disk cache off in every mode. rc -11 = SIGSEGV, 124 = timed out, 0 = compiled.',
            'label | FWC_CORE_PROBE | app cache | serial compiles | rc | seconds | compiled lines']
    summary = out / 'summary.txt'
    summary.write_text('\n'.join(rows) + '\n')
    base = dict(os.environ, CUBARIUM_THREADS='2', FWC_THREADS='2', RAYON_NUM_THREADS='2',
                FWC_TIMING_ONLY='1', FWC_FOUND_TICKS='16', FWC_SEED='5', __GL_SHADER_DISK_CACHE='0')
    for key in list(base):
        if key.startswith(('FWC_', 'TLAS_CAPTURE', 'CUBARIUM_PIPELINE_CACHE', 'CUBARIUM_SERIAL')) and key not in {
                'FWC_THREADS', 'FWC_TIMING_ONLY', 'FWC_FOUND_TICKS', 'FWC_SEED'}:
            del base[key]
    # One instance at a time, placed by run-study on one L3 and bound to two of its CPUs.
    bounded = ['python3', str(tree / 'scripts/run-study.py'), '--slot', '0', '--',
               'python3', str(Path(__file__).resolve()), '--bounded-exec', str(binary)]
    water = [str(tree / 'inputs/fw-config.toml'), str(tree / 'inputs/free-water-world'), '1920', '1080']
    results = {}
    for index, (label, probe, cache, serial) in enumerate(MODES):
        left = DEADLINE_S - (time.monotonic() - begun)
        if left < 60:
            rows.append(f'{label} | {probe} | SKIPPED: package deadline')
            continue
        dest = out / label
        if dest.exists():
            shutil.rmtree(dest)
        dest.mkdir(parents=True)
        env = dict(base, FWC_CORE_PROBE=probe, __GL_SHADER_DISK_CACHE_PATH=str(dest / 'nv-cache'),
                   CUBARIUM_PIPELINE_CACHE=str(dest / 'app-cache') if cache else '')
        (dest / 'nv-cache').mkdir()
        if serial:
            env['CUBARIUM_SERIAL_COMPILES'] = '1'
        if index == 0:
            env['FWC_CORE_SPIRV'] = str(out / 'spirv')
        rc, secs = run_child(bounded + [str(dest), *water], tree, env, dest, min(MODE_TIMEOUT, left))
        log = (dest / 'run.log').read_text(errors='replace')
        compiled = '; '.join(re.findall(r'compiled \S+ in \d+ ms', log)) or '-'
        results[label] = rc
        rows.append(f'{label} | {probe} | {"on" if cache else "off"} | {"yes" if serial else "no"} | {rc} | {secs:.0f} | {compiled}')
        summary.write_text('\n'.join(rows) + '\n')
        shutil.rmtree(dest / 'nv-cache', ignore_errors=True)
        shutil.rmtree(dest / 'app-cache', ignore_errors=True)
    spirv = out / 'spirv'
    if spirv.is_dir() and shutil.which('spirv-val'):
        for spv in sorted(spirv.glob('*.spv')):
            for env_name in ('spv1.6', 'vulkan1.3'):
                val = subprocess.run(['spirv-val', '--target-env', env_name, str(spv)], text=True,
                                     stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=60)
                (spirv / f'{spv.stem}.val-{env_name}.txt').write_text(val.stdout)
                first = val.stdout.strip().splitlines()[0] if val.stdout.strip() else 'ok'
                rows.append(f'spirv-val {env_name} {spv.name}: rc {val.returncode}: {first[:160]}')
    elif spirv.is_dir():
        rows.append('spirv-val not on PATH; SPIR-V kept in spirv/')
    if results.get('full-serial-nocache') == 0:
        rows.append('captures with CUBARIUM_SERIAL_COMPILES=1 (the original three):')
        for label, size, config, save, overrides in CAPTURES:
            left = DEADLINE_S - (time.monotonic() - begun)
            if left < 120:
                rows.append(f'{label}: SKIPPED: package deadline')
                continue
            dest = out / label
            env = dict(base, CUBARIUM_SERIAL_COMPILES='1', __GL_SHADER_DISK_CACHE_PATH=str(dest / 'nv-cache'),
                       CUBARIUM_PIPELINE_CACHE=str(dest / 'app-cache'), **overrides)
            env.pop('__GL_SHADER_DISK_CACHE')
            (dest / 'nv-cache').mkdir(parents=True, exist_ok=True)
            save_dir = out / 'wide-world' if save == 'wide-world' else tree / 'inputs' / save
            rc, secs = run_child(bounded + [str(dest), str(tree / config), str(save_dir), *size.split('x')], tree, env, dest,
                                 min(MODE_TIMEOUT, left))
            times = dest / 'times.txt'
            lines = [l for l in times.read_text().splitlines() if l.startswith('time ')] if times.exists() else []
            if times.exists():
                shutil.copyfile(times, out / f'times-{label}.txt')
            rows.append(f'{label}: rc {rc}, {secs:.0f} s, {len(lines)} time rows' + ''.join(f'\n  {l}' for l in lines))
            summary.write_text('\n'.join(rows) + '\n')
            shutil.rmtree(dest / 'nv-cache', ignore_errors=True)
            shutil.rmtree(dest / 'app-cache', ignore_errors=True)
        shutil.rmtree(out / 'wide-world', ignore_errors=True)
    else:
        rows.append('captures skipped: full-serial-nocache did not compile')
    rows.append('DONE')
    summary.write_text('\n'.join(rows) + '\n')
    (out / 'DONE').write_text('core-3070 probe done\n')
    print('\n'.join(rows), flush=True)
    return 0


if __name__ == '__main__':
    if sys.argv[1:2] == ['--bounded-exec']:
        # run-study selected this L3 on the execution host; bound to two of its CPUs.
        cpus = sorted(os.sched_getaffinity(0))[:2]
        os.sched_setaffinity(0, cpus)
        print(f'instance CPUs: {cpus}', file=sys.stderr, flush=True)
        os.execv(sys.argv[2], sys.argv[2:])
    raise SystemExit(main())
