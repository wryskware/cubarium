"""WALK-SKIP: six summary lines (walk ms main vs tip and steps per pixel off vs on per
projection, then parity), then the raw lines they come from."""
import ast
from pathlib import Path
import re
import statistics
import sys

root = Path(sys.argv[1])
PROJECTIONS = ['7-z1', '7-z4', '14-z1', '14-z4']
NAMES = {'7-z1': '1080p fit', '7-z4': '1080p 4x', '14-z1': '4K fit', '14-z4': '4K 4x'}


def timing(tag):
    path = root / 'cli' / tag / 'run.log'
    if not path.exists():
        return None
    text = path.read_text()
    names = re.search(r'pass_names=(\[.*\])', text)
    values = re.search(r'passes_ms=(\[.*\])', text)
    if names is None or values is None:
        return None
    return dict(zip(ast.literal_eval(names[1]), ast.literal_eval(values[1])))


def steps(tag):
    """Mean steps a pixel over the lit projection's samples, and the mean empty prefix."""
    path = root / 'counts' / tag / 'run.log'
    if not path.exists():
        return None
    text = path.read_text()
    projection = re.search(r'^fixed-walk-probe: screen=.*raster=(\d+x\d+) zoom=\S+ s=(\d+) ', text, re.M)
    if projection is None:
        return None
    raster, scale = projection.groups()
    lines = [l for l in text.splitlines() if l.startswith(f'walk-diag: raster={raster} s={scale} ')]
    if not lines:
        return None
    total = {k: sum(int(re.search(rf'\b{k}=(\d+)', l)[1]) for l in lines) for k in ('pixels', 'steps', 'empty_prefix')}
    return total['steps'] / total['pixels'], total['empty_prefix'] / total['pixels']


def fmt(x, spec='.2f'):
    return 'n/a' if x is None else format(x, spec)


rows = []
for p in PROJECTIONS:
    mains = [t['fixed_walk'] for t in (timing(f'{p}-main-a'), timing(f'{p}-main-b')) if t]
    tip = timing(f'{p}-tip')
    before = statistics.mean(mains) if mains else None
    after = tip['fixed_walk'] if tip else None
    off, on = steps(f'{p}-off'), steps(f'{p}-on')
    rows.append(
        f'- {NAMES[p]}: walk {fmt(before)} -> {fmt(after)} ms (main a/b {", ".join(fmt(m) for m in mains) or "n/a"});'
        f' steps/px {fmt(off and off[0], ".1f")} -> {fmt(on and on[0], ".1f")}'
        f' (empty prefix {fmt(off and off[1], ".1f")} -> {fmt(on and on[1], ".1f")})'
    )
parity = (root / 'parity.txt').read_text().splitlines() if (root / 'parity.txt').exists() else []
passes = sum(l.startswith('PASS') for l in parity)
fails = [l for l in parity if not l.startswith('PASS')]
print('# WALK-SKIP, 5090\n')
print('\n'.join(rows))
print(f'- parity: {passes} PASS, {len(fails)} other' + (': ' + '; '.join(fails) if fails else ''))
fail_file = root / 'probe-failures.txt'
print(f'- probes failed: {fail_file.read_text().strip() if fail_file.exists() else "none"}')
print('\n## Raw\n')
print((root / 'commits.txt').read_text())
print('\n'.join(parity))
for p in PROJECTIONS:
    for arm in ('main-a', 'tip', 'main-b'):
        t = timing(f'{p}-{arm}')
        if t:
            print(p, arm, {k: t[k] for k in ('fixed_walk', 'fixed_after_walk', 'fixed_world') if k in t})
for path in sorted((root / 'counts').glob('*/run.log')):
    for line in path.read_text().splitlines():
        if line.startswith('walk-diag:') or line.startswith('fixed-walk-probe: screen'):
            print(path.parent.name, line)
print('\n## Checks and tests\n')
for name in ('check.log', 'check-rtx.log', 'tests-gpu.log', 'tests-host.log'):
    path = root / name
    print(name)
    if path.exists():
        for line in path.read_text().splitlines():
            if re.search(r'Finished|Summary|\bFAIL\b|test result:', line):
                print(' ', line.strip())
