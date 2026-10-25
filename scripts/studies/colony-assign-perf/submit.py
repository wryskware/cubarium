"""Submit pinned verification and CPU probe jobs by adapting prior labd specs via resub.py."""
import json
from pathlib import Path
import runpy
import subprocess
import sys

repo = Path('/home/wrysk/wryskware/cubarium')
tree = repo / '.claude/worktrees/colony-assign-perf'
out = repo / 'runs/colony-assign-perf-2026-10-23'
here = Path(__file__).resolve().parent
sha = subprocess.check_output(['git', '-C', str(tree), 'rev-parse', 'HEAD'], text=True).strip()
runner = here / 'runner.py'
compare = here / 'compare.py'
base = repo / 'runs/wrap-app-3-2026-10-23/run'
torus = tree / 'config/desktop/terrarium-512.toml'
ring = tree / 'config/desktop/terrarium-wide.toml'
study = tree / 'scripts/run-study.py'
original_run = subprocess.run
jobs = {}
(out / 'specs').mkdir(parents=True, exist_ok=True)


def adapt(command, *args, **kwargs):
    if isinstance(command, list) and command[:2] == [str(repo / 'scripts/lab/lab'), 'submit']:
        path = Path(command[2])
        original = json.loads(path.read_text())
        spec = dict(kind='command', name=original['name'], hosts=['eidolon'], gpu=False,
                    threads=24, l3=False, mem_gb=40, rlimit_as_gb=44, est_h=1.5, timeout_h=3.5, priority=1,
                    out=str(out),
                    binary=dict(tree=str(tree), commit=sha, name='colony_tick_probe', package='cubarium-session',
                                example='colony_tick_probe', features=['profile'], dirty=False, pinned=True),
                    argv=['python3', '{job}/inputs/runner.py', '--bin', '{bin}', '--study', '{job}/inputs/run-study.py',
                          '--compare', '{job}/inputs/compare.py',
                          '--base-torus', '{job}/inputs/base-torus.jsonl', '--base-ring', '{job}/inputs/base-ring.jsonl',
                          '--out', '{out}', '--torus-config', '{job}/inputs/terrarium-512.toml',
                          '--ring-config', '{job}/inputs/terrarium-wide.toml',
                          '--ticks', '2500', '--wall-s', '7200', '--threads', '12'],
                    files={str(p): '{job}/inputs/' + p.name for p in [runner, compare, torus, ring, study]},
                    done_marker='DONE', fail_marker='FAILED')
        spec['files'].update({str(base / arm / 'probe.jsonl'): '{job}/inputs/base-' + arm + '.jsonl' for arm in ['torus', 'ring']})
        path.write_text(json.dumps(spec, indent=2) + '\n')
        (out / 'specs' / 'probe.json').write_text(path.read_text())
        response = original_run(command, *args, **kwargs)
        if response.returncode:
            raise RuntimeError(response.stderr)
        jobs['probe'] = response.stdout.strip().splitlines()[-1]
        return response
    return original_run(command, *args, **kwargs)


subprocess.run = adapt
sys.argv = ['resub.py', sha, '1023-132142-wrap-app-3-ticks-bcc4', 'colony-assign-perf-probe']
try:
    runpy.run_path('/home/wrysk/.claude/jobs/56b379dc/tmp/resub.py', run_name='__main__')
finally:
    subprocess.run = original_run
# One Cargo lease runs tests and both checks in sequence: no overlapping task-owned builds.
def verify(command, *args, **kwargs):
    if isinstance(command, list) and command[:2] == [str(repo / 'scripts/lab/lab'), 'submit']:
        path = Path(command[2])
        spec = json.loads(path.read_text())
        spec.update(repo=str(tree), threads=4, hosts=['desktop'], gpu=False,
                    out=str(out / 'verify'), timeout_h=1.5, est_h=0.3,
                    command=['cargo', '--config',
                             'alias.colony-perf-verify="!bash scripts/studies/colony-assign-perf/checks.sh"',
                             'colony-perf-verify'])
        path.write_text(json.dumps(spec, indent=2) + '\n')
        (out / 'specs' / 'verify.json').write_text(path.read_text())
        response = original_run(command, *args, **kwargs)
        if response.returncode:
            raise RuntimeError(response.stderr)
        jobs['verify'] = response.stdout.strip().splitlines()[-1]
        return response
    return original_run(command, *args, **kwargs)

subprocess.run = verify
sys.argv = ['resub.py', sha, '1023-134716-fprof-check-ws-a61e', 'colony-assign-perf-verify']
try:
    runpy.run_path('/home/wrysk/.claude/jobs/56b379dc/tmp/resub.py', run_name='__main__')
finally:
    subprocess.run = original_run
(out / 'jobs.json').write_text(json.dumps(dict(commit=sha, tree=str(tree), jobs=jobs,
    folder=str(out), marker=str(out / 'run/DONE')), indent=2) + '\n')
print(json.dumps(jobs))
