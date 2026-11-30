#!/usr/bin/env python3
"""FAUNA-MAPS-2 (stage 2, PLANT-CLOCK, of design/fauna-shared-maps-plan-2026-10-31.md): the
oracle and the timing of the occupancy grid and the beacons on the plant clock (the plant
layer's change list), the bucketed flower fan and the frozen nectar smell's stage lures, from
the grown 512² torus (fauna-grow-3 seed 1, minute 90). Stage 1's pattern
(scripts/studies/fauna-maps-1/run.py).

Usage:
  run.py oracle REPO OUT TIP
      Builds TIP's voxel_census in labd's build slots (the cubarium package builds with the
      profile feature, so the oracle and the per-minute lines exist), runs ORACLE_MINUTES
      sim-minutes with CUB_ORACLE=1 on one run-study slot, and writes oracle.json: the last
      `oracle:` line's checks and differences per row. Expected: 0 differences in grid_patch,
      beacons_patch, bloom_hit and nectar_lures (and every older row).
  run.py timing REPO OUT BASE TIP
      Builds the two voxel_census binaries, then runs base1, tip, base2 in sequence,
      TIMING_MINUTES sim-minutes each at THREADS threads on one run-study slot, and writes
      comparison.json (window_read, warm, warm_beacons, windows, light, nectar, observe, reflex,
      fauna, tick per window) and census-comparison.json.
Markers go to OUT (labd's `out`/run/): FM2-DONE or FM2-FAILED.
"""
import csv
import hashlib
import json
import math
import os
from pathlib import Path
import re
import statistics
import subprocess
import sys
import threading

CHECKPOINT = Path('/home/wrysk/wryskware/cubarium/runs/fauna-grow-3-2026-10-25/torus/seed1/full/main/s1/run/ckpt/m000090')
THREADS = 10
ORACLE_MINUTES = 5
TIMING_MINUTES = 30  # minutes 91..120
WINDOWS = {'all': range(91, 91 + TIMING_MINUTES), 'first_91_100': range(91, 101), 'last_111_120': range(111, 121)}
RULES = ('warm', 'warm_beacons', 'serial', 'apply', 'glider_fruit', 'vine_nest', 'light', 'nectar', 'intent')
FAUNA_KEYS = ('total', 'reflex', 'sense', 'act', 'births', 'windows', 'window_read', 'window_lay', 'observe',
              'light', 'nectar', 'remote')
PREDICTION = ('window_read 4.6 -> 0.3-0.6 ms; warm_beacons 2.9 -> 0.4-1.4 ms; 4.5-6.5 ms wall a tick '
              'less in total (tip vs base); census rows identical to base (M2 is exact)')
DONE, FAILED = 'FM2-DONE', 'FM2-FAILED'


def hashes():
    return {p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in sorted(CHECKPOINT.iterdir()) if p.is_file()}


def rev(repo, commit):
    return subprocess.check_output(['git', '-C', str(repo), 'rev-parse', commit], text=True).strip()


def build(repo, out, arm, commit):
    command = [sys.executable, str(repo / 'scripts/lab/labkit/snaprun.py'),
               '--repo', str(repo), '--commit', commit, '--slots', '/build/labd/slots',
               '--slot-count', '4', '--seed', str(repo / 'target'),
               '--out', str(out / 'bin' / arm),
               '--artifact', 'voxel_census=release/examples/voxel_census', '--',
               'cargo', 'build', '--release', '-p', 'cubarium', '--example', 'voxel_census', '-j', '4']
    with (out / f'{arm}-build.log').open('w') as log:
        subprocess.run(command, check=True, stdout=log, stderr=subprocess.STDOUT,
                       env=os.environ | {'CARGO_BUILD_JOBS': '4'}, timeout=10800)
    binary = out / 'bin' / arm / 'artifact' / 'voxel_census'
    if not binary.is_file() or not os.access(binary, os.X_OK):
        raise RuntimeError(f'{arm}: built binary missing: {binary}; see {out / (arm + "-build.log")}')
    print(f'{arm}: {binary}', flush=True)
    return binary


def kv(line):
    return dict(re.findall(r'([a-z_]+)=([^\s]+)', line))


