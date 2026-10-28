#!/usr/bin/env python3
"""Submit the pinned SIM-REFLEX base/tip/base measurement, without waiting."""
import json
from pathlib import Path
import subprocess

repo = Path(__file__).resolve().parents[3]
tip = subprocess.check_output(['git', '-C', str(repo), 'rev-parse', 'HEAD'], text=True).strip()
base = subprocess.check_output(['git', '-C', str(repo), 'rev-parse', 'b0372eda'], text=True).strip()
out = repo / 'runs/sim-reflex-2-2026-10-27'
out.mkdir(parents=True, exist_ok=True)
# labd's `files` staging is remote-only: a desktop job runs the worktree's script in place.
script = repo / 'scripts/studies/sim-reflex/run.py'
args = [str(repo), '{job}/results', base, tip]
spec = dict(kind='command', name='sim-reflex-2-base-tip-base', hosts=['desktop'],
    cwd=str(repo), threads=12, l3=True, mem_gb=20, rlimit_as_gb=20,
    est_h=1.5, timeout_h=6, priority=10, preempt=True, gpu=False, out=str(out),
    env={'CARGO_BUILD_JOBS': '4'},
    argv=['python3', str(script), 'all', *args])
path = out / 'spec.json'
path.write_text(json.dumps(spec, indent=2) + '\n')
subprocess.run([str(repo / 'scripts/lab/lab'), 'submit', str(path)], check=True)
