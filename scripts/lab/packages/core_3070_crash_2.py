#!/usr/bin/env python3
"""CORE-3070 round 2: which construct in the render core's shaders crashes eidolon's RTX 3070.

Run only through labd. Round 1 (1025-230534) showed every primary, refine and mesh compile
segfaults in the driver alone, serial or concurrent, with or without the app's cache; life and
the small passes compile. This round compiles single entry points with no world loaded
(core_compile_probe, seconds per mode), each in its own child so a segfault ends only that mode:

1. reach: each core / mesh shade / water compute entry point from its WGSL (today's modules);
2. inlining: the entry points that crashed (and primary, refine) built in naga IR, specialised
   and inlined as the walk's fragment modules are (CUBARIUM_CORE_MODULES=inline);
3. if every crash compiles inlined, the three original render-core captures with that setting;
4. features: refine from its WGSL with single specialisation switches off;
5. the fixed renderer's walk with its own inlining off (CUBARIUM_SHADER_INLINE=off).
Every mode starts with the NVIDIA driver's disk cache off and a fresh cache path.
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

SPEC = '111011000001'  # round 1's: LIT SHADOWS REFLECTIONS . GLOW AO . . . . . PLANT_LIGHT
REACH = [
    ('core', 'refine'), ('core', 'primary'), ('core', 'atmos'),
    ('shade', 'shade'), ('shade', 'extra'), ('shade', 'extraJob'), ('shade', 'extraPlan'), ('shade1', 'motion'),
    ('shade', 'waterCount'), ('shade', 'waterEmit'), ('shade', 'waterTiles'), ('shade', 'waterShade'),
    ('water', 'waterShade'), ('water', 'waterExtra'), ('water', 'waterScreen'),
]
# Refine from its WGSL with one [light] switch off (world.wgsl @id), then all of them.
FEATURES = [('shadows', 1), ('reflections', 2), ('glow', 4), ('ao', 5), ('plant-light', 11), ('all', None)]
CAPTURES = [
    ('capture-wide-core-2560x720', '2560x720', 'config/desktop/terrarium-wide.toml', 'wide-world', {'FWC_WIDE_MODE': 'core'}),
    ('capture-water-1920x1080', '1920x1080', 'inputs/fw-config.toml', 'free-water-world', {'FWC_WATERS': 'weather-calm'}),
    ('capture-water-2560x1440', '2560x1440', 'inputs/fw-config.toml', 'free-water-world', {'FWC_WATERS': 'weather-calm'}),
]
PROBE_TIMEOUT = 180
FWC_TIMEOUT = 300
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
    parser.add_argument('--probe', type=Path, required=True)
    parser.add_argument('--fwc', type=Path, required=True)
    parser.add_argument('--tree', type=Path, required=True)
    parser.add_argument('--out', type=Path, required=True)
    parser.add_argument('--commit', required=True)
    parser.add_argument('--probe-sha256', required=True)
    parser.add_argument('--fwc-sha256', required=True)
    args = parser.parse_args()
    begun = time.monotonic()
    left = lambda: DEADLINE_S - (time.monotonic() - begun)
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    tree, probe, fwc = args.tree.resolve(), args.probe.resolve(), args.fwc.resolve()
    for binary, sha in ((probe, args.probe_sha256), (fwc, args.fwc_sha256)):
        if hashlib.sha256(binary.read_bytes()).hexdigest() != sha:
            raise RuntimeError(f'staged {binary.name} differs from the compiled artifact')
    identity = subprocess.run(['nvidia-smi', '--query-gpu=name,driver_version,memory.total,memory.free,utilization.gpu', '--format=csv'],
                              text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=15)
    (out / 'gpu-identity.txt').write_text(identity.stdout)
    if identity.returncode or 'RTX 3070' not in identity.stdout:
        raise RuntimeError('expected eidolon RTX 3070; inspect gpu-identity.txt')
    rows = [f'CORE-3070 round 2; commit {args.commit}; core_compile_probe + free_water_capture --release --features rtx; 2 CPUs.',
            identity.stdout.strip(),
            'Driver disk cache off in every mode. rc -11 = SIGSEGV, 124 = timed out, 0 = compiled, 1 = error (see run.log).',
            'label | source entry | module | spec | rc | seconds | result']
    summary = out / 'summary.txt'

    def write():
        summary.write_text('\n'.join(rows) + '\n')

    write()
    base = dict(os.environ, CUBARIUM_THREADS='2', FWC_THREADS='2', RAYON_NUM_THREADS='2',
                FWC_TIMING_ONLY='1', FWC_FOUND_TICKS='16', FWC_SEED='5', __GL_SHADER_DISK_CACHE='0')
    for key in list(base):
        if key.startswith(('FWC_', 'TLAS_CAPTURE', 'CUBARIUM_PIPELINE_CACHE', 'CUBARIUM_SERIAL', 'CUBARIUM_CORE_MODULES',
                           'CUBARIUM_SHADER_INLINE')) and key not in {'FWC_THREADS', 'FWC_TIMING_ONLY', 'FWC_FOUND_TICKS', 'FWC_SEED'}:
            del base[key]
    # One instance at a time, placed by run-study on one L3 and bound to two of its CPUs.
    bounded = ['python3', str(tree / 'scripts/run-study.py'), '--slot', '0', '--',
               'python3', str(Path(__file__).resolve()), '--bounded-exec']

    def probe_mode(label, source, entry, how, spec, timeout=PROBE_TIMEOUT):
        if left() < 60:
            rows.append(f'{label} | {source} {entry} | {how} | {spec} | SKIPPED: package deadline')
            write()
            return None
        dest = out / label
        if dest.exists():
            shutil.rmtree(dest)
        dest.mkdir(parents=True)
        env = dict(base, __GL_SHADER_DISK_CACHE_PATH=str(dest / 'nv-cache'), CUBARIUM_PIPELINE_CACHE='')
        (dest / 'nv-cache').mkdir()
        rc, secs = run_child(bounded + [str(probe), source, entry, how, spec], tree, env, dest, min(timeout, left()))
        log = (dest / 'run.log').read_text(errors='replace')
        found = re.findall(r'compiled \S+ in \d+ ms|core-modules: .*', log)
        note = '; '.join(found)[:300] or (log.strip().splitlines()[-1][:200] if log.strip() and rc not in (0, -11) else '-')
        rows.append(f'{label} | {source} {entry} | {how} | {spec} | {rc} | {secs:.0f} | {note}')
        write()
        shutil.rmtree(dest / 'nv-cache', ignore_errors=True)
        return rc

    def fwc_mode(label, config, save_dir, size, overrides, timeout=FWC_TIMEOUT):
        if left() < 120:
            rows.append(f'{label}: SKIPPED: package deadline')
            write()
            return None
        dest = out / label
        if dest.exists():
            shutil.rmtree(dest)
        dest.mkdir(parents=True)
        env = dict(base, __GL_SHADER_DISK_CACHE_PATH=str(dest / 'nv-cache'), CUBARIUM_PIPELINE_CACHE=str(dest / 'app-cache'),
                   **overrides)
        (dest / 'nv-cache').mkdir()
        rc, secs = run_child(bounded + [str(fwc), str(dest), str(config), str(save_dir), *size.split('x')], tree, env, dest,
                             min(timeout, left()))
        times = dest / 'times.txt'
        lines = [l for l in times.read_text().splitlines() if l.startswith('time ')] if times.exists() else []
        if times.exists():
            shutil.copyfile(times, out / f'times-{label}.txt')
        log = (dest / 'run.log').read_text(errors='replace')
        fallbacks = [l for l in log.splitlines() if 'left as WGSL' in l]
        inlined = len([l for l in log.splitlines() if l.startswith('core-modules:') and 'inlined in' in l])
        rows.append(f'{label}: rc {rc}, {secs:.0f} s, {len(lines)} time rows, {inlined} core modules inlined, '
                    f'{len(fallbacks)} left as WGSL' + ''.join(f'\n  {l}' for l in lines + fallbacks[:6]))
        write()
        shutil.rmtree(dest / 'nv-cache', ignore_errors=True)
        shutil.rmtree(dest / 'app-cache', ignore_errors=True)
        return rc

    # 1. Reach: today's WGSL modules, one entry point each.
    rows.append('-- 1. today\'s WGSL modules, one entry point each')
    reach = {}
    for source, entry in REACH:
        reach[(source, entry)] = probe_mode(f'wgsl-{source}-{entry}', source, entry, 'wgsl', SPEC)
    # 2. The crashes (and primary, refine) inlined as the walk's are.
    rows.append('-- 2. built in naga IR, specialised and inlined (CUBARIUM_CORE_MODULES=inline: the walk\'s keep list, glyph)')
    inlined = {}
    for (source, entry), rc in reach.items():
        if rc != 0 or entry in ('primary', 'refine'):
            inlined[(source, entry)] = probe_mode(f'inline-{source}-{entry}', source, entry, 'inline', SPEC)
    if inlined.get(('core', 'refine')) != 0:
        for keep in ('all', 'glyph,shade'):
            probe_mode(f'inline-{keep.replace(",", "+")}-core-refine', 'core', 'refine', f'inline:{keep}', SPEC)
    crashed = [k for k, rc in reach.items() if rc not in (0, None)]
    fixed = bool(inlined) and all(inlined.get(k) == 0 for k in set(crashed) | {('core', 'refine'), ('core', 'primary')})
    rows.append(f'today\'s modules failing: {", ".join(f"{s}:{e}" for s, e in crashed) or "none"}; '
                f'every one of them (and primary, refine) compiles inlined: {"yes" if fixed else "no"}')
    write()

    def captures():
        rows.append('-- 3. the three original render-core captures with CUBARIUM_CORE_MODULES=inline')
        for label, size, config, save, overrides in CAPTURES:
            save_dir = out / 'wide-world' if save == 'wide-world' else tree / 'inputs' / save
            fwc_mode(label + '-inline', tree / config, save_dir, size, dict(overrides, CUBARIUM_CORE_MODULES='inline'))
        shutil.rmtree(out / 'wide-world', ignore_errors=True)

    def features():
        rows.append('-- 4. refine from its WGSL with [light] switches off')
        if reach.get(('core', 'refine')) == 0:
            rows.append('skipped: refine compiled from its WGSL here')
            return
        for name, bit in FEATURES:
            spec = list(SPEC)
            if bit is None:
                spec = ['1'] + ['0'] * 11
            else:
                spec[bit] = '0'
            probe_mode(f'wgsl-core-refine-no-{name}', 'core', 'refine', 'wgsl', ''.join(spec))

    def walk_uninlined():
        rows.append('-- 5. the fixed renderer\'s walk with its own inlining off (compiles the walk, then stops)')
        fwc_mode('walk-uninlined', tree / 'inputs/fw-config.toml', tree / 'inputs/free-water-world', '1920x1080',
                 {'CUBARIUM_SHADER_INLINE': 'off', 'FWC_CORE_PROBE': 'spirv'})

    if fixed:
        captures()
        features()
        walk_uninlined()
    else:
        rows.append('captures skipped: not every failing module compiles inlined')
        features()
        walk_uninlined()
    rows.append('DONE')
    write()
    (out / 'DONE').write_text('core-3070 round 2 done\n')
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