def run(repo, folder, binary, minutes, env=None):
    """One run on run-study slot 0 from the save; stderr to err.log, the census to census.csv."""
    folder.mkdir(parents=True, exist_ok=True)
    command = [sys.executable, str(repo / 'scripts/run-study.py'), '--slot', '0', '--',
               str(binary), repr(minutes / 60), f'load={CHECKPOINT}', f'threads={THREADS}']
    (folder / 'command.json').write_text(json.dumps(dict(argv=command, env=env or {})) + '\n')
    affinity, failures = [], []
    with (folder / 'census.csv').open('w') as census, (folder / 'err.log').open('w') as err:
        proc = subprocess.Popen(command, stdout=census, stderr=subprocess.PIPE, text=True, env=os.environ | (env or {}))

        def record():
            for line in proc.stderr:
                err.write(line)
                err.flush()
                if line.startswith('fauna:') and not affinity:
                    allowed = os.sched_getaffinity(proc.pid)
                    threads = {p.name: sorted(os.sched_getaffinity(int(p.name)))
                               for p in Path(f'/proc/{proc.pid}/task').iterdir() if p.exists()}
                    affinity.append(threads)
                    if len(allowed) < THREADS or any(not set(c) <= allowed for c in threads.values()):
                        failures.append('thread affinity escaped its L3 group or pool exceeds group')
                        proc.kill()

        reader = threading.Thread(target=record)
        reader.start()
        try:
            rc = proc.wait(timeout=4 * 3600)
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait()
            reader.join()
        assert rc == 0 and not failures, f'{folder.name}: rc={rc} {failures}'
    (folder / 'affinity.json').write_text(json.dumps(affinity) + '\n')
    return (folder / 'err.log').read_text().splitlines()


def oracle(repo, out, tip):
    out.mkdir(parents=True, exist_ok=True)
    assert int((CHECKPOINT / 'minute').read_text()) == 90, 'expected the minute-90 save'
    commit = rev(repo, tip)
    (out / 'inputs.json').write_text(json.dumps(dict(commit=commit, checkpoint=str(CHECKPOINT), hashes=hashes(),
        threads=THREADS, minutes=ORACLE_MINUTES, env={'CUB_ORACLE': '1'})) + '\n')
    binary = build(repo, out, 'tip', commit)
    lines = run(repo, out / 'seed1' / 'oracle', binary, ORACLE_MINUTES, env={'CUB_ORACLE': '1'})
    last = [l for l in lines if l.startswith('oracle: ')]
    assert last, 'no oracle: line (profile off, or CUB_ORACLE not read?)'
    rows = {}
    for name, value in re.findall(r'([a-z_]+)=(\d+/\d+)', last[-1]):
        n, d = value.split('/')
        rows[name] = dict(checks=int(n), differences=int(d))
    clock = {k: v for k, v in rows.items() if k in ('grid_patch', 'beacons_patch', 'bloom_hit', 'nectar_lures')}
    assert len(clock) == 4, f'missing M2 oracle rows: {sorted(clock)}'
    patched = [l for l in lines if 'LiveGrid(' in l or 'beacons:' in l]
    verdict = dict(rows=rows, clock=clock, line=last[-1],
                   clock_differences=sum(v['differences'] for v in clock.values()),
                   clock_checks=sum(v['checks'] for v in clock.values()),
                   all_differences=sum(v['differences'] for v in rows.values()),
                   unchecked=[k for k, v in clock.items() if v['checks'] == 0], extra=patched[-4:])
    (out / 'oracle.json').write_text(json.dumps(verdict, indent=2) + '\n')
    (out / DONE).write_text(f'{ORACLE_MINUTES} sim-minutes from seed 1 minute 90 with CUB_ORACLE=1. '
        f"M2 checks {verdict['clock_checks']}, differences {verdict['clock_differences']} "
        f"(rows with no check: {verdict['unchecked']}; all rows: {verdict['all_differences']}). "
        'Read oracle.json and seed1/oracle/err.log.\n')


def windows_of(lines):
    """Per minute: the rules' ms and runs, the fauna stage's parts, the tick."""
    per = {}
    for line in lines:
        if line.startswith('fauna-rules: '):
            f = kv(line)
            m = int(f['min'])
            for rule in RULES:
                if rule in f:
                    ms, runs, took = (float(x) for x in f[rule].split('/'))
                    per.setdefault(m, {})[f'{rule}_ms'] = ms
                    per[m][f'{rule}_runs'] = runs
        elif line.startswith('fauna: '):
            f = kv(line)
            m = int(f['min'])
            for key in FAUNA_KEYS:
                if key in f:
                    per.setdefault(m, {})[f'fauna_{key}_ms'] = float(f[key])
        elif line.startswith('phases: '):
            f = kv(line)
            per.setdefault(int(f['min']), {})['tick_ms'] = float(f['tick_ms'])
            if 'water' in f:
                per[int(f['min'])]['water_ms'] = float(f['water'])
    return per


def summarise(per):
    result = {}
    for name, minutes in WINDOWS.items():
        rows = [per[m] for m in minutes if m in per]
        if not rows:
            continue
        keys = set.intersection(*(set(r) for r in rows))
        s = {k: statistics.mean(r[k] for r in rows) for k in sorted(keys)}
        for rule in RULES:
            if s.get(f'{rule}_runs', 0) > 0:
                s[f'{rule}_us_per_run'] = 1000.0 * s[f'{rule}_ms'] / s[f'{rule}_runs']
        s['minutes'] = len(rows)
        result[name] = s
    return result


