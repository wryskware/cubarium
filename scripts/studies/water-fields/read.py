#!/usr/bin/env python3
"""After the ab fork ends: read.py ECOLOGY_DIR TIMING_DIR.
Uses the tip's stats-only harness to read each arm's cumulative fauna ledgers.
Rates divide deltas by snail body-hours, not final head counts. Zeros stay zeros.
"""
import json
from pathlib import Path
import subprocess
import sys

root, timing = map(Path, sys.argv[1:])
binary = timing/'run/bin/tip/artifact/water_fields_profile'
inputs = json.loads((root/'ab.json').read_text())
# The pinned library paths are in the submitted spec (ab.json layout varies by labd version).
spec = inputs.get('spec', inputs)
saves = spec['start_library']['saves']


def stats(path):
    return json.loads(subprocess.check_output([str(binary), f'stats={path}/fauna.bin'], text=True))


result = {}
for unit, initial in saves.items():
    start = stats(Path(initial['dir']))
    states = {}
    for arm in spec['arms']:
        candidates = list(root.glob(f'*/{arm}/s{unit}/run/ckpt/m*/fauna.bin'))
        states[arm] = {int(p.parent.name[1:]):p.parent for p in candidates}
    common = sorted(set.intersection(*(set(v) for v in states.values())))
    if not common:
        result[unit] = {'error':'no common checkpoint; read labd summary and liveness first'}
        continue
    end = common[-1]
    row = {}
    for arm in spec['arms']:
        final = stats(states[arm][end])
        delta = {k:final[k]-start[k] for k in ('thirst_deaths','eggs_laid','film_eaten','body_hours')}
        hours = delta['body_hours']
        row[arm] = dict(end_minute=end, delta=delta,
            per_body_hour={k:delta[k]/hours if hours > 0 else None for k in ('thirst_deaths','eggs_laid','film_eaten')})
    arms = list(spec['arms'])
    row['tip_minus_base_rates'] = {k:row[arms[1]]['per_body_hour'][k]-row[arms[0]]['per_body_hour'][k]
        if all(row[a]['per_body_hour'][k] is not None for a in arms) else None
        for k in ('thirst_deaths','eggs_laid','film_eaten')}
    result[unit] = row
print(json.dumps(result, indent=2))
