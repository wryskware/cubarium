#!/usr/bin/env python3
"""CORE-3070 desktop check (5090): the tip against today's WGSL modules on the render core's
saved views. Run only through labd (spec `core_3070_desktop_check.json`): `run` shares the
GPU, `timing` runs exclusive (15 min cap).

The tip is either an environment or a binary:
  --set SET            one binary (--fwc); base1, base2 CUBARIUM_CORE_MODULES unset, tip
                       CUBARIUM_CORE_MODULES=SET (round 5's inline-only)
  --fwc-tip BIN        two binaries, no environment difference: base1, base2 run --fwc (main's
                       shaders), tip runs BIN (round 7's strict single-exit WGSL)
Cases, each at 1920x1080 and 3840x2160 on the CCD run-study's slot 0 picks (L3 group 0):
  water  the free-water save, core views whole/half/lake/low at two phases, FWC_WATERS=
         today,weather-calm (the traced water and the screen water: the rtx and direct passes)
  wide   the wide ring, FWC_WIDE_MODE=core (ambient-core view), founded once (seed 5, 16 ticks)

run (shared):  every arm and case with pictures (base1, tip, base2), which also warms each arm's
               own app pipeline cache and driver cache; compare.txt: tip and base2 against
               base1 per PNG (bytes equal, pixels differing, max and mean |a - b| of 255).
timing (exclusive): the app's cold compile per core part (FWC_CORE_PROBE serial, app and driver
               caches off), then the frame times (FWC_TIMING_ONLY, warm caches), each as
               base1, tip, base2 back to back; timings.txt with tip minus the bases' mean.

SET: `--set inline-only:NAMES`, or `--set @FILE` (the round-5 3070 job's final-set.txt; refused
when that job found no set compiling all six).
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import time

ARMS = ('base1', 'tip', 'base2')
SIZES = (('1080p', 1920, 1080), ('4k', 3840, 2160))
RUN_TIMEOUT = 600
TIMING_DEADLINE_S = 14 * 60


def read_set(value):
    if value.startswith('@'):
        lines = Path(value[1:]).read_text().splitlines()
        if not lines or len(lines) > 1:
            raise SystemExit(f'{value[1:]}: not a set that compiles all six entries: {lines}')
        value = lines[0].strip()
    if not value.startswith('inline-only:') or len(value) <= len('inline-only:'):
        raise SystemExit(f'--set must be inline-only:NAMES, got {value!r}')
    return value


def cases(tree, out):
    return {
        'water': (tree / 'inputs/fw-config.toml', tree / 'inputs/free-water-world',
                  {'FWC_WATERS': 'today,weather-calm'}),
        'wide': (tree / 'config/desktop/terrarium-wide.toml', out / 'wide-world', {'FWC_WIDE_MODE': 'core'}),
    }


def base_env(threads):
    env = dict(os.environ, CUBARIUM_THREADS=str(threads), FWC_THREADS=str(threads), RAYON_NUM_THREADS=str(threads),
               FWC_FOUND_TICKS='16', FWC_SEED='5')
    for key in list(env):
        if key.startswith(('FWC_', 'TLAS_CAPTURE', 'CUBARIUM_PIPELINE_CACHE', 'CUBARIUM_SERIAL', 'CUBARIUM_CORE_MODULES',
                           'CUBARIUM_SHADER_INLINE', 'CUBARIUM_PROBE_SOURCES', '__GL_SHADER_DISK_CACHE')) \
                and key not in {'FWC_THREADS', 'FWC_FOUND_TICKS', 'FWC_SEED'}:
            del env[key]
    return env


def run_fwc(args, dest, arm, case, size, extra, caches, timeout=RUN_TIMEOUT):
    """One free_water_capture child in `dest`; returns (rc, seconds)."""
    tree, out = args.tree.resolve(), args.out.resolve()
    config, save, overrides = cases(tree, out)[case]
    if dest.exists():
        shutil.rmtree(dest)
    dest.mkdir(parents=True)
    env = base_env(args.threads)
    env.update(overrides)
    kind = 'tip' if arm == 'tip' else 'base'
    if arm == 'tip' and args.set:
        env['CUBARIUM_CORE_MODULES'] = args.set
    if caches == 'warm':
        cache = out / 'cache' / kind
        (cache / 'nv').mkdir(parents=True, exist_ok=True)
        env.update(CUBARIUM_PIPELINE_CACHE=str(cache / 'app'), __GL_SHADER_DISK_CACHE_PATH=str(cache / 'nv'))
    else:
        (dest / 'nv').mkdir()
        env.update(CUBARIUM_PIPELINE_CACHE='', __GL_SHADER_DISK_CACHE='0', __GL_SHADER_DISK_CACHE_PATH=str(dest / 'nv'))
    env.update(extra)
    binary = args.fwc_tip if arm == 'tip' and args.fwc_tip else args.fwc
    argv = ['python3', str(tree / 'scripts/run-study.py'), '--slot', '0', '--', str(binary.resolve()), str(dest),
            str(config), str(save), str(size[1]), str(size[2])]
    (dest / 'command.json').write_text(json.dumps(dict(argv=argv, env={k: v for k, v in env.items()
        if k.startswith(('FWC_', 'CUBARIUM_', '__GL_'))}), indent=1) + '\n')
    start = time.monotonic()
    with (dest / 'run.log').open('w') as log:
        try:
            rc = subprocess.run(argv, cwd=tree, env=env, stdout=log, stderr=subprocess.STDOUT, timeout=timeout).returncode
        except subprocess.TimeoutExpired:
            rc = 124
    shutil.rmtree(dest / 'nv', ignore_errors=True)
    return rc, time.monotonic() - start


def check_binary(args):
    if hashlib.sha256(args.fwc.read_bytes()).hexdigest() != args.sha256:
        raise RuntimeError('staged free_water_capture differs from the compiled artifact')
    if args.fwc_tip and hashlib.sha256(args.fwc_tip.read_bytes()).hexdigest() != args.sha256_tip:
        raise RuntimeError('staged tip free_water_capture differs from the compiled artifact')


def tip_text(args):
    return (f'tip CUBARIUM_CORE_MODULES={args.set}; bases unset' if args.set
            else f'tip binary {args.fwc_tip.name} of {args.commit_tip}; bases {args.fwc.name} of {args.commit}')


def diff(a, b):
    import numpy as np
    from PIL import Image
    if a.read_bytes() == b.read_bytes():
        return True, 0, 0, 0.0
    x = np.asarray(Image.open(a).convert('RGBA'), dtype=np.int16)
    y = np.asarray(Image.open(b).convert('RGBA'), dtype=np.int16)
    if x.shape != y.shape:
        return False, -1, 255, 255.0
    d = np.abs(x - y)
    return False, int((d.max(axis=2) > 0).sum()), int(d.max()), float(d.mean())


def do_run(args):
    check_binary(args)
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    (out / 'set.txt').write_text((args.set or f'binary {args.commit_tip}') + '\n')
    rows = [f'CORE-3070 desktop check, pictures; {args.commit}; {tip_text(args)}.']
    failed = []
    for case in ('water', 'wide'):
        for size in SIZES:
            for arm in ARMS:
                dest = out / 'pictures' / arm / size[0] / case
                rc, secs = run_fwc(args, dest, arm, case, size, {}, 'warm')
                pngs = sorted((dest / 'frames').glob('*.png')) if (dest / 'frames').exists() else []
                modules = sorted(set(re.findall(r'core-modules: .*', (dest / 'run.log').read_text(errors='replace'))))
                rows.append(f'{arm}/{size[0]}/{case}: rc {rc}, {secs:.0f} s, {len(pngs)} PNGs'
                            + ''.join(f'\n  {m[:160]}' for m in modules[:8]))
                if rc != 0 or not pngs:
                    failed.append(f'{arm}/{size[0]}/{case}')
                (out / 'pictures.txt').write_text('\n'.join(rows) + '\n')
    lines, worst = [], {}
    for case in ('water', 'wide'):
        for size in SIZES:
            left = out / 'pictures' / 'base1' / size[0] / case / 'frames'
            names = sorted(p.name for p in left.glob('*.png')) if left.exists() else []
            for arm in ('tip', 'base2'):
                for name in names:
                    right = out / 'pictures' / arm / size[0] / case / 'frames' / name
                    if not right.exists():
                        lines.append(f'{arm}/{size[0]}/{case}/{name}: MISSING')
                        continue
                    same, pixels, peak, mean = diff(left / name, right)
                    lines.append(f'{arm}/{size[0]}/{case}/{name}: {"IDENTICAL" if same else "DIFFER"} '
                                 f'pixels {pixels} max {peak} mean {mean:.4f}')
                    w = worst.setdefault(arm, [0, 0, 0])
                    w[0] += 0 if same else 1
                    w[1], w[2] = max(w[1], pixels), max(w[2], peak)
    lines.insert(0, 'against base1: ' + '; '.join(f'{arm}: {w[0]} PNGs differ, most pixels {w[1]}, max |a-b| {w[2]}'
                                                   for arm, w in worst.items()))
    (out / 'compare.txt').write_text('\n'.join(lines) + '\n')
    if failed:
        (out / 'FAILED').write_text('picture runs failed: ' + ', '.join(failed) + '\n')
        raise SystemExit('picture runs failed: ' + ', '.join(failed))
    print(lines[0], flush=True)
    return 0


def do_timing(args):
    check_binary(args)
    out = args.out.resolve()
    begun = time.monotonic()
    rows = [f'CORE-3070 desktop check, exclusive timing; {args.commit}; {tip_text(args)}.',
            'Order per row: base1, tip, base2. CPUs: run-study slot 0 (L3 group 0).']
    times = {}

    def write():
        (out / 'timings.txt').write_text('\n'.join(rows) + '\n')

    def one(label, arm, case, size, extra, caches, pattern):
        if time.monotonic() - begun > TIMING_DEADLINE_S:
            rows.append(f'{label} {arm}: SKIPPED: timing deadline')
            return
        dest = out / 'timing' / label / arm
        rc, secs = run_fwc(args, dest, arm, case, size, extra, caches)
        found = []
        for name in ('probe.txt', 'times.txt'):
            if (dest / name).exists():
                found += [l for l in (dest / name).read_text().splitlines() if re.match(pattern, l)]
        rows.append(f'{label} {arm}: rc {rc}, {secs:.1f} s wall' + ''.join(f'\n  {l}' for l in found))
        for line in found:
            m = re.match(r'(compiled \S+|time [^:]+): (?:frame )?(?:in )?([\d.]+) ms', line) or \
                re.match(r'(compiled \S+) in ([\d.]+) ms', line)
            if m:
                times.setdefault((label, m.group(1)), {})[arm] = float(m.group(2))
        times.setdefault((label, 'wall s'), {})[arm] = secs
        write()

    # The app's cold compile of each core part, no caches.
    for arm in ARMS:
        one('compile-1080p-water', arm, 'water', SIZES[0],
            {'FWC_CORE_PROBE': 'serial:primary,refine,life,mesh,rest'}, 'cold', r'compiled ')
    # Frame times, warm caches.
    for case in ('water', 'wide'):
        for size in SIZES:
            for arm in ARMS:
                one(f'frames-{size[0]}-{case}', arm, case, size, {'FWC_TIMING_ONLY': '1'}, 'warm', r'time ')
    rows.append('-- tip against the bases (ms; tip - mean(base1, base2); spread = |base1 - base2|)')
    for (label, what), arms in times.items():
        if all(a in arms for a in ARMS):
            mean = (arms['base1'] + arms['base2']) / 2
            rows.append(f'{label} {what}: base1 {arms["base1"]:.3f}, tip {arms["tip"]:.3f}, base2 {arms["base2"]:.3f}; '
                        f'tip - bases {arms["tip"] - mean:+.3f} ({(arms["tip"] - mean) / mean * 100 if mean else 0:+.1f}%), '
                        f'spread {abs(arms["base1"] - arms["base2"]):.3f}')
    rows.append(f'timing done in {(time.monotonic() - begun) / 60:.1f} min')
    write()
    (out / 'DONE').write_text('core-3070 desktop check done\n')
    return 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('mode', choices=('run', 'timing'))
    parser.add_argument('--fwc', type=Path, required=True)
    parser.add_argument('--sha256', required=True)
    parser.add_argument('--tree', type=Path, required=True)
    parser.add_argument('--out', type=Path, required=True)
    parser.add_argument('--commit', required=True)
    parser.add_argument('--set', help='inline-only:NAMES or @final-set.txt')
    parser.add_argument('--fwc-tip', type=Path, help="the tip's free_water_capture (instead of --set)")
    parser.add_argument('--sha256-tip')
    parser.add_argument('--commit-tip')
    parser.add_argument('--threads', type=int, default=8)
    args = parser.parse_args()
    if bool(args.set) == bool(args.fwc_tip):
        parser.error('give exactly one of --set and --fwc-tip')
    if args.fwc_tip and not (args.sha256_tip and args.commit_tip):
        parser.error('--fwc-tip needs --sha256-tip and --commit-tip')
    args.set = read_set(args.set) if args.set else None
    return do_run(args) if args.mode == 'run' else do_timing(args)


if __name__ == '__main__':
    raise SystemExit(main())
