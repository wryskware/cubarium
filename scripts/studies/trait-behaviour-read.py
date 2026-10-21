#!/usr/bin/env python3
"""Score against behaviour, per arm and species: the rank correlation (Spearman) across bodies
between each temperament score (bold, social, restless in vitals/life.csv) and each behaviour
share (moving, feeding, resting, fleeing, hunting of awake time), metres per awake minute, and
TEMPER-VIS's two direct reads: kin_m (time-mean ground distance to the nearest living kin, what
social's group pull acts on) and flee_start_m (mean distance to the threat at a flee or hunker
onset, what bold's flight distances act on; only bodies with at least one onset).
The off arm (amplitudes 0) is the null: its scores exist but nothing reads them, so its
correlations show the noise band at that sample size. Bodies awake under 30 min are dropped.

  python3 -I scripts/studies/trait-behaviour-read.py runs/lab/<job>   (reads continuation/<arm>/s*/vitals/life.csv)

Arms are the job's continuation/ directories, `off` first. A behaviour cell takes only the bodies
that have it (an empty kin_m or flee_start_m drops the body from that cell alone).
"""
import csv
import math
import sys
from pathlib import Path

J = Path(sys.argv[1])
TRAITS = ('bold', 'social', 'restless')
SHARES = ('moving_share', 'feeding_share', 'resting_share', 'fleeing_share', 'hunting_share')
ACTS = SHARES + ('m_per_min', 'kin_m', 'flee_start_m')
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
    pairs = [(a, b) for a, b in zip(x, y) if b is not None]
    if len(pairs) < 8:
        return math.nan, len(pairs)
    x, y = [a for a, _ in pairs], [b for _, b in pairs]
    rx, ry = ranks(x), ranks(y)
    mx, my = sum(rx) / len(rx), sum(ry) / len(ry)
    sxy = sum((a - mx) * (b - my) for a, b in zip(rx, ry))
    sx = math.sqrt(sum((a - mx) ** 2 for a in rx))
    sy = math.sqrt(sum((b - my) ** 2 for b in ry))
    return (sxy / (sx * sy) if sx and sy else math.nan), len(pairs)


def opt(r, k):
    return float(r[k]) if r.get(k) not in (None, '') else None


ARMS = sorted((d.name for d in (J / 'continuation').iterdir() if d.is_dir() and not d.name.startswith('.')),
              key=lambda a: (a != 'off', a))
bodies = {}
for arm in ARMS:
    # Skip labd's leftover .lab-fetch-* temp folders.
    for sd in sorted(d for d in (J / 'continuation' / arm).iterdir() if not d.name.startswith('.')):
        for r in csv.DictReader(open(sd / 'vitals' / 'life.csv')):
            try:
                awake = float(r['awake_body_s'] or 0)
                if awake < 1800:
                    continue
                row = {t: float(r[t]) for t in TRAITS}
                for a in SHARES:
                    row[a] = float(r[a]) if r[a] else 0.0
                row['m_per_min'] = float(r['path_m']) / awake * 60
                row['kin_m'] = opt(r, 'kin_m')
                onsets = int(r.get('flee_onsets') or 0)
                row['flee_start_m'] = opt(r, 'flee_start_m') if onsets >= 1 else None
            except (KeyError, ValueError):
                continue
            bodies.setdefault((r['lineage'], arm), []).append(row)

print('Spearman rho, score vs behaviour; off = null band. |rho| >= 2/sqrt(n of that cell) marked *')
print(f"{'species':15s} {'arm':4s} {'n':>4s}  " + '  '.join(f'{t[:4]}:{a[:4]}' for t in TRAITS for a in ACTS))
for s in sorted({k[0] for k in bodies}):
    for arm in ARMS:
        b = bodies.get((s, arm), [])
        if len(b) < 8:
            continue
        cells = []
        for t in TRAITS:
            for a in ACTS:
                rho, n = spearman([x[t] for x in b], [x[a] for x in b])
                mark = '*' if not math.isnan(rho) and abs(rho) >= 2 / math.sqrt(n) else ' '
                cells.append(f'{rho:+.2f}{mark}'.rjust(9))
        print(f'{NAME.get(s, s):15s} {arm:4s} {len(b):4d}  ' + ' '.join(cells))

print()
print('Per arm, mean over bodies: kin_m (n with kin), flee_start_m (n with >= 1 onset)')
for s in sorted({k[0] for k in bodies}):
    cells = []
    for arm in ARMS:
        b = bodies.get((s, arm), [])
        for a in ('kin_m', 'flee_start_m'):
            v = [x[a] for x in b if x[a] is not None]
            cells.append(f"{arm}:{a[:4]} {sum(v) / len(v):6.2f} ({len(v)})" if v else f"{arm}:{a[:4]}      - (0)")
    print(f'{NAME.get(s, s):15s} ' + '  '.join(cells))
