#!/usr/bin/env python3
"""CORE-3070 round 4: test the shared pattern behind eidolon's RTX 3070 compiler crash, map the
trigger functions, then the rewrite and the three original captures.

Run only through labd. Static reading (`core_callgraph --stores`, spec 111011000001): the only
called functions storing a private global inside a loop are rcFirst (RC_STEPS, RC_SEEN),
rcWaterWalk (RC_WSTEPS, RC_DEPTH) and mwShade (RC_SEEN), all reached only by the six entries
that crash (refine, primary, shade/water waterShade, waterExtra, waterScreen). Round 3: keeping
rcFirst alone a call crashes refine but not waterScreen; keeping all but rcFirst crashes both.

One adaptive job, every compile in its own child (core_compile_probe, no world), driver disk
cache off. Base sources and the compile-only transforms are files (`CUBARIUM_PROBE_SOURCES`,
`core_3070_crash_4_sources.py`); the rewrite is the probe's built-in source.
1. refine from WGSL: x1 (every in-loop private store of the three deleted), the REWRITE (the
   stores moved out of the loops, `mwShade` folded into its entry), x3a (only RC_STEPS, a
   write-only private there), x3b (only RC_SEEN), x4 (rcFirst without `continue`), x5 (rcFirst
   with one exit).
2. the rewrite: the other five crashing entries from its WGSL; x1 on any the rewrite crashes.
3. triggers on the base WGSL, inlined but for a keep list: refine, each crash-only suspect kept
   alone, then a hitting set (keep everything but the triggers found; ddmin what still crashes
   to a 1-minimal set, add it, repeat); waterScreen, its static suspects kept alone, then
   everything but those that crashed and rcFirst.
4. if the rewrite compiles all six: the three original render-core captures with its binary.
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

SPEC = '111011000001'  # rounds 1-3: LIT SHADOWS REFLECTIONS . GLOW AO . . . . . PLANT_LIGHT
CRASHED = [('core', 'refine'), ('core', 'primary'), ('shade', 'waterShade'),
           ('water', 'waterShade'), ('water', 'waterExtra'), ('water', 'waterScreen')]
TRANSFORMS = [('x1', 'in-loop private stores of rcFirst, rcWaterWalk, mwShade deleted'),
              ('rewrite', 'REWRITE: stores after the loops, mwShade in its entry'),
              ('x3a', 'rcFirst RC_STEPS store deleted (write-only there)'),
              ('x3b', 'rcFirst RC_SEEN store deleted'),
              ('x4', 'rcFirst without continue, stores kept'),
              ('x5', 'rcFirst with one exit (return -> break), stores kept')]
# Refine's crash-only suspects (round 3) but rcFirst, the ones with loops or private stores first.
REFINE_SINGLES = ['rcProbeAt', 'rcShade', 'rcProbeFrom', 'rcGlyphOpaque', 'rcKey', 'rcPassed', 'drawnCell',
                  'rcNormal', 'rcEye']
WATER_SINGLES = ['rcWaterWalk', 'rcReflectHit', 'mwsShade', 'mwsMarch', 'rcColumnSurface', 'mwLifeDepth',
                 'mwsRipple', 'rcLitTerms']
CAPTURES = [
    ('capture-wide-core-2560x720', '2560x720', 'config/desktop/terrarium-wide.toml', 'wide-world', {'FWC_WIDE_MODE': 'core'}),
    ('capture-water-1920x1080', '1920x1080', 'inputs/fw-config.toml', 'free-water-world', {'FWC_WATERS': 'weather-calm'}),
    ('capture-water-2560x1440', '2560x1440', 'inputs/fw-config.toml', 'free-water-world', {'FWC_WATERS': 'weather-calm'}),
]
PROBE_TIMEOUT = 150
FWC_TIMEOUT = 300
CAPTURE_RESERVE_S = 15 * 60
TRIGGER_BUDGET_S = 20 * 60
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
    parser.add_argument('--probe', type=Path, required=True)
    parser.add_argument('--fwc', type=Path, required=True)
    parser.add_argument('--sources', type=Path, required=True, help='base/ and one folder per transform')
    parser.add_argument('--lists', type=Path, required=True)
    parser.add_argument('--tree', type=Path, required=True)
    parser.add_argument('--out', type=Path, required=True)
    parser.add_argument('--commit', required=True)
    parser.add_argument('--sha256', nargs=2, required=True, metavar=('PROBE', 'FWC'))
    args = parser.parse_args()
    begun = time.monotonic()
    left = lambda: DEADLINE_S - (time.monotonic() - begun)
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    tree, probe, fwc, sources = args.tree.resolve(), args.probe.resolve(), args.fwc.resolve(), args.sources.resolve()
    for binary, sha in zip((probe, fwc), args.sha256):
        if hashlib.sha256(binary.read_bytes()).hexdigest() != sha:
            raise RuntimeError(f'staged {binary.name} differs from the compiled artifact')
    lists = json.loads(args.lists.read_text())
    identity = subprocess.run(['nvidia-smi', '--query-gpu=name,driver_version,memory.total,memory.free,utilization.gpu', '--format=csv'],
                              text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=15)
    (out / 'gpu-identity.txt').write_text(identity.stdout)
    if identity.returncode or 'RTX 3070' not in identity.stdout:
        raise RuntimeError('expected eidolon RTX 3070; inspect gpu-identity.txt')
    rows = [f'CORE-3070 round 4; binaries {args.commit} (built-in source = the rewrite; base and transforms as files); 2 CPUs.',
            identity.stdout.strip(),
            'Driver disk cache off in every mode. rc -11 = SIGSEGV (crash), 124 = timed out (no crash), 0 = compiled, 1 = error.',
            'label | source entry | sources | module | rc | seconds | result']
    summary = out / 'summary.txt'
    trials = out / 'trials.jsonl'

    def write():
        summary.write_text('\n'.join(rows) + '\n')

    write()
    base = dict(os.environ, CUBARIUM_THREADS='2', FWC_THREADS='2', RAYON_NUM_THREADS='2',
                FWC_TIMING_ONLY='1', FWC_FOUND_TICKS='16', FWC_SEED='5', __GL_SHADER_DISK_CACHE='0')
    for key in list(base):
        if key.startswith(('FWC_', 'TLAS_CAPTURE', 'CUBARIUM_PIPELINE_CACHE', 'CUBARIUM_SERIAL', 'CUBARIUM_CORE_MODULES',
                           'CUBARIUM_SHADER_INLINE', 'CUBARIUM_PROBE_SOURCES')) \
                and key not in {'FWC_THREADS', 'FWC_TIMING_ONLY', 'FWC_FOUND_TICKS', 'FWC_SEED'}:
            del base[key]
    # One instance at a time, placed by run-study on one L3 and bound to two of its CPUs.
    bounded = ['python3', str(tree / 'scripts/run-study.py'), '--slot', '0', '--',
               'python3', str(Path(__file__).resolve()), '--bounded-exec']
    count = [0]

    def probe_mode(label, variant, source, entry, how, timeout=PROBE_TIMEOUT, note='', reserve=30):
        """Compile `entry` of `source` from the sources of `variant` ('rewrite': built in)."""
        if left() < reserve:
            rows.append(f'{label} | {source} {entry} | {variant} | {how[:60]} | SKIPPED: package deadline')
            write()
            return None
        count[0] += 1
        dest = out / 'modes' / f'{count[0]:03d}-{label}'
        if dest.exists():
            shutil.rmtree(dest)
        dest.mkdir(parents=True)
        env = dict(base, __GL_SHADER_DISK_CACHE_PATH=str(dest / 'nv-cache'), CUBARIUM_PIPELINE_CACHE='')
        if variant != 'rewrite':
            env['CUBARIUM_PROBE_SOURCES'] = str(sources / variant)
        (dest / 'nv-cache').mkdir()
        rc, secs = run_child(bounded + [str(probe), source, entry, how, SPEC], tree, env, dest, min(timeout, left()))
        log = (dest / 'run.log').read_text(errors='replace')
        found = re.findall(r'compiled \S+ in \d+ ms|left as WGSL.*', log)
        tail = '; '.join(found)[:200] or (log.strip().splitlines()[-1][:200] if log.strip() and rc not in (0, -11) else '-')
        shown = how if len(how) <= 60 else f'{how[:40]}... ({how.count(",") + 1} kept)'
        rows.append(f'{label} | {source} {entry} | {variant} | {shown} | {rc} | {secs:.0f} | {note}{tail}')
        write()
        with trials.open('a') as f:
            f.write(json.dumps(dict(label=label, variant=variant, source=source, entry=entry, how=how, rc=rc,
                                    seconds=round(secs, 1))) + '\n')
        shutil.rmtree(dest / 'nv-cache', ignore_errors=True)
        return rc

    def verdict(rc):
        return 'COMPILES' if rc in (0, 124) else 'crashes' if crashed(rc) else f'rc {rc}'

    # 1. refine from WGSL under each transform and the rewrite.
    rows.append('-- 1. refine from WGSL: the transforms (compile only) and the rewrite')
    refine = {}
    for variant, what in TRANSFORMS:
        refine[variant] = probe_mode(f'refine-{variant}', variant, 'core', 'refine', 'wgsl', note=f'{what}: ')
    rows.append('refine: ' + '; '.join(f'{v} {verdict(rc)}' for v, rc in refine.items()))
    write()

    # 2. the rewrite on the other five; x1 where it crashes.
    rows.append('-- 2. the rewrite: the other five crashing entries from its WGSL (x1 where the rewrite crashes)')
    fixed = {('core', 'refine'): refine['rewrite']}
    for source, entry in CRASHED[1:]:
        fixed[(source, entry)] = probe_mode(f'rewrite-{source}-{entry}', 'rewrite', source, entry, 'wgsl')
    all_fixed = all(rc == 0 for rc in fixed.values())
    rows.append(f'rewrite: every crashing entry compiles from its WGSL: {"YES" if all_fixed else "no"} '
                f'({", ".join(f"{s} {e} {verdict(rc)}" for (s, e), rc in fixed.items())})')
    write()
    for (source, entry), rc in fixed.items():
        if rc != 0 and (source, entry) != ('core', 'refine'):
            probe_mode(f'x1-{source}-{entry}', 'x1', source, entry, 'wgsl', note='rewrite failed here; x1: ')
    write()

    # 3. triggers on the base WGSL (inline keep lists).
    reserve = CAPTURE_RESERVE_S if all_fixed else 60
    budget = max(0.0, min(TRIGGER_BUDGET_S, left() - reserve))
    trig_start = time.monotonic()
    rows.append(f'-- 3. triggers: base WGSL inlined but for a keep list ({budget / 60:.0f} min budget)')
    write()

    def keep_arg(keep):
        return 'inline:' + (','.join(sorted(keep)) if keep else 'all')

    def search(source, entry, share):
        """keep-list crash test for one entry, cached, within `share` of the trigger budget."""
        cache = {}
        own_start = time.monotonic()

        def crashes(keep, label=None):
            key = frozenset(keep)
            if key not in cache:
                spent = time.monotonic() - own_start
                if spent > share or time.monotonic() - trig_start > budget:
                    rows.append(f'{entry}: trigger budget spent; keep {sorted(keep)[:12]} untried (no crash assumed)')
                    write()
                    cache[key] = None
                    return False
                cache[key] = probe_mode(label or f'{entry}-keep{len(keep)}', 'base', source, entry, keep_arg(keep),
                                        note=f'keep {sorted(keep)}: ' if len(keep) <= 12 else '')
            return crashed(cache[key])
        crashes.cache = cache
        return crashes

    # refine: singles, then the hitting set.
    refine_crashes = search('core', 'refine', 0.6 * budget)
    reached = lists['core:refine']['reached']
    triggers = ['rcFirst']  # round 3
    for name in REFINE_SINGLES:
        if name in reached and refine_crashes([name], f'refine-keep-{name}'):
            triggers.append(name)
    rows.append(f'refine single triggers (keep T alone crashes): {triggers}')
    write()
    inlined = list(triggers)
    sets = []
    for _ in range(6):
        rest = [n for n in reached if n not in inlined]
        if not refine_crashes(rest, f'refine-keep-all-but-{len(inlined)}'):
            rc = refine_crashes.cache.get(frozenset(rest))
            rows.append(f'refine: inlining {sorted(inlined)}, everything else a call: '
                        f'{"untried (budget spent)" if rc is None else verdict(rc)}')
            break
        m = ddmin(rest, refine_crashes)
        sets.append(sorted(m))
        rows.append(f'refine: with {sorted(inlined)} inlined, 1-minimal crashing keep list {sorted(m)}')
        write()
        inlined += m
    rows.append(f'refine crashing keep sets: {[["rcFirst"]] + [[t] for t in triggers[1:]] + sets}')
    write()

    # waterScreen: singles, then everything but the found ones and rcFirst.
    water_crashes = search('water', 'waterScreen', budget)
    wreached = lists['water:waterScreen']['reached']
    wtrig = []
    for name in WATER_SINGLES:
        if name in wreached and water_crashes([name], f'waterScreen-keep-{name}'):
            wtrig.append(name)
    rows.append(f'waterScreen single triggers: {wtrig} (rcFirst alone compiles there, round 3)')
    if wtrig:
        rest = [n for n in wreached if n not in wtrig + ['rcFirst']]
        water_crashes(rest, 'waterScreen-keep-all-but-triggers')
        rc = water_crashes.cache.get(frozenset(rest))
        rows.append(f'waterScreen: inlining {sorted(wtrig + ["rcFirst"])}, everything else a call: '
                    f'{"untried (budget spent)" if rc is None else verdict(rc)}')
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

    # 4. The three original captures with the rewrite's binary (WGSL modules, today's default).
    if all_fixed:
        rows.append('-- 4. the three original render-core captures, rewrite binary, WGSL modules (default)')
        for label, size, config, save, overrides in CAPTURES:
            save_dir = out / 'wide-world' if save == 'wide-world' else tree / 'inputs' / save
            fwc_mode(label, tree / config, save_dir, size, overrides)
        shutil.rmtree(out / 'wide-world', ignore_errors=True)
    else:
        rows.append('captures skipped: the rewrite does not compile every crashing entry')
    rows.append(f'DONE in {(time.monotonic() - begun) / 60:.1f} min')
    write()
    (out / 'DONE').write_text('core-3070 round 4 done\n')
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
