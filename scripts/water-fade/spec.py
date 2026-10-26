#!/usr/bin/env python3
"""Write WATER-FADE-2's one job; submit the printed JSON path with scripts/lab/lab submit."""
import json
from pathlib import Path
import subprocess
import sys

source = Path(__file__).resolve().parents[2]
tip = subprocess.check_output(['git', '-C', str(source), 'rev-parse', sys.argv[1] if len(sys.argv) > 1 else 'HEAD'], text=True).strip()
base = subprocess.check_output(['git', '-C', str(source), 'rev-parse', '30b21d8d'], text=True).strip()
out = Path('/home/wrysk/wryskware/cubarium/runs/water-fade-2026-10-25')
script = source / 'scripts/water-fade/run.py'
command = lambda phase: ['python3', str(script), phase, str(out), base, tip, str(source)]
spec = dict(name='water-fade-2-2026-10-25', kind='command', hosts=['desktop'],
            cwd=str(source), threads=4, mem_gb=12, timeout_h=2,
            gpu='5090', gpu_share=True, vram_gb=14,
            prebuild=command('prebuild'), argv=command('shared'), timing=command('timing'),
            timing_max_min=15, out=str(out), done_marker='DONE', fail_marker='FAILED')
path = source / '.water-fade-job.json'
path.write_text(json.dumps(spec, indent=2) + '\n')
print(path)
