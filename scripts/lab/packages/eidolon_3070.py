#!/usr/bin/env python3
"""Small headless RTX 3070 timing package; run only through labd."""
import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import time


def affinity_snapshot(pid, path):
    """Record every extant child thread's inherited mask; run-study logs its L3 group."""
    processes = {pid}
    changed = True
    while changed:
        changed = False
        for candidate in Path('/proc').glob('[0-9]*'):
            try:
                parent = int(re.search(r'^PPid:\s+(\d+)', (candidate / 'status').read_text(), re.M)[1])
                child = int(candidate.name)
                if parent in processes and child not in processes:
                    processes.add(child)
                    changed = True
            except (OSError, TypeError):
                continue
    rows = []
    for process in sorted(processes):
        for thread in Path(f'/proc/{process}/task').glob('*'):
            try:
                status = (thread / 'status').read_text()
                rows.append(f'{process}/{thread.name} ' + re.search(r'^Cpus_allowed_list:\s+(.+)', status, re.M)[1])
            except (OSError, TypeError):
                continue
    path.write_text('\n'.join(rows) + '\n')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary', type=Path, required=True)
    parser.add_argument('--tree', type=Path, required=True)
    parser.add_argument('--out', type=Path, required=True)
    parser.add_argument('--task-out', type=Path, required=True)
    parser.add_argument('--commit', required=True)
    parser.add_argument('--binary-sha256', required=True)
    args = parser.parse_args()
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    tree = args.tree.resolve()
    binary = args.binary.resolve()
    if hashlib.sha256(binary.read_bytes()).hexdigest() != args.binary_sha256:
        raise RuntimeError('staged binary differs from the compiled artifact')
    rows = [f'RTX 3070 headless GPU timings; commit {args.commit}; built --release --features rtx -j 4.',
            'GPU timestamps: five samples after two warmups; core frame = sum of pass medians; fixed = median frame.',
            'Fixed GPU frame includes present; core frame uses free_water_capture frame() (no CPU readback).',
            'Static saved sim state; presentation animates on fixed redraws. Not an end-to-end ecology FPS test.',
            'Wide: fresh founded seed 5, 16 ticks, live water every tick; same save for both renderers.',
            '3070 lab lane shares by VRAM budget; see gpu.txt for concurrent utilization.',
            'size | renderer/view | frame ms | passes']
    failures = []
    gpu = subprocess.run(['nvidia-smi'], text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=15)
    (out / 'gpu.txt').write_text(gpu.stdout)
    identity = subprocess.run(['nvidia-smi', '--query-gpu=name,driver_version,memory.total,memory.free,utilization.gpu', '--format=csv'],
                              text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=15)
    (out / 'gpu-identity.txt').write_text(identity.stdout)
    rows.insert(1, identity.stdout.strip())
    if gpu.returncode or identity.returncode or 'RTX 3070' not in identity.stdout:
        raise RuntimeError('expected eidolon RTX 3070; inspect gpu-identity.txt')
    env = dict(os.environ, CUBARIUM_THREADS='2', FWC_THREADS='2', RAYON_NUM_THREADS='2',
               FWC_TIMING_ONLY='1', FWC_FOUND_TICKS='16', FWC_SEED='5')
    # Eliminate inherited capture-only overrides; the requested water arm is explicit below.
    for key in list(env):
        if key.startswith(('FWC_', 'TLAS_CAPTURE')) and key not in {'FWC_THREADS', 'FWC_TIMING_ONLY', 'FWC_FOUND_TICKS', 'FWC_SEED'}:
            del env[key]
    (out / 'provenance.json').write_text(json.dumps(dict(commit=args.commit, binary=str(binary), binary_sha256=args.binary_sha256, tree=str(tree),
        features=['rtx'], threads=2, sizes=['2560x720 fixed', '2560x720 core', '1920x1080', '2560x1440'],
        optional_4k='skipped to bound VRAM and runtime'), indent=2) + '\n')
    cases = [('wide-fixed', '2560x720', 'config/desktop/terrarium-wide.toml', out / 'wide-world', {'FWC_WIDE_MODE': 'fixed'}, 600),
             ('wide-core', '2560x720', 'config/desktop/terrarium-wide.toml', out / 'wide-world', {'FWC_WIDE_MODE': 'core'}, 270),
             ('water', '1920x1080', 'inputs/fw-config.toml', tree / 'inputs/free-water-world', {'FWC_WATERS': 'weather-calm'}, 270),
             ('water', '2560x1440', 'inputs/fw-config.toml', tree / 'inputs/free-water-world', {'FWC_WATERS': 'weather-calm'}, 270)]
    for index, (name, size, config, save, overrides, timeout) in enumerate(cases):
        dest = out / f'{name}-{size}'
        dest.mkdir(parents=True, exist_ok=True)
        command = ['python3', str(tree / 'scripts/run-study.py'), '--slot', str(index), '--',
                   'python3', str(Path(__file__).resolve()), '--bounded-exec', str(binary), str(dest), str(tree / config), str(save), *size.split('x')]
        (dest / 'command.json').write_text(json.dumps(command) + '\n')
        start = time.monotonic()
        with (dest / 'run.log').open('w') as log:
            proc = subprocess.Popen(command, cwd=tree, env=env | overrides, stdout=log, stderr=subprocess.STDOUT,
                                    start_new_session=True)
            try:
                # Sample after initial process setup, then again while the worker pools exist.
                for delay in (1, 3):
                    try:
                        proc.wait(timeout=delay)
                        break
                    except subprocess.TimeoutExpired:
                        affinity_snapshot(proc.pid, dest / f'affinity-{delay}s.txt')
                rc = proc.wait(timeout=max(1, timeout - (time.monotonic() - start)))
            except subprocess.TimeoutExpired:
                # Only this package's own child session, never other eidolon tasks.
                import signal
                os.killpg(proc.pid, signal.SIGTERM)
                try:
                    proc.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    os.killpg(proc.pid, signal.SIGKILL)
                    proc.wait(timeout=5)
                rc = 124
        timing = dest / 'times.txt'
        valid = []
        if timing.exists():
            target = out / (f'times-{size}.txt' if name == 'water' else f'times-{name}-{size}.txt')
            shutil.copyfile(timing, target)
            for line in timing.read_text().splitlines():
                if not line.startswith('time '):
                    continue
                match = re.search(r'frame ([\d.]+) ms: (.+)', line)
                if match and math.isfinite(float(match[1])) and float(match[1]) > 0:
                    valid.append(line)
                    rows.append(f'{size} | {name}/{line[5:].split(": frame")[0]} | {match[1]} | {match[2]}')
        expected = 4 if name == 'water' else 1
        if rc or len(valid) != expected:
            reason = f'{name} {size}: rc={rc}, {len(valid)}/{expected} valid rows; see {dest.name}/run.log'
            failures.append(reason)
            rows.append('FAILED ' + reason)
        (out / 'summary.txt').write_text('\n'.join(rows) + '\n')
    rows.append('4K skipped (optional).')
    result = 'PASS: all requested rows recorded' if not failures else 'FAILED: ' + '; '.join(failures)
    rows.append(result)
    (out / 'summary.txt').write_text('\n'.join(rows) + '\n')
    # The fresh measurement world is task-owned temporary input, not an archive.
    if not failures:
        shutil.rmtree(out / 'wide-world')
    args.task_out.mkdir(parents=True, exist_ok=True)
    (args.task_out / 'DONE').write_text(result + '\n')
    print(result, flush=True)
    return int(bool(failures))


if __name__ == '__main__':
    if sys.argv[1:2] == ['--bounded-exec']:
        # run-study selected this L3 on the execution host. Bound all renderer,
        # driver and simulation pools to this instance's two allocated CPUs.
        cpus = sorted(os.sched_getaffinity(0))[:2]
        os.sched_setaffinity(0, cpus)
        print(f'instance CPUs: {cpus}', file=sys.stderr, flush=True)
        os.execv(sys.argv[2], sys.argv[2:])
    raise SystemExit(main())
