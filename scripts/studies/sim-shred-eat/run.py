#!/usr/bin/env python3
"""SHRED-EAT base/tip/base timing of the litter-shredder meal from the grown 512² torus.

Usage: run.py all|prepare|measure REPO OUT BASE TIP
One labd command job: builds both voxel_census binaries in labd's build slots (the cubarium
package always builds with the profile feature, so `fauna-act:` lines print), then runs
base, tip, base in sequence from seed 1's minute-90 save on one run-study slot, MINUTES
sim-minutes each. Writes comparison.json (eat, act, serial wall, tick per window) and
census-comparison.json (every numeric census column at the last minute and at mid-run).
Markers go to OUT (labd's `out`/run/): DONE or FAILED.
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
MINUTES = 32  # windows 91..122: the minute-91 peak and the minute-121 later window
WINDOWS = {'peak_91_95': range(91, 96), 'later_116_122': range(116, 123), 'all': range(91, 91 + MINUTES)}
PREDICTION = ('litter-shredder eat: 320-530 us/call -> 20-60 us/call; eat 29.6 -> 1.5-3.5 ms/tick at '
              'minute 91, 17.5 -> 1-3 ms/tick later; act ms/tick 34 -> 6-9 at minute 91, ~20 -> 4-7 later; '
              'tick_ms -15 to -28 ms at minute 91 (less if water then bounds the tick); census within base spread')


def hashes():
    return {p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in sorted(CHECKPOINT.iterdir()) if p.is_file()}


def built_binary(out, arm):
    binary = out / 'bin' / arm / 'artifact' / 'voxel_census'
    if not binary.is_file() or not os.access(binary, os.X_OK):
        raise RuntimeError(f'{arm}: built binary missing: {binary}; see {out / (arm + "-build.log")}')
    return binary


def prepare(repo, out, base, tip):
    out.mkdir(parents=True, exist_ok=True)
    assert int((CHECKPOINT / 'minute').read_text()) == 90, 'expected the minute-90 save'
    commits = {a: subprocess.check_output(['git', '-C', str(repo), 'rev-parse', c], text=True).strip()
               for a, c in [('base', base), ('tip', tip)]}
    (out / 'inputs.json').write_text(json.dumps(dict(
        commits=commits, prediction=PREDICTION, checkpoint=str(CHECKPOINT), hashes=hashes(),
        order=['base1', 'tip', 'base2'], threads=12, slot=0, minutes=MINUTES), indent=2) + '\n')
    for arm, commit in commits.items():
        command = [sys.executable, str(repo / 'scripts/lab/labkit/snaprun.py'),
                   '--repo', str(repo), '--commit', commit, '--slots', '/build/labd/slots',
                   '--slot-count', '4', '--seed', str(repo / 'target'),
                   '--out', str(out / 'bin' / arm),
                   '--artifact', 'voxel_census=release/examples/voxel_census', '--',
                   'cargo', 'build', '--release', '-p', 'cubarium', '--example', 'voxel_census', '-j', '4']
        with (out / f'{arm}-build.log').open('w') as log:
            subprocess.run(command, check=True, stdout=log, stderr=subprocess.STDOUT,
                           env=os.environ | {'CARGO_BUILD_JOBS': '4'}, timeout=10800)
        print(f'{arm}: {built_binary(out, arm)}', flush=True)


def kv(line):
    return dict(re.findall(r'([a-z_]+)=([^\s]+)', line))


def windows_of(lines):
    """Per minute: shredder eat ms and calls, act and tick ms, serial wall."""
    per = {}
    for line in lines:
        if line.startswith('fauna-act: '):
            f = kv(line)
            m = int(f['min'])
            if f['species'] == 'littershredder' and f['stage'] == 'eat':
                per.setdefault(m, {})['eat_ms'] = float(f['ms'])
                per[m]['eat_calls'] = float(f['calls'])
            elif f['species'] == 'all' and f['stage'] == 'serial_wall':
                per.setdefault(m, {})['serial_wall_ms'] = float(f['ms'])
        elif line.startswith('fauna: '):
            f = kv(line)
            per.setdefault(int(f['min']), {})['act_ms'] = float(f['act'])
            per[int(f['min'])]['fauna_ms'] = float(f['total'])
        elif line.startswith('phases: '):
            f = kv(line)
            per.setdefault(int(f['min']), {})['tick_ms'] = float(f['tick_ms'])
    return per


def summarise(per):
    result = {}
    for name, minutes in WINDOWS.items():
        rows = [per[m] for m in minutes if m in per]
        if not rows:
            continue
        keys = set.intersection(*(set(r) for r in rows))
        s = {k: statistics.mean(r[k] for r in rows) for k in sorted(keys)}
        if 'eat_ms' in s and s.get('eat_calls', 0) > 0:
            s['eat_us_per_call'] = 1000.0 * s['eat_ms'] / s['eat_calls']
        s['minutes'] = len(rows)
        result[name] = s
    return result


def sample(repo, out, arm, binary):
    folder = out / 'seed1' / arm
    folder.mkdir(parents=True, exist_ok=True)
    command = [sys.executable, str(repo / 'scripts/run-study.py'), '--slot', '0', '--',
               str(binary), repr(MINUTES / 60), f'load={CHECKPOINT}', 'threads=12']
    (folder / 'command.json').write_text(json.dumps(command) + '\n')
    affinity, failures = [], []
    with (folder / 'census.csv').open('w') as census, (folder / 'err.log').open('w') as err:
        proc = subprocess.Popen(command, stdout=census, stderr=subprocess.PIPE, text=True)

        def record():
            for line in proc.stderr:
                err.write(line)
                err.flush()
                if line.startswith('fauna:') and not affinity:
                    allowed = os.sched_getaffinity(proc.pid)
                    threads = {p.name: sorted(os.sched_getaffinity(int(p.name)))
                               for p in Path(f'/proc/{proc.pid}/task').iterdir() if p.exists()}
                    affinity.append(threads)
                    if len(allowed) < 12 or any(not set(c) <= allowed for c in threads.values()):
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
        assert rc == 0 and not failures, f'{arm}: rc={rc} {failures}'
    (folder / 'affinity.json').write_text(json.dumps(affinity) + '\n')
    per = windows_of((folder / 'err.log').read_text().splitlines())
    assert len(per) >= MINUTES - 1, f'{arm}: only {len(per)} minute windows'
    assert any('eat_ms' in w for w in per.values()), f'{arm}: no shredder eat lines (profile off?)'
    rows = list(csv.DictReader((folder / 'census.csv').open()))
    assert float(rows[-1]['consumed_organic']) > float(rows[0]['consumed_organic']), 'no eating'
    return per, rows


def stocks(rows_by_arm, at):
    out = {}
    for key in rows_by_arm['tip'][0]:
        try:
            b1, t, b2 = (float(rows_by_arm[a][at][key]) for a in ('base1', 'tip', 'base2'))
        except (ValueError, TypeError, KeyError, IndexError):
            continue
        if all(math.isfinite(v) for v in (b1, t, b2)):
            spread = abs(b1 - b2)
            out[key] = dict(base1=b1, tip=t, base2=b2, tip_minus_base_mean=t - (b1 + b2) / 2,
                            base_spread=spread, outside_base=not (min(b1, b2) <= t <= max(b1, b2)))
    return out


def measure(repo, out, base, tip):
    binaries = {arm: built_binary(out, arm) for arm in ('base', 'tip')}
    inputs = json.loads((out / 'inputs.json').read_text())
    commits = {a: subprocess.check_output(['git', '-C', str(repo), 'rev-parse', c], text=True).strip()
               for a, c in [('base', base), ('tip', tip)]}
    assert inputs['commits'] == commits, 'prepared binaries differ from requested commits'
    assert inputs['hashes'] == hashes(), 'checkpoint changed after preparation'
    (out / 'host.json').write_text(json.dumps(dict(host=os.uname().nodename,
        cpus=sorted(os.sched_getaffinity(0)), load=os.getloadavg())) + '\n')
    results, rows = {}, {}
    for arm in ('base1', 'tip', 'base2'):
        per, rows[arm] = sample(repo, out, arm, binaries['tip' if arm == 'tip' else 'base'])
        results[arm] = dict(windows=summarise(per), per_minute={str(m): per[m] for m in sorted(per)})
        (out / 'measurements.json').write_text(json.dumps(results, indent=2) + '\n')
    comparison = {}
    for window in WINDOWS:
        comparison[window] = {}
        for key in results['tip']['windows'].get(window, {}):
            try:
                b1, t, b2 = (results[a]['windows'][window][key] for a in ('base1', 'tip', 'base2'))
            except KeyError:
                continue
            comparison[window][key] = dict(base1=b1, tip=t, base2=b2,
                                           tip_minus_base_mean=t - (b1 + b2) / 2, base_spread=abs(b1 - b2))
    (out / 'comparison.json').write_text(json.dumps(comparison, indent=2) + '\n')
    n = min(len(r) for r in rows.values())
    census = dict(last=stocks(rows, n - 1), mid=stocks(rows, n // 2),
                  identical_rows=all(rows['tip'][k] == rows['base1'][k] for k in range(n)))
    census['outside_base_last'] = sorted(k for k, v in census['last'].items() if v['outside_base'])
    (out / 'census-comparison.json').write_text(json.dumps(census, indent=2) + '\n')
    (out / 'DONE').write_text(f'{MINUTES} sim-minutes per arm (base1, tip, base2) from seed 1 minute 90. '
        'Read comparison.json (eat_us_per_call, eat_ms, act_ms, serial_wall_ms, tick_ms per window), '
        'census-comparison.json (outside_base_last, identical_rows) and seed1/{base1,tip,base2}/err.log.\n')


if __name__ == '__main__':
    mode, repo, out, base, tip = sys.argv[1:]
    try:
        if mode == 'all':
            prepare(Path(repo), Path(out), base, tip)
            measure(Path(repo), Path(out), base, tip)
        else:
            {'prepare': prepare, 'measure': measure}[mode](Path(repo), Path(out), base, tip)
    except Exception as error:
        Path(out).mkdir(parents=True, exist_ok=True)
        (Path(out) / 'FAILED').write_text(f'{type(error).__name__}: {error}\n')
        raise
