"""Summarize raw step counts and uninstrumented main/tip/main timings."""
import ast
from pathlib import Path
import re
import sys

root = Path(sys.argv[1])
print('Fixed-walk baseline sizing; no optimization enabled.\n')
print((root / 'commits.txt').read_text())
print((root / 'parity.txt').read_text())
for path in sorted((root / 'counts').glob('*/run.log')):
    text = path.read_text()
    projection = re.search(r'fixed-walk-probe: screen=.*', text)
    if projection is None:
        raise RuntimeError(f'No lit projection in {path}')
    print(path.parent.name, projection[0])
    # Every projection's counters are retained: the initial fit and the 4x crop
    # have different dimensions and s. These identify which samples to compare.
    lines = [line for line in text.splitlines() if line.startswith('walk-diag: raster=')]
    if not lines:
        raise RuntimeError(f'No counters in {path}')
    raster = re.search(r'raster=(\d+x\d+)', projection[0])[1]
    scale = re.search(r' s=(\d+)', projection[0])[1]
    selected = [line for line in lines if f'raster={raster} s={scale} ' in line]
    if not selected:
        raise RuntimeError(f'No counters for the lit projection in {path}')
    totals = {key: sum(int(re.search(rf'\b{key}=(\d+)', line)[1]) for line in selected)
              for key in ('pixels', 'steps', 'empty_prefix')}
    print(' measured mean steps/pixel:', totals['steps'] / totals['pixels'],
          'mean empty prefix:', totals['empty_prefix'] / totals['pixels'])
    for line in lines:
        print(' ', line)
if '--counts-only' in sys.argv:
    sys.exit(0)
for path in sorted((root / 'cli').glob('*/run.log')):
    text = path.read_text()
    names = re.search(r'pass_names=(\[.*\])', text)
    values = re.search(r'passes_ms=(\[.*\])', text)
    if names is None or values is None:
        raise RuntimeError(f'No timing samples in {path}')
    timing = dict(zip(ast.literal_eval(names[1]), ast.literal_eval(values[1])))
    print(path.parent.name, {k: timing[k] for k in ('fixed_walk', 'fixed_after_walk', 'fixed_bloom', 'fixed_world')})
print('\nRaw check/test completion lines:')
for name in ('check.log', 'check-rtx.log', 'tests-gpu.log', 'tests-host.log'):
    print(name)
    for line in (root / name).read_text().splitlines():
        if re.search(r'Finished|Summary|\bPASS\b|test result:', line):
            print(line)
