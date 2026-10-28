#!/usr/bin/env python3
"""Sequential main-binary base/split/base on identical minute-90 saved ecosystems."""
import argparse
import csv
import hashlib
import json
import math
import os
from pathlib import Path
import statistics
import subprocess
import sys


def digest(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def phase_rows(path):
    rows = {}
    for line in path.read_text().splitlines():
        if line.startswith('phases: '):
            fields = dict(token.split('=', 1) for token in line.split()[1:])
            minute = int(fields['min'])
            row = {k: float(fields[k]) for k in ('water', 'flora', 'fauna', 'tick_ms')}
            if fields.get('overlap') != '1':
                raise ValueError('contention requires overlapped water')
            row['bio'] = row['flora'] + row['fauna']
            row['split'] = fields['split']
            if not all(math.isfinite(v) and v >= 0 for k, v in row.items() if k != 'split'):
                raise ValueError(f'nonfinite/negative phase at minute {minute}')
            rows[minute] = row
    return rows


def summarize(out, seeds):
    per_seed = []
    for seed in seeds:
        arms = {arm: phase_rows(out / f's{seed}' / arm / 'err.log')
                for arm in ('base1', 'split', 'base2')}
        # m91 is startup; m92..111 are exactly twenty matched simulated minutes.
        minutes = list(range(92, 112))
        for arm, rows in arms.items():
            if set(minutes) - rows.keys():
                raise ValueError(f'{arm}/s{seed}: missing measured minutes')
            expected = '2:12' if arm == 'split' else '12:12'
            if any(rows[m]['split'] != expected for m in minutes):
                raise ValueError(f'{arm}/s{seed}: overlap split was not applied')
        values = {arm: {key: statistics.mean(rows[m][key] for m in minutes)
                       for key in ('water', 'flora', 'fauna', 'bio', 'tick_ms')}
                  for arm, rows in arms.items()}
        baseline = {key: (values['base1'][key] + values['base2'][key]) / 2
                    for key in values['split']}
        populations = {}
        for arm in arms:
            path = out / f's{seed}' / arm / 'census.csv'
            if path.exists():
                with path.open(newline='') as stream:
                    census = list(csv.DictReader(stream))
                populations[arm] = {key: [float(census[0][key]), float(census[-1][key])]
                                    for key in census[0] if key.startswith(('stands_', 'founders_', 'animals_'))}
        gain = baseline['bio'] - values['split']['bio']
        per_seed.append(dict(seed=seed, minutes=minutes, arms=values, bracketed_base=baseline,
                             populations=populations, bio_gain_ms=gain, bio_gain_percent=100 * gain / baseline['bio'],
                             bio_speedup=baseline['bio'] / values['split']['bio'],
                             base_drift_ms=values['base2']['bio'] - values['base1']['bio'],
                             tick_gain_ms=baseline['tick_ms'] - values['split']['tick_ms']))
    gain = statistics.mean(r['bio_gain_ms'] for r in per_seed)
    report = dict(per_seed=per_seed, bio_gain_ms=gain,
                  prediction='plants+animals gain under 5 ms; >10 ms moves water ideas up the list',
                  interpretation=('Plants+animals gain exceeds 10 ms: move water ideas up the list.'
                                  if gain > 10 else 'Plants+animals gain does not exceed 10 ms.'),
                  caution='Read base_drift_ms and both seed results before attributing host drift to water.')
    (out / 'summary.json').write_text(json.dumps(report, indent=2) + '\n')
    (out / 'summary.txt').write_text(f'plants+animals gain: {gain:.3f} ms/tick\n'
                                    + report['interpretation'] + '\n'
                                    + '\n'.join(f"seed {r['seed']}: {r['bio_gain_ms']:.3f} ms "
                                                f"({r['bio_gain_percent']:.2f}%, {r['bio_speedup']:.3f}x); "
                                                f"base drift {r['base_drift_ms']:.3f} ms"
                                                for r in per_seed) + '\n')
    return report


def run(args):
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=False)
    starts = {int(k): Path(v).resolve() for k, v in (s.split('=', 1) for s in args.start)}
    if not starts:
        raise ValueError('need at least one checkpoint')
    manifest = dict(commit=args.commit, binary=str(args.binary), binary_sha256=digest(args.binary),
                    order=['12,12', '2,12', '12,12'], slot=args.slot,
                    prediction='plants+animals gain under 5 ms; >10 ms reprioritizes water',
                    starts={}, commands=[])
    allowed = set(os.sched_getaffinity(0))
    for seed, start in sorted(starts.items()):
        if (start / 'minute').read_text().strip() != '90':
            raise ValueError(f'{start}: expected minute 90')
        manifest['starts'][seed] = {p.name: digest(p) for p in start.iterdir() if p.is_file()}
        for arm, split in (('base1', '12,12'), ('split', '2,12'), ('base2', '12,12')):
            root = out / f's{seed}' / arm
            root.mkdir(parents=True)
            command = [sys.executable, str(args.wrapper), '--slot', str(args.slot), '--',
                       str(args.binary), '0.35', f'load={start}', 'threads=12', 'heuristic',
                       'water_every=1', f'params={root / "params.toml"}']
            manifest['commands'].append(dict(seed=seed, arm=arm, split=split, argv=command))
            (out / 'manifest.json').write_text(json.dumps(manifest, indent=2) + '\n')
            env = dict(os.environ, CUBARIUM_OVERLAP_SPLIT=split)
            with (root / 'census.csv').open('w') as csv, (root / 'err.log').open('w') as log:
                process = subprocess.Popen(command, stdout=csv, stderr=subprocess.PIPE,
                                           stdin=subprocess.DEVNULL, text=True, env=env)
                try:
                    # Block on log lines, verifying every worker's inherited mask once
                    # each minute, after rayon pools have been created.
                    for line in process.stderr:
                        log.write(line)
                        log.flush()
                        if line.startswith('phases: '):
                            masks = {}
                            for task in Path(f'/proc/{process.pid}/task').glob('*'):
                                try:
                                    mask = set(os.sched_getaffinity(int(task.name)))
                                except ProcessLookupError:
                                    continue
                                if not mask <= allowed:
                                    raise ValueError('thread widened inherited CPU mask')
                                masks[task.name] = sorted(mask)
                            (root / 'thread-affinity.json').write_text(json.dumps(masks) + '\n')
                    rc = process.wait()
                    if rc:
                        raise ValueError(f'seed {seed}/{arm} exited {rc}; see {root / "err.log"}')
                finally:
                    if process.poll() is None:
                        process.terminate()
                        try:
                            process.wait(timeout=10)
                        except subprocess.TimeoutExpired:
                            process.kill()
                            process.wait(timeout=10)
    summarize(out, sorted(starts))
    (out / 'DONE').write_text('ok: read summary.txt, summary.json and base drift\n')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('out', type=Path)
    parser.add_argument('--binary', type=Path, required=True)
    parser.add_argument('--commit', required=True)
    parser.add_argument('--wrapper', type=Path, required=True)
    parser.add_argument('--slot', type=int, default=0)
    parser.add_argument('--start', action='append', required=True, help='SEED=CHECKPOINT')
    args = parser.parse_args()
    if args.out.exists():
        parser.error('refusing to overwrite an existing study')
    try:
        run(args)
    except Exception as error:
        args.out.mkdir(parents=True, exist_ok=True)
        (args.out / 'DONE').write_text(f'aborted: {error}\n')
        raise


if __name__ == '__main__':
    main()
