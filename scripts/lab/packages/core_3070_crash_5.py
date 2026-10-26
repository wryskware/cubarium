#!/usr/bin/env python3
"""CORE-3070 round 5: inline only the trigger functions into their callers, on all six entries
that crash eidolon's RTX 3070 compiler, and grow that set until every entry compiles.

Run only through labd. Round 4 (labd 1026-005216): with exactly rcFirst, rcProbeAt and
rcProbeFrom inlined and every other call left a call, refine compiles; rcWaterWalk is
waterScreen's trigger. `CUBARIUM_CORE_MODULES=inline-only:NAMES` (core_modules.rs) builds that.

One adaptive job, every compile in its own child (core_compile_probe, no world, today's WGSL),
driver disk cache off, the probe's app pipeline cache off.
a. all six entries with inline-only {rcFirst, rcProbeAt, rcProbeFrom, rcWaterWalk}.
b. for each entry still crashing, in turn: first each of its loop-holding functions (crash-only
   ones first, `core_callgraph --json`) added alone to the set; the first whose addition makes
   the entry compile joins the set. If none does: ddmin over the calls the set leaves (keep-list
   mode, `inline:KEEP`, the rest inlined) to a 1-minimal crashing keep list, which joins the set.
   Retry the entry; repeat until every entry compiles or the budget ends. Every trial recorded.
c. if the final set compiles all six (rc 0, re-confirmed when the set grew after an entry
   passed): the app's cold compile of each core part (free_water_capture FWC_CORE_PROBE,
   serial, no caches), then the three original captures (wide core 2560x720, water 1920x1080,
   water 2560x1440) with the set, with times and peak VRAM.
A crash is a signal exit (rc < 0); in the search a timeout (124) counts as no crash, the
confirmations need rc 0.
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
import threading
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
from core_3070_crash_4 import CAPTURES, SPEC, crashed, ddmin, run_child  # noqa: E402

START = ['rcFirst', 'rcProbeAt', 'rcProbeFrom', 'rcWaterWalk']
# Cheapest first: refine/primary compile in ~30-90 s, the water entries in ~1-2 min.
ENTRIES = [('core', 'refine'), ('core', 'primary'), ('water', 'waterScreen'), ('water', 'waterExtra'),
           ('shade', 'waterShade'), ('water', 'waterShade')]
SEARCH_CAP = 150
CONFIRM_CAP = 270
FWC_TIMEOUT = 420
CAPTURE_RESERVE_S = 18 * 60
DEADLINE_S = 50 * 60


def only(names):
    return 'inline-only:' + ','.join(sorted(names))


class VramPeak:
    """Peak `memory.used` (MiB, whole card) while a mode runs, sampled every 2 s."""

    def __init__(self):
        self.peak, self._stop = 0, threading.Event()
        self._thread = threading.Thread(target=self._run, daemon=True)

    def _run(self):
        while not self._stop.is_set():
            try:
                used = subprocess.run(['nvidia-smi', '--query-gpu=memory.used', '--format=csv,noheader,nounits'],
                                      text=True, capture_output=True, timeout=10).stdout.split()
                self.peak = max([self.peak] + [int(u) for u in used if u.isdigit()])
            except (subprocess.SubprocessError, OSError, ValueError):
                pass
            self._stop.wait(2)

    def __enter__(self):
        self._thread.start()
        return self

    def __exit__(self, *_):
        self._stop.set()
        self._thread.join(timeout=15)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--probe', type=Path, required=True)
    parser.add_argument('--fwc', type=Path, required=True)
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
    tree, probe, fwc = args.tree.resolve(), args.probe.resolve(), args.fwc.resolve()
    for binary, sha in zip((probe, fwc), args.sha256):
        if hashlib.sha256(binary.read_bytes()).hexdigest() != sha:
            raise RuntimeError(f'staged {binary.name} differs from the compiled artifact')
    lists = json.loads(args.lists.read_text())
    identity = subprocess.run(['nvidia-smi', '--query-gpu=name,driver_version,memory.total,memory.free,utilization.gpu', '--format=csv'],
                              text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=15)
    (out / 'gpu-identity.txt').write_text(identity.stdout)
    if identity.returncode or 'RTX 3070' not in identity.stdout:
        raise RuntimeError('expected eidolon RTX 3070; inspect gpu-identity.txt')
    rows = [f'CORE-3070 round 5; binaries {args.commit} (today\'s WGSL, CUBARIUM_CORE_MODULES=inline-only:SET); 2 CPUs.',
            identity.stdout.strip(),
            'Driver disk cache off in every mode. rc -11 = SIGSEGV (crash), 124 = timed out, 0 = compiled, 1 = error.',
            'label | source entry | module | rc | seconds | result']
    summary, trials = out / 'summary.txt', out / 'trials.jsonl'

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
    bounded = ['python3', str(tree / 'scripts/run-study.py'), '--slot', '0', '--',
               'python3', str(Path(__file__).resolve()), '--bounded-exec']
    count = [0]

    def probe_mode(label, source, entry, how, timeout=SEARCH_CAP, note='', reserve=30):
        if left() < reserve:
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
        found = re.findall(r'compiled \S+ in \d+ ms|module: .*|left as WGSL.*', log)
        tail = '; '.join(found)[:200] or (log.strip().splitlines()[-1][:200] if log.strip() and rc not in (0, -11) else '-')
        shown = how if len(how) <= 70 else f'{how[:50]}... ({how.count(",") + 1} names)'
        rows.append(f'{label} | {source} {entry} | {shown} | {rc} | {secs:.0f} | {note}{tail}')
        write()
        ms = re.search(r'compiled \S+ in (\d+) ms', log)
        with trials.open('a') as f:
            f.write(json.dumps(dict(label=label, source=source, entry=entry, how=how, rc=rc, seconds=round(secs, 1),
                                    compile_ms=int(ms.group(1)) if ms else None)) + '\n')
        shutil.rmtree(dest / 'nv-cache', ignore_errors=True)
        return rc

    def verdict(rc):
        return 'COMPILES' if rc == 0 else 'no crash (timed out)' if rc == 124 else 'crashes' if crashed(rc) else f'rc {rc}'

    # a. all six with the start set.
    inline = list(START)
    rows.append(f'-- a. all six entries, {only(inline)}')
    status = {}  # entry -> (rc, the set it ran with)
    for source, entry in ENTRIES:
        rc = probe_mode(f'a-{source}-{entry}', source, entry, only(inline), timeout=CONFIRM_CAP)
        status[(source, entry)] = (rc, tuple(sorted(inline)))
    rows.append('a: ' + '; '.join(f'{s} {e} {verdict(rc)}' for (s, e), (rc, _) in status.items()))
    write()

    # b. grow the set until every entry compiles.
    rows.append('-- b. triggers of the entries still crashing')
    write()
    unresolved = []

    def search_budget():
        return left() - CAPTURE_RESERVE_S

    for source, entry in ENTRIES:
        key = f'{source}:{entry}'
        reached = lists[key]['reached']
        suspects, loops = set(lists[key]['suspects']), lists[key]['loops']
        for round_ in range(6):
            rc, ran = status[(source, entry)]
            if crashed(rc) and ran != tuple(sorted(inline)) and search_budget() > 60:
                # The set grew for an earlier entry since this one ran: try it as it is now.
                rc = probe_mode(f'b-{source}-{entry}-now', source, entry, only(inline), timeout=CONFIRM_CAP)
                status[(source, entry)] = (rc, tuple(sorted(inline)))
                rows.append(f'{source} {entry}: {verdict(rc)} with the set as grown for earlier entries')
            if rc == 0:
                break
            if not crashed(rc):
                rows.append(f'{source} {entry}: {verdict(rc) if rc is not None else "not run"}: no search')
                unresolved.append((source, entry))
                break
            if search_budget() < 60:
                rows.append(f'{source} {entry}: search budget spent ({verdict(rc)} with {only(inline)})')
                unresolved.append((source, entry))
                break
            # The entry's own share of what is left, so the entries after it get a turn.
            remaining = [e for e in ENTRIES[ENTRIES.index((source, entry)):] if status[e][0] != 0]
            share = search_budget() / max(1, len(remaining))
            own_start = time.monotonic()
            spent = lambda: time.monotonic() - own_start > share or search_budget() < 30
            # Stage 1: one loop-holding function added to the set (crash-only first).
            singles = [n for n in loops if n in suspects and n not in inline] + \
                      [n for n in loops if n not in suspects and n not in inline]
            added, passed = None, None
            for name in singles:
                if spent():
                    rows.append(f'{source} {entry}: stage 1 share spent before +{name}')
                    break
                trial = inline + [name]
                rc = probe_mode(f'b-{source}-{entry}-plus-{name}', source, entry, only(trial), note=f'+{name}: ')
                if rc in (0, 124):
                    added, passed = [name], rc
                    break
            # Stage 2: ddmin over the calls the set leaves, in keep-list mode.
            if added is None and not spent():
                cache = {}

                def crashes(keep):
                    k = frozenset(keep)
                    if k not in cache:
                        if spent():
                            cache[k] = None
                            rows.append(f'{source} {entry}: ddmin share spent; keep {sorted(keep)[:10]} untried (no crash assumed)')
                            write()
                        else:
                            how = 'inline:' + (','.join(sorted(keep)) if keep else 'all')
                            cache[k] = probe_mode(f'b-{source}-{entry}-keep{len(keep)}', source, entry, how,
                                                  note=f'keep {sorted(keep)}: ' if len(keep) <= 10 else '')
                    return crashed(cache[k])
                rest = [n for n in reached if n not in inline]
                cache[frozenset(rest)] = status[(source, entry)][0]  # inline-only SET == keep the rest
                m = ddmin(rest, crashes)
                if crashes(m) and len(m) < len(rest):
                    added = sorted(m)
                    rows.append(f'{source} {entry}: with {only(inline)}, 1-minimal crashing keep list {added}')
            if added is None:
                rows.append(f'{source} {entry}: no trigger found within its share ({verdict(status[(source, entry)][0])})')
                unresolved.append((source, entry))
                write()
                break
            inline += [n for n in added if n not in inline]
            rows.append(f'{source} {entry}: set grows by {added} -> {only(inline)}')
            # A stage-1 pass with rc 0 already compiled this very set.
            rc = 0 if passed == 0 else probe_mode(f'b-{source}-{entry}-retry', source, entry, only(inline), timeout=CONFIRM_CAP)
            status[(source, entry)] = (rc, tuple(sorted(inline)))
            rows.append(f'{source} {entry}: {verdict(rc)} with the grown set')
            write()
    final = tuple(sorted(inline))
    rows.append(f'final set: {only(final)}')
    write()

    # Re-confirm entries that passed with a smaller set.
    rows.append('-- confirmation: every entry with the final set (rc 0 needed)')
    for (source, entry), (rc, ran) in list(status.items()):
        if rc == 0 and ran == final:
            continue
        if (source, entry) in unresolved:
            continue
        rc = probe_mode(f'confirm-{source}-{entry}', source, entry, only(final), timeout=CONFIRM_CAP, reserve=CONFIRM_CAP)
        status[(source, entry)] = (rc, final)
    all_ok = all(rc == 0 and ran == final for rc, ran in status.values())
    rows.append(f'final set compiles all six: {"YES" if all_ok else "no"} ('
                + ', '.join(f'{s} {e} {verdict(rc)}' for (s, e), (rc, _) in status.items()) + ')')
    write()
    for line in trials.read_text().splitlines() if trials.exists() else []:
        t = json.loads(line)
        if t['how'] == only(final) and t['rc'] == 0:
            rows.append(f'  cold compile {t["source"]} {t["entry"]}: {t["compile_ms"]} ms (probe, no caches)')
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
                   CUBARIUM_CORE_MODULES=only(final))
        env.update(overrides)
        (dest / 'nv-cache').mkdir()
        with VramPeak() as vram:
            rc, secs = run_child(bounded + [str(fwc), str(dest), str(config), str(save_dir), *size.split('x')], tree, env, dest,
                                 min(timeout, left()))
        lines = []
        for name in ('times.txt', 'probe.txt'):
            path = dest / name
            if path.exists():
                shutil.copyfile(path, out / f'{name[:-4]}-{label}.txt')
                lines += [l for l in path.read_text().splitlines() if l.startswith(('time ', 'compiled '))]
        log = (dest / 'run.log').read_text(errors='replace') if (dest / 'run.log').exists() else ''
        modules = re.findall(r'core-modules: .*', log)
        rows.append(f'{label}: rc {rc}, {secs:.0f} s wall, peak VRAM {vram.peak} MiB (card), {len(lines)} rows'
                    + ''.join(f'\n  {l}' for l in lines) + ''.join(f'\n  {m[:160]}' for m in modules[:12]))
        write()
        shutil.rmtree(dest / 'nv-cache', ignore_errors=True)
        shutil.rmtree(dest / 'app-cache', ignore_errors=True)
        return rc

    # c. the app's cold compile per core part, then the three captures, with the final set.
    if all_ok:
        rows.append(f'-- c. app cold compile per core part and the three captures, CUBARIUM_CORE_MODULES={only(final)}')
        fwc_mode('compile-parts-1920x1080', tree / 'inputs/fw-config.toml', tree / 'inputs/free-water-world', '1920x1080',
                 {'FWC_WATERS': 'weather-calm', 'FWC_CORE_PROBE': 'serial:primary,refine,life,mesh,rest',
                  'CUBARIUM_PIPELINE_CACHE': ''})
        for label, size, config, save, overrides in CAPTURES:
            save_dir = out / 'wide-world' if save == 'wide-world' else tree / 'inputs' / save
            fwc_mode(label, tree / config, save_dir, size, overrides)
        shutil.rmtree(out / 'wide-world', ignore_errors=True)
    else:
        rows.append('-- c. skipped: no set compiles all six')
    rows.append(f'DONE in {(time.monotonic() - begun) / 60:.1f} min')
    write()
    (out / 'final-set.txt').write_text(only(final) + ('\n' if all_ok else '\n(not every entry compiles with it)\n'))
    (out / 'DONE').write_text('core-3070 round 5 done\n')
    print('\n'.join(rows), flush=True)
    return 0


if __name__ == '__main__':
    if sys.argv[1:2] == ['--bounded-exec']:
        cpus = sorted(os.sched_getaffinity(0))[:2]
        os.sched_setaffinity(0, cpus)
        print(f'instance CPUs: {cpus}', file=sys.stderr, flush=True)
        os.execv(sys.argv[2], sys.argv[2:])
    raise SystemExit(main())