def stocks(rows_by_arm, at, arms):
    out = {}
    for key in rows_by_arm[arms[0]][0]:
        try:
            vals = {a: float(rows_by_arm[a][at][key]) for a in arms}
        except (ValueError, TypeError, KeyError, IndexError):
            continue
        if all(math.isfinite(v) for v in vals.values()):
            b1, b2 = vals['base1'], vals['base2']
            entry = dict(vals, base_spread=abs(b1 - b2))
            entry['tip_minus_base_mean'] = vals['tip'] - (b1 + b2) / 2
            entry['tip_outside_base'] = not (min(b1, b2) <= vals['tip'] <= max(b1, b2))
            out[key] = entry
    return out


def timing(repo, out, base, tip):
    out.mkdir(parents=True, exist_ok=True)
    assert int((CHECKPOINT / 'minute').read_text()) == 90, 'expected the minute-90 save'
    commits = {a: rev(repo, c) for a, c in [('base', base), ('tip', tip)]}
    order = ['base1', 'tip', 'base2']
    (out / 'inputs.json').write_text(json.dumps(dict(
        commits=commits, prediction=PREDICTION, checkpoint=str(CHECKPOINT), hashes=hashes(),
        order=order, threads=THREADS, slot=0, minutes=TIMING_MINUTES), indent=2) + '\n')
    binaries = {arm: build(repo, out, arm, c) for arm, c in commits.items()}
    assert json.loads((out / 'inputs.json').read_text())['hashes'] == hashes(), 'checkpoint changed'
    (out / 'host.json').write_text(json.dumps(dict(host=os.uname().nodename,
        cpus=sorted(os.sched_getaffinity(0)), load=os.getloadavg())) + '\n')
    results, rows = {}, {}
    for arm in order:
        folder = out / 'seed1' / arm
        lines = run(repo, folder, binaries[arm.rstrip('12') if arm.startswith('base') else arm], TIMING_MINUTES)
        per = windows_of(lines)
        assert len(per) >= TIMING_MINUTES - 1, f'{arm}: only {len(per)} minute windows'
        assert any('warm_ms' in w for w in per.values()), f'{arm}: no fauna-rules lines (profile off?)'
        rows[arm] = list(csv.DictReader((folder / 'census.csv').open()))
        results[arm] = dict(windows=summarise(per), per_minute={str(m): per[m] for m in sorted(per)})
        (out / 'measurements.json').write_text(json.dumps(results, indent=2) + '\n')
    comparison = {}
    for window in WINDOWS:
        comparison[window] = {}
        for key in results['tip']['windows'].get(window, {}):
            try:
                vals = {a: results[a]['windows'][window][key] for a in order}
            except KeyError:
                continue
            base_mean = (vals['base1'] + vals['base2']) / 2
            comparison[window][key] = dict(vals, base_spread=abs(vals['base1'] - vals['base2']),
                                           tip_minus_base_mean=vals['tip'] - base_mean)
    (out / 'comparison.json').write_text(json.dumps(comparison, indent=2) + '\n')
    n = min(len(r) for r in rows.values())
    first_differs = next((k for k in range(n) if rows['tip'][k] != rows['base1'][k]), None)
    census = dict(last=stocks(rows, n - 1, order), mid=stocks(rows, n // 2, order),
                  tip_identical_to_base1_rows=first_differs is None, first_differing_row=first_differs,
                  base_identical_rows=all(rows['base2'][k] == rows['base1'][k] for k in range(n)))
    census['outside_base_last'] = sorted(k for k, v in census['last'].items() if v['tip_outside_base'])
    (out / 'census-comparison.json').write_text(json.dumps(census, indent=2) + '\n')
    (out / DONE).write_text(f'{TIMING_MINUTES} sim-minutes per arm ({", ".join(order)}) from seed 1 minute 90 at '
        f'{THREADS} threads. Read comparison.json (fauna_window_read_ms, warm_beacons_ms, warm_ms, '
        'fauna_windows_ms, fauna_total_ms, tick_ms per window), census-comparison.json and seed1/*/err.log.\n')


if __name__ == '__main__':
    mode, repo, out, *commits = sys.argv[1:]
    try:
        if mode == 'oracle':
            oracle(Path(repo), Path(out), *commits)
        elif mode == 'timing':
            timing(Path(repo), Path(out), *commits)
        else:
            raise SystemExit(f'unknown mode {mode}')
    except Exception as error:
        Path(out).mkdir(parents=True, exist_ok=True)
        (Path(out) / FAILED).write_text(f'{type(error).__name__}: {error}\n')
        raise
