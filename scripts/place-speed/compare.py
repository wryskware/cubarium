#!/usr/bin/env python3
"""Compare the complete decompressed editor artifacts, then report phase timings."""
import gzip
import json
from pathlib import Path
import sys

root = Path(sys.argv[1])
failed = False

def compare(relative):
    global failed
    paths = [root / arm / relative for arm in ('base', 'tip')]
    opener = gzip.open if relative.endswith('.gz') else open
    offset = 0
    with opener(paths[0], 'rb') as a, opener(paths[1], 'rb') as b:
        while True:
            x, y = a.read(1 << 20), b.read(1 << 20)
            if x != y:
                failed = True
                first = next((i for i, pair in enumerate(zip(x, y)) if pair[0] != pair[1]), min(len(x), len(y)))
                print(f'DIFF {relative} at byte {offset + first}')
                return
            offset += len(x)
            if not x:
                break
    print(f'IDENTICAL {relative}: {offset} bytes')

for case in ('populate', 'fill_around'):
    for name in ('world.bin.gz', 'flora.bin.gz', 'fauna.bin.gz', 'intent.json', 'verdict.txt'):
        compare(f'{case}/{name}')
for name in ('hand.json', 'refused.json'):
    compare(name)

summaries = [json.loads((root / arm / 'timings.json').read_text()) for arm in ('base', 'tip')]
profiles = {}
for arm in ('base', 'tip'):
    rows = []
    for line in (root.parent / f'editor-{arm}.log').read_text().splitlines():
        if line.startswith('founding_profile '):
            rows.append(json.loads(line.removeprefix('founding_profile ')))
    profiles[arm] = rows
for case in ('populate', 'fill_around', 'forced_three_attempts'):
    print(f'\n{case}')
    for arm, summary in zip(('base', 'tip'), summaries):
        row = summary[case]
        total = row.get('total_s', row.get('place_and_accept_s', 0) + row.get('freeze_s', 0))
        print(f'  {arm}: {total:.6f}s; attempts={json.dumps(row["attempts"])}')
        spans = [span for span in profiles[arm] if span['path'].startswith(f'editor_{case}.')]
        if not spans:
            raise RuntimeError(f'missing founding profile for {arm}/{case}')
        for span in sorted(spans, key=lambda item: -item['exclusive_s'])[:15]:
            print(f'    {span["path"]}: inclusive={span["inclusive_s"]:.6f}s exclusive={span["exclusive_s"]:.6f}s ({span["calls"]} calls)')
print('\nFAIL' if failed else '\nPASS: all editor artifacts byte-identical')
sys.exit(1 if failed else 0)
