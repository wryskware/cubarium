#!/usr/bin/env python3
"""Score against behaviour, per arm and species: the rank correlation (Spearman) across bodies
between each temperament score (bold, social, restless in vitals/life.csv) and each behaviour
share (moving, feeding, resting, fleeing, hunting of awake time) and metres per awake minute.
The off arm (amplitudes 0) is the null: its scores exist but nothing reads them, so its
correlations show the noise band at that sample size. Bodies awake under 30 min are dropped.

  python3 -I scripts/studies/trait-behaviour-read.py runs/lab/<job>   (reads continuation/<arm>/s*/vitals/life.csv)
"""
import csv
import math
import sys
from pathlib import Path

J = Path(sys.argv[1])
TRAITS = ('bold', 'social', 'restless')
ACTS = ('moving_share', 'feeding_share', 'resting_share', 'fleeing_share', 'hunting_share', 'm_per_min')
NAME = {'chorister': 'veilhound'}


def ranks(v):
    order = sorted(range(len(v)), key=v.__getitem__)
    r = [0.0] * len(v)
    i = 0
    while i < len(order):
        j = i
        while j + 1 < len(order) and v[order[j + 1]] == v[order[i]]:
            j += 1
        for k in range(i, j + 1):
            r[order[k]] = (i + j) / 2
        i = j + 1
    return r


def spearman(x, y):
    if len(x) < 8:
        return math.nan
    rx, ry = ranks(x), ranks(y)
    mx, my = sum(rx) / len(rx), sum(ry) / len(ry)
    sxy = sum((a - mx) * (b - my) for a, b in zip(rx, ry))
    sx = math.sqrt(sum((a - mx) ** 2 for a in rx))
    sy = math.sqrt(sum((b - my) ** 2 for b in ry))
    return sxy / (sx * sy) if sx and sy else math.nan


bodies = {}
for arm in ('off', 'on'):
    for sd in sorted((J / 'continuation' / arm).iterdir()):
        for r in csv.DictReader(open(sd / 'vitals' / 'life.csv')):
            try:
                awake = float(r['awake_body_s'] or 0)
                if awake < 1800:
                    continue
                row = {t: float(r[t]) for t in TRAITS}
                for a in ACTS[:-1]:
                    row[a] = float(r[a]) if r[a] else 0.0
                row['m_per_min'] = float(r['path_m']) / awake * 60
            except (KeyError, ValueError):
                continue
            bodies.setdefault((r['lineage'], arm), []).append(row)

print('Spearman rho, score vs behaviour; off = null band. |rho| >= 2/sqrt(n) marked *')
print(f"{'species':15s} {'arm':3s} {'n':>4s}  " + '  '.join(f'{t[:4]}:{a[:4]}' for t in TRAITS for a in ACTS))
for s in sorted({k[0] for k in bodies}):
    for arm in ('off', 'on'):
        b = bodies.get((s, arm), [])
        if len(b) < 8:
            continue
        cells = []
        for t in TRAITS:
            for a in ACTS:
                rho = spearman([x[t] for x in b], [x[a] for x in b])
                mark = '*' if not math.isnan(rho) and abs(rho) >= 2 / math.sqrt(len(b)) else ' '
                cells.append(f'{rho:+.2f}{mark}'.rjust(9))
        print(f'{NAME.get(s, s):15s} {arm:3s} {len(b):4d}  ' + ' '.join(cells))
