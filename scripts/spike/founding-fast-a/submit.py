#!/usr/bin/env python3
"""Prepare/submit via the mandated old-spec copier; no client waits or polling.

  python3 scripts/spike/founding-fast-a/submit.py COMMIT --mode checks --submit
  python3 scripts/spike/founding-fast-a/submit.py COMMIT --mode verify --submit
  python3 scripts/spike/founding-fast-a/submit.py COMMIT --mode profile --submit
Without --submit, writes concrete specs and source archives only.
"""
import argparse
import hashlib
import json
from pathlib import Path
import runpy
import subprocess
import sys

REPO = Path('/home/wrysk/wryskware/cubarium')
COPIER = '/home/wrysk/.claude/jobs/56b379dc/tmp/resub.py'
EXCLUDES = ('art', 'design', 'captures', 'runs', 'graft', 'docs', 'spikes', 'assets/atelier', 'assets/voxel-textures')


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('commit')
    p.add_argument('--base', default='main')
    p.add_argument('--mode', choices=('checks', 'verify', 'profile', 'all'), default='all')
    p.add_argument('--submit', action='store_true')
    p.add_argument('--name', default='founding-fast-a')
    p.add_argument('--checks-script', type=Path)
    a = p.parse_args()
    tree = Path(__file__).resolve().parents[3]
    scripts = tree / 'scripts/spike/founding-fast-a'
    out = REPO / 'runs' / f'{a.name}-2026-10-23'
    checks = a.checks_script or scripts / 'checks.sh'
    (out / 'specs').mkdir(parents=True, exist_ok=True)
    (out / 'inputs').mkdir(exist_ok=True)
    original_run = subprocess.run

    def git(*args):
        return subprocess.check_output(['git', '-C', str(tree), *args], text=True).strip()

    sha = git('rev-parse', '--verify', a.commit + '^{commit}')
    base = git('rev-parse', '--verify', a.base + '^{commit}')
    if git('rev-parse', 'HEAD') != sha:
        raise SystemExit('requested tip must match the submitting worktree HEAD')
    if base == sha and a.mode in ('all', 'verify'):
        raise SystemExit('base and tip commits are identical')

    def archive(commit, arm):
        dest = out / 'inputs' / f'{arm}-{commit}.tar.gz'
        if not dest.exists():
            original_run(['git', '-C', str(tree), 'archive', '--format=tar.gz', '-o', str(dest),
                          commit, '--', '.', *[':(exclude)' + d for d in EXCLUDES]], check=True)
        return dest

    sources = {}
    if a.mode in ('verify', 'all'):
        sources['base'] = archive(base, 'base')
    if a.mode in ('verify', 'profile', 'all'):
        sources['tip'] = archive(sha, 'tip')
    config = out / 'inputs/terrarium-wide.toml'
    config.write_bytes(subprocess.check_output(['git', '-C', str(tree), 'show', sha + ':config/desktop/terrarium-wide.toml']))
    jobs, prepared = {}, {}

    def adapt(command, *args, **kwargs):
        if not (isinstance(command, list) and command[:2] == [str(REPO / 'scripts/lab/lab'), 'submit']):
            return original_run(command, *args, **kwargs)
        path = Path(command[2])
        original = json.loads(path.read_text())
        name = original['name']
        common = dict(kind='command', name=name, hosts=['desktop'], gpu=False, threads=4,
                      mem_gb=24, l3=False, priority=10, est_h=1.0, timeout_h=3,
                      env={'CARGO_BUILD_JOBS': '4'})
        if name.endswith('-checks'):
            spec = common | dict(quick=True, mem_gb=12, est_h=.2, timeout_h=.25,
                out=str(out / 'checks'),
                argv=['python3', '{lab}/snaprun.py', '--repo', str(tree), '--commit', sha,
                      '--slots', '/build/labd/slots', '--seed', str(tree / 'target'), '--profile', 'debug',
                      '--out', '{out}/verification', '--', 'bash', str(checks), '{out}/verification'],
                files={str(checks): '{job}/inputs/checks.sh'},
                done_marker='verification/DONE')
            key = 'checks'
        elif name.endswith('-parity'):
            files = [scripts / n for n in ('verify.py', 'verify-build.sh', 'run.sh', 'compare.py')]
            files += list(sources.values())
            spec = common | dict(out=str(out / 'parity'),
                argv=['python3', str(scripts / 'verify.py'), '--out', '{out}/measurement',
                      '--snaprun', '{lab}/snaprun.py', '--base', base, '--tip', sha,
                      '--base-source', str(sources['base']), '--tip-source', str(sources['tip']),
                      '--build-script', str(scripts / 'verify-build.sh'), '--runner', str(scripts / 'run.sh')],
                files={str(f): '{job}/inputs/' + f.name for f in files}, done_marker='measurement/DONE')
            key = 'parity'
        else:
            size = '1024' if name.endswith('1024') else '512'
            memory = 40 if size == '1024' else 20
            runner, build = scripts / 'profile.py', scripts / 'profile-build.sh'
            study = tree / 'scripts/run-study.py'
            files = [runner, build, config, study, sources['tip']]
            spec = common | dict(hosts=['eidolon'], threads=12, l3=True, mem_gb=memory,
                rlimit_as_gb=memory, est_h=.5 if size == '512' else 1, timeout_h=2.5,
                priority=1 if size == '512' else 0, out=str(out / size),
                argv=['python3', str(runner), '--out', '{out}/measurement',
                      '--source', str(sources['tip']), '--snaprun', '{lab}/snaprun.py',
                      '--build-script', str(build), '--config', str(config), '--study', str(study),
                      '--commit', sha, '--size', f'{size}x128x{size}', '--slot', '0' if size == '512' else '1',
                      '--memory', str(memory)],
                files={str(f): '{job}/inputs/' + f.name for f in files}, done_marker='measurement/DONE',
                stop=[dict(hook=str(runner), every_min=1e-9)])
            key = size
        path.write_text(json.dumps(spec, indent=2) + '\n')
        spec_dest = out / 'specs' / (key + '.json')
        spec_dest.write_text(path.read_text())
        prepared[key] = str(spec_dest)
        if not a.submit:
            return subprocess.CompletedProcess(command, 0, stdout='prepared:' + key, stderr='')
        response = original_run(command, *args, **kwargs)
        if response.returncode:
            raise RuntimeError(response.stderr)
        job = response.stdout.strip().splitlines()[-1]
        jobs[key] = job
        return response

    pairs = []
    if a.mode in ('checks', 'all'):
        pairs += ['1023-084643-wrap-core-merge-check-ws-ae3f', f'{a.name}-checks']
    if a.mode in ('verify', 'all'):
        pairs += ['1023-071701-wrap-core-strip-parity-9a46', f'{a.name}-parity']
    if a.mode in ('profile', 'all'):
        pairs += ['1023-063959-sim-size-fix-512-7a1a', f'{a.name}-512',
                  '1023-063959-sim-size-fix-1024-3ede', f'{a.name}-1024']
    subprocess.run = adapt
    saved_argv = sys.argv
    sys.argv = ['resub.py', sha, *pairs]
    try:
        runpy.run_path(COPIER, run_name='__main__')
    finally:
        subprocess.run = original_run
        sys.argv = saved_argv
    manifest = dict(commit=sha, base=base, tree=str(tree), submitted=a.submit, jobs=jobs, specs=prepared,
        sources={arm: dict(path=str(path), sha256=hashlib.sha256(path.read_bytes()).hexdigest()) for arm, path in sources.items()},
        folder=str(out), read_when_done=['checks/run/verification/DONE', 'parity/run/measurement/DONE',
            'parity/run/measurement/evidence/report.txt', '512/run/measurement/result.json',
            '1024/run/measurement/result.json', 'report.txt', 'table.json', 'DONE'],
        completion='No client wait or status query. Profile file hook reduces fetched measurement results.')
    (out / f'jobs-{a.mode}.json').write_text(json.dumps(manifest, indent=2) + '\n')


if __name__ == '__main__':
    main()
