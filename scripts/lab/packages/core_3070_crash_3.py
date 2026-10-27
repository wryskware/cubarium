#!/usr/bin/env python3
"""CORE-3070 round 3: the one function whose staying a call crashes eidolon's RTX 3070, then the rewrite.

Run only through labd. Round 2 (1025-235414): refine, primary and the four water entries crash
the 3070's compiler from their WGSL; refine, primary and waterScreen compile when built in naga
IR, specialised and inlined. Static reading (core_callgraph, a90be06e) names rcFirst, which
returns Hit, the shaders' only struct with a bool member; e0907722 makes Hit.found a u32.

One adaptive job, every compile in its own child (core_compile_probe, no world):
1. bisection on the BASE probe (bc9f4f6e WGSL): refine inlined but for a keep list. Inline
   everything (should pass), keep every reached function (should crash), keep refine's
   crash-only suspects, keep rcFirst alone; then ddmin the smallest crashing keep list
   down to a 1-minimal set M; then keep everything but M (inline M alone). Confirmed on
   water waterScreen: keep M (should crash), keep everything but M.
2. the FIX probe (e0907722 WGSL): the six crashing entries from their WGSL, not inlined.
3. if all six compile: the three original render-core captures with the fixed binary.
A crash is a signal exit (rc < 0); a timeout (124) counts as no crash.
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

SPEC = '111011000001'  # rounds 1-2: LIT SHADOWS REFLECTIONS . GLOW AO . . . . . PLANT_LIGHT
CRASHED = [('core', 'refine'), ('core', 'primary'), ('shade', 'waterShade'),
           ('water', 'waterShade'), ('water', 'waterExtra'), ('water', 'waterScreen')]
CAPTURES = [
    ('capture-wide-core-2560x720', '2560x720', 'config/desktop/terrarium-wide.toml', 'wide-world', {'FWC_WIDE_MODE': 'core'}),
    ('capture-water-1920x1080', '1920x1080', 'inputs/fw-config.toml', 'free-water-world', {'FWC_WATERS': 'weather-calm'}),
    ('capture-water-2560x1440', '2560x1440', 'inputs/fw-config.toml', 'free-water-world', {'FWC_WATERS': 'weather-calm'}),
]
BISECT_TIMEOUT = 120
FIX_TIMEOUT = 150
FWC_TIMEOUT = 300
BISECT_BUDGET_S = 16 * 60
DEADLINE_S = 50 * 60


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


def crashed(rc):
    return rc is not None and rc < 0


def chunks(items, n):
    size, extra = divmod(len(items), n)
    out, i = [], 0
    for k in range(n):
        j = i + size + (1 if k < extra else 0)
        if j > i:
            out.append(items[i:j])
        i = j
    return out


def ddmin(items, crashes):
    """Zeller's ddmin: a 1-minimal sublist of `items` for which `crashes` holds (it holds for items)."""
    n = 2
    while len(items) >= 2:
        parts = chunks(items, n)
        for part in parts:
            if crashes(part):
                items, n = part, 2
                break
        else:
            for part in parts:
                rest = [x for x in items if x not in part]
                if rest and crashes(rest):
                    items, n = rest, max(n - 1, 2)
                    break
            else:
                if n >= len(items):
                    break
                n = min(len(items), 2 * n)
                continue
    return items


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--probe-base', type=Path, required=True)
    parser.add_argument('--probe-fix', type=Path, required=True)
    parser.add_argument('--fwc', type=Path, required=True)
    parser.add_argument('--lists', type=Path, required=True)
    parser.add_argument('--tree', type=Path, required=True)
    parser.add_argument('--out', type=Path, required=True)
    parser.add_argument('--commit-base', required=True)
    parser.add_argument('--commit-fix', required=True)
    parser.add_argument('--sha256', nargs=3, required=True, metavar=('BASE', 'FIX', 'FWC'))
    args = parser.parse_args()
    begun = time.monotonic()
    left = lambda: DEADLINE_S - (time.monotonic() - begun)
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    tree, base_probe, fix_probe, fwc = args.tree.resolve(), args.probe_base.resolve(), args.probe_fix.resolve(), args.fwc.resolve()
    for binary, sha in zip((base_probe, fix_probe, fwc), args.sha256):
        if hashlib.sha256(binary.read_bytes()).hexdigest() != sha:
            raise RuntimeError(f'staged {binary.name} differs from the compiled artifact')
    lists = json.loads(args.lists.read_text())
    identity = subprocess.run(['nvidia-smi', '--query-gpu=name,driver_version,memory.total,memory.free,utilization.gpu', '--format=csv'],
                              text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=15)
    (out / 'gpu-identity.txt').write_text(identity.stdout)
    if identity.returncode or 'RTX 3070' not in identity.stdout:
        raise RuntimeError('expected eidolon RTX 3070; inspect gpu-identity.txt')
    rows = [f'CORE-3070 round 3; base probe {args.commit_base} (bisection), fix {args.commit_fix} (rewrite, captures); 2 CPUs.',
            identity.stdout.strip(),
            'Driver disk cache off in every mode. rc -11 = SIGSEGV (crash), 124 = timed out (no crash), 0 = compiled, 1 = error.',
            'label | source entry | module | rc | seconds | result']
    summary = out / 'summary.txt'
    trials = out / 'trials.jsonl'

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
    count = [0]

    def probe_mode(label, probe, source, entry, how, timeout, note=''):
        if left() < 30:
            rows.append(f'{label} | {source} {entry} | {how[:60]} | SKIPPED: package deadline')
            write()
            return None
        count[0] += 1
        dest = out / 'modes' / f'{count[0]:03d}-{label}'
        if dest.exists():
            shutil.rmtree(dest)
        dest.mkdir(parents=True)
        env = dict(base, __GL_SHADER_DISK_CACHE_PATH=str(dest / 'nv-cache'), CUBARIUM_PIPELINE_CACHE='')
        (dest / 'nv-cache').mkdir()
        rc, secs = run_child(bounded + [str(probe), source, entry, how, SPEC], tree, env, dest, min(timeout, left()))
        log = (dest / 'run.log').read_text(errors='replace')
        found = re.findall(r'compiled \S+ in \d+ ms|left as WGSL.*', log)
        tail = '; '.join(found)[:200] or (log.strip().splitlines()[-1][:200] if log.strip() and rc not in (0, -11) else '-')
        shown = how if len(how) <= 60 else f'{how[:40]}... ({how.count(",") + 1} kept)'
        rows.append(f'{label} | {source} {entry} | {shown} | {rc} | {secs:.0f} | {note}{tail}')
        write()
        with trials.open('a') as f:
            f.write(json.dumps(dict(label=label, source=source, entry=entry, how=how, rc=rc, seconds=round(secs, 1))) + '\n')
        shutil.rmtree(dest / 'nv-cache', ignore_errors=True)
        return rc

    def keep_arg(keep):
        return 'inline:' + (','.join(sorted(keep)) if keep else 'all')

    # 1. Bisection on refine (base WGSL).
    rows.append('-- 1. bisection: refine (base WGSL) inlined but for a keep list; ddmin to the smallest crashing keep list')
    bisect_start = time.monotonic()
    bisect_left = lambda: BISECT_BUDGET_S - (time.monotonic() - bisect_start)
    reached = lists['core:refine']['reached']
    suspects = lists['core:refine']['suspects']
    cache = {}

    def refine_crashes(keep, label=None):
        key = frozenset(keep)
        if key not in cache:
            if bisect_left() < 0:
                rows.append(f'bisection budget spent; {sorted(keep)} untried (no crash assumed)')
                write()
                cache[key] = None
                return False
            rc = probe_mode(label or f'refine-keep{len(keep)}', base_probe, 'core', 'refine', keep_arg(keep), BISECT_TIMEOUT,
                            note=f'keep {sorted(keep)}: ' if len(keep) <= 12 else '')
            cache[key] = rc
        return crashed(cache[key])

    inline_all = refine_crashes([], 'refine-inline-all')
    keep_reached = refine_crashes(reached, 'refine-keep-all-reached')
    keep_suspects = refine_crashes(suspects, 'refine-keep-suspects')
    keep_first = refine_crashes(['rcFirst'], 'refine-keep-rcFirst')
    start_set = ['rcFirst'] if keep_first else suspects if keep_suspects else reached if keep_reached else None
    minimal = None
    if inline_all:
        rows.append('refine crashes inlined as well: the keep list does not decide it; bisection stopped')
    elif start_set is None:
        rows.append('no keep list crashed (not even every reached function kept): specialisation alone avoids the crash')
    else:
        minimal = ddmin(list(start_set), refine_crashes) if len(start_set) > 1 else list(start_set)
        rows.append(f'MINIMAL crashing keep list for refine: {sorted(minimal)} '
                    f'({sum(1 for v in cache.values() if v is not None)} refine variants tried)')
        write()
        rest = [n for n in reached if n not in minimal]
        rc = probe_mode('refine-keep-all-but-minimal', base_probe, 'core', 'refine', keep_arg(rest), BISECT_TIMEOUT,
                        note=f'everything a call but {sorted(minimal)} (inlined): ')
        rows.append(f'inlining only {sorted(minimal)} {"AVOIDS" if rc == 0 else "does not avoid"} the crash on refine (rc {rc})')
        # Confirm on one water entry.
        water = lists['water:waterScreen']['reached']
        if all(n in water for n in minimal):
            probe_mode('waterScreen-keep-minimal', base_probe, 'water', 'waterScreen', keep_arg(minimal), BISECT_TIMEOUT,
                       note=f'keep {sorted(minimal)}: ')
            probe_mode('waterScreen-keep-all-but-minimal', base_probe, 'water', 'waterScreen',
                       keep_arg([n for n in water if n not in minimal]), BISECT_TIMEOUT,
                       note=f'everything a call but {sorted(minimal)}: ')
        else:
            rows.append(f'waterScreen does not reach all of {sorted(minimal)}: water confirmation skipped')
    write()

    # 2. The rewrite: the six crashing entries from the FIXED WGSL, not inlined.
    rows.append(f'-- 2. rewrite ({args.commit_fix}: Hit.found a u32): the six crashing entries from their WGSL')
    fixed = {}
    for source, entry in CRASHED:
        fixed[(source, entry)] = probe_mode(f'fix-wgsl-{source}-{entry}', fix_probe, source, entry, 'wgsl', FIX_TIMEOUT)
    all_fixed = all(rc == 0 for rc in fixed.values())
    rows.append(f'rewrite: every crashing entry compiles from its WGSL: {"YES" if all_fixed else "no"}')
    write()

    def fwc_mode(label, config, save_dir, size, overrides, timeout=FWC_TIMEOUT):
        if left() < 90:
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
        rows.append(f'{label}: rc {rc}, {secs:.0f} s, {len(lines)} time rows' + ''.join(f'\n  {l}' for l in lines))
        write()
        shutil.rmtree(dest / 'nv-cache', ignore_errors=True)
        shutil.rmtree(dest / 'app-cache', ignore_errors=True)
        return rc

    # 3. The three original captures with the fixed binary (WGSL modules, today's default).
    if all_fixed:
        rows.append('-- 3. the three original render-core captures, fixed binary, WGSL modules (default)')
        for label, size, config, save, overrides in CAPTURES:
            save_dir = out / 'wide-world' if save == 'wide-world' else tree / 'inputs' / save
            fwc_mode(label, tree / config, save_dir, size, overrides)
        shutil.rmtree(out / 'wide-world', ignore_errors=True)
    else:
        rows.append('captures skipped: not every crashing entry compiles from the rewritten WGSL')
    rows.append(f'DONE in {(time.monotonic() - begun) / 60:.1f} min')
    write()
    (out / 'DONE').write_text('core-3070 round 3 done\n')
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
