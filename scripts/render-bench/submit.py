#!/usr/bin/env python3
"""Submit once; never wait for the job. All outputs use the requested private directory."""
import argparse
import json
from pathlib import Path
import subprocess

root = Path(__file__).resolve().parents[2]
p = argparse.ArgumentParser(description=__doc__)
p.add_argument('--out', type=Path, required=True)
a = p.parse_args()
out = a.out.resolve()
out.mkdir(parents=True, exist_ok=True)
spec = json.loads((Path(__file__).with_name('spec.json')).read_text())
spec['cwd'] = str(root)
spec['commit'] = subprocess.check_output(['git', 'rev-parse', 'HEAD'], cwd=root, text=True).strip()
spec['env'] = {'MESA_VK_DEVICE_SELECT': '10de:2b85!', 'RENDER_BENCH_COMMIT': spec['commit']}
for key, phase in [('prebuild', 'prepare'), ('argv', 'ready'), ('timing', 'run')]:
    spec[key] = ['python3', str(root / 'scripts/render-bench/driver.py'), phase, '--out', str(out)]
spec['done_marker'] = str(out / 'DONE')
spec['fail_marker'] = str(out / 'FAILED')
path = out / 'submitted-spec.json'
path.write_text(json.dumps(spec, indent=2) + '\n')
subprocess.run([str(root / 'scripts/lab/lab'), 'submit', str(path)], cwd=root, check=True)
print('out:', out, '\nsummary:', out / 'summary.json', '\nDONE:', out / 'DONE')
