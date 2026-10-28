#!/usr/bin/env python3
"""Lab-only preparation and base/tip/base timing of the exact reflex indexes.

Usage: run.py all|prepare|locate|measure REPO OUT BASE TIP
Use locate to validate both prepared binaries without building or running a census.
The command spec reserves one L3 for measurement; every child also uses run-study.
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

CHECKPOINTS = Path('/home/wrysk/wryskware/cubarium/runs/fauna-grow-3-2026-10-25/torus')
RULES = ('roam_reflex', 'vine_nest', 'light', 'warm_beacons', 'warm')
PREDICTION = ('versus b0372eda: roam_reflex 0 to -20% (8-10.5 ms/tick); '
              'vine_nest within +/-8%; light -50 to -65% (1.3-1.9 ms/tick); '
              'warm_beacons -5 to -10%; warm within +/-5%; '
              'reflex and sense wall time -0.5 to -1.5 ms/tick at grown 512x512')


def checkpoints():
    return {s: CHECKPOINTS / f'seed{s}/full/main/s{s}/run/ckpt/m000090'
            for s in (1, 2) if (CHECKPOINTS / f'seed{s}/full/main/s{s}/run/ckpt/m000090').is_dir()}


def hashes():
    return {str(p): hashlib.sha256(p.read_bytes()).hexdigest()
            for ckpt in checkpoints().values() for p in sorted(ckpt.iterdir()) if p.is_file()}


def built_binary(out, arm):
    binary = out / 'bin' / arm / 'artifact' / 'voxel_census'
    if not binary.is_file() or not os.access(binary, os.X_OK):
        raise RuntimeError(f'{arm}: built binary missing or not executable: {binary}; '
                           f'see {out / (arm + "-build.log")}')
    return binary


def prepare(repo, out, base, tip):
    out.mkdir(parents=True, exist_ok=True)
    assert 1 in checkpoints(), 'missing grown seed 1'
    commits = {a: subprocess.check_output(['git', '-C', str(repo), 'rev-parse', c], text=True).strip()
               for a, c in [('base', base), ('tip', tip)]}
    inputs = dict(commits=commits, prediction=PREDICTION, checkpoints=hashes(),
                  order=['base1', 'tip', 'base2'], threads=12, slot=0,
                  minutes=3, discarded_windows=1)
    (out / 'inputs.json').write_text(json.dumps(inputs, indent=2) + '\n')
    # Reuse labd's ordinary leased build slots, sequentially. Cargo remains at four jobs.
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


def sample(repo, out, seed, arm, binary, checkpoint):
    folder = out / f'seed{seed}' / arm
    folder.mkdir(parents=True, exist_ok=True)
    command = [sys.executable, str(repo / 'scripts/run-study.py'), '--slot', '0', '--',
               str(binary), '0.05', f'load={checkpoint}', 'threads=12', 'water_every=1',
               f'run={folder / "run"}', 'segment_min=1', 'check_min=1', 'keep=1']
    (folder / 'command.json').write_text(json.dumps(command) + '\n')
    affinity = []
    failures = []
    with (folder / 'census.csv').open('w') as census, (folder / 'err.log').open('w') as err:
        proc = subprocess.Popen(command, stdout=census, stderr=subprocess.PIPE, text=True)

        def record():
            for line in proc.stderr:
                err.write(line)
                err.flush()
                if line.startswith('fauna:'):
                    allowed = os.sched_getaffinity(proc.pid)
                    threads = {p.name: sorted(os.sched_getaffinity(int(p.name)))
                               for p in Path(f'/proc/{proc.pid}/task').iterdir() if p.exists()}
                    affinity.append(threads)
                    if len(allowed) < 12 or any(not set(cpus) <= allowed for cpus in threads.values()):
                        failures.append('thread affinity escaped its assigned L3 or pool exceeds group')
                        proc.kill()

        reader = threading.Thread(target=record)
        reader.start()
        try:
            rc = proc.wait(timeout=7200)
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait()
            reader.join()
        assert rc == 0 and not failures, f'{seed}/{arm}: rc={rc} {failures}'
    (folder / 'affinity.json').write_text(json.dumps(affinity) + '\n')
    assert affinity, f'{seed}/{arm}: no profile windows'
    rows = list(csv.DictReader((folder / 'census.csv').open()))
    assert float(rows[-1]['consumed_organic']) > float(rows[0]['consumed_organic']), 'no eating'
    movement = [k for k in rows[0] if k.startswith(('ascents_', 'descents_'))]
    assert sum(float(rows[-1][k]) - float(rows[0][k]) for k in movement) > 0, 'no movement'
    lines = (folder / 'err.log').read_text().splitlines()
    result = {}
    for prefix, fields in [('fauna-rules:', RULES), ('fauna:', ('sense', 'reflex', 'total'))]:
        windows = [dict(re.findall(r'([a-z_]+)=([0-9./]+)', line))
                   for line in lines if line.startswith(prefix)]
        assert len(windows) == 3, f'{seed}/{arm}: expected three minute windows'
        for key in fields:
            values = [[float(n) for n in window[key].split('/')] for window in windows[1:]]
            result[f'{prefix}{key}'] = [statistics.mean(v[k] for v in values)
                                      for k in range(len(values[0]))]
    assert all(result[f'fauna-rules:{key}'][1] > 0 for key in RULES), 'a measured scan never ran'
    return result, rows[-1]


def measure(repo, out, base, tip):
    binaries = {arm: built_binary(out, arm) for arm in ('base', 'tip')}
    inputs = json.loads((out / 'inputs.json').read_text())
    assert inputs['commits'] == {'base': base, 'tip': tip}, 'prepared binaries differ from requested commits'
    assert inputs['checkpoints'] == hashes(), 'checkpoint changed after preparation'
    (out / 'host.json').write_text(json.dumps(dict(host=os.uname().nodename,
        cpus=sorted(os.sched_getaffinity(0)), load=os.getloadavg())) + '\n')
    results, census = {}, {}
    for seed, ckpt in checkpoints().items():
        results[seed], census[seed] = {}, {}
        for arm in ('base1', 'tip', 'base2'):
            binary = binaries['tip' if arm == 'tip' else 'base']
            results[seed][arm], census[seed][arm] = sample(repo, out, seed, arm, binary, ckpt)
            (out / 'measurements.json').write_text(json.dumps(results, indent=2) + '\n')
    comparison = {}
    for seed, arms in results.items():
        comparison[seed] = {}
        for key in arms['tip']:
            b1, t, b2 = (arms[a][key][0] for a in ('base1', 'tip', 'base2'))
            comparison[seed][key] = dict(base1=b1, tip=t, base2=b2,
                tip_minus_base_mean=t - (b1 + b2) / 2, base_spread=abs(b1 - b2))
    (out / 'comparison.json').write_text(json.dumps(comparison, indent=2) + '\n')
    (out / 'final-census.json').write_text(json.dumps(census, indent=2) + '\n')
    stocks = {}
    for seed, arms in census.items():
        stocks[seed] = {}
        for key in arms['tip']:
            try:
                b1, t, b2 = (float(arms[a][key]) for a in ('base1', 'tip', 'base2'))
            except (ValueError, TypeError):
                continue
            if not all(math.isfinite(v) for v in (b1, t, b2)):
                continue
            stocks[seed][key] = dict(base1=b1, tip=t, base2=b2,
                tip_minus_base_mean=t - (b1 + b2) / 2, base_spread=abs(b1 - b2))
    (out / 'census-comparison.json').write_text(json.dumps(stocks, indent=2) + '\n')
    (out / 'DONE').write_text('Three staged minutes per arm; first minute discarded. '
        'Read comparison.json, measurements.json (ms/calls/hits), census-comparison.json '
        'and seed*/{base1,tip,base2}/err.log.\n')


if __name__ == '__main__':
    mode, repo, out, base, tip = sys.argv[1:]
    try:
        if mode == 'all':
            prepare(Path(repo), Path(out), base, tip)
            measure(Path(repo), Path(out), base, tip)
        elif mode == 'locate':
            for arm in ('base', 'tip'):
                print(f'{arm}: {built_binary(Path(out), arm)}', flush=True)
        else:
            {'prepare': prepare, 'measure': measure}[mode](Path(repo), Path(out), base, tip)
    except Exception as error:
        Path(out).mkdir(parents=True, exist_ok=True)
        (Path(out) / 'FAILED').write_text(str(error) + '\n')
        raise
