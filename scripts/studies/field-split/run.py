#!/usr/bin/env python3
"""FIELD-SPLIT: one grown-save base/tip/base timing and exact census comparison.
The same profile-only instrumentation is applied inside both build snapshots to
report the largest FaunaField tick; authored worktrees are never patched.
"""
import csv
import hashlib
import json
import os
from pathlib import Path
import re
import statistics
import subprocess
import sys
import threading

CHECKPOINT = Path('/home/wrysk/wryskware/cubarium/runs/fauna-grow-3-2026-10-25/torus/seed1/full/main/s1/run/ckpt/m000090')
THREADS = 12
TIMING_MINUTES = 30  # minutes 91..120
WINDOWS = {'all': range(91, 91 + TIMING_MINUTES), 'first_91_100': range(91, 101), 'last_111_120': range(111, 121)}
RULES = ('warm', 'warm_beacons', 'serial', 'apply', 'glider_fruit', 'vine_nest', 'light', 'nectar', 'intent')
FAUNA_KEYS = ('total', 'reflex', 'sense', 'act', 'births', 'windows', 'window_read', 'window_lay', 'observe',
              'light', 'nectar', 'remote', 'field')
PREDICTION = ('FaunaField about 3.5 -> under 1 ms/tick; peak about 35 ms -> a few ms; '
              'fauna_total_ms and tick_ms fall; all census columns except tick_ms identical')
DONE, FAILED = 'FIELD-SPLIT-DONE', 'FIELD-SPLIT-FAILED'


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
               sys.executable, str(repo / 'scripts/studies/field-split/instrument.py')]
    with (out / f'{arm}-build.log').open('w') as log:
        subprocess.run(command, check=True, stdout=log, stderr=subprocess.STDOUT,
                       env=os.environ | {'CARGO_BUILD_JOBS': '2'}, timeout=10800)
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
        elif line.startswith('field-split: '):
            f = kv(line)
            per.setdefault(int(f['min']), {})['fauna_field_max_ms'] = float(f['max_ms'])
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
        s['fauna_field_max_ms'] = max(r['fauna_field_max_ms'] for r in rows)
        s['minutes'] = len(rows)
        result[name] = s
    return result


def timing(repo, out, base, tip):
    out.mkdir(parents=True, exist_ok=True)
    assert int((CHECKPOINT / 'minute').read_text()) == 90, 'expected the minute-90 save'
    commits = {a: rev(repo, c) for a, c in [('base', base), ('tip', tip)]}
    order = ['base1', 'tip', 'base2']
    (out / 'inputs.json').write_text(json.dumps(dict(
        commits=commits, prediction=PREDICTION, checkpoint=str(CHECKPOINT), hashes=hashes(),
        instrumentation_sha256=hashlib.sha256((repo / 'scripts/studies/field-split/instrument.py').read_bytes()).hexdigest(),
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
        assert all(m in per for m in WINDOWS['all']), f'{arm}: incomplete minute windows'
        per = {m: per[m] for m in WINDOWS['all']}
        assert all('fauna_field_ms' in w and 'fauna_field_max_ms' in w for w in per.values()), f'{arm}: missing field timing'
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
    def exact_row(row):
        return {k: v for k, v in row.items() if k != 'tick_ms'}
    counts = {a: len(r) for a, r in rows.items()}
    assert len(set(counts.values())) == 1 and counts['tip'] > 0, f'census row counts: {counts}'
    assert all(list(rows[a][0]) == list(rows['base1'][0]) for a in order), 'census schemas differ'
    n = counts['tip']
    first_differs = next((k for k in range(n) if exact_row(rows['tip'][k]) != exact_row(rows['base1'][k])), None)
    census = dict(row_counts=counts, ignored_columns=['tick_ms'],
                  tip_identical_to_base1_rows=first_differs is None, first_differing_row=first_differs,
                  base_identical_rows=all(exact_row(rows['base2'][k]) == exact_row(rows['base1'][k]) for k in range(n)))
    (out / 'census-comparison.json').write_text(json.dumps(census, indent=2) + '\n')
    assert census['tip_identical_to_base1_rows'] and census['base_identical_rows'], 'census differs; see census-comparison.json'
    (out / DONE).write_text(f'{TIMING_MINUTES} sim-minutes per arm ({", ".join(order)}) from seed 1 minute 90 at '
        f'{THREADS} threads. Read comparison.json (fauna_field_ms, fauna_field_max_ms, fauna_total_ms, tick_ms per window), census-comparison.json and seed1/*/err.log.\n')


if __name__ == '__main__':
    mode, repo, out, *commits = sys.argv[1:]
    try:
        if mode == 'timing':
            timing(Path(repo), Path(out), *commits)
        else:
            raise SystemExit(f'unknown mode {mode}')
    except Exception as error:
        Path(out).mkdir(parents=True, exist_ok=True)
        (Path(out) / FAILED).write_text(f'{type(error).__name__}: {error}\n')
        raise
