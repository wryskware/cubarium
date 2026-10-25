#!/usr/bin/env python3
"""CPU-only labd prebuild, in exact-commit snapshots; never writes game/bin."""
import argparse
import json
from pathlib import Path
import subprocess


def run(argv, **kw):
    print('+', ' '.join(map(str, argv)), flush=True)
    subprocess.run(list(map(str, argv)), check=True, timeout=270, **kw)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('root', type=Path)
    p.add_argument('out', type=Path)
    p.add_argument('baseline')
    p.add_argument('tip')
    p.add_argument('lane', choices=['5080', '5090'])
    p.add_argument('--inside', choices=['base', 'tip'])
    a = p.parse_args()
    build = a.out / 'build' / a.lane
    build.mkdir(parents=True, exist_ok=True)
    if a.inside:
        arm = a.inside
        if arm == 'tip' and a.lane == '5080':
            for name, cmd in [
                ('workspace', ['cargo', 'check', '--workspace', '--all-targets']),
                ('rtx', ['cargo', 'check', '-p', 'cubarium', '--features', 'rtx', '--all-targets']),
            ]:
                with (build / f'check-{name}.log').open('w') as f:
                    run(cmd, stdout=f, stderr=subprocess.STDOUT)
        packages = ['-p', 'cubarium'] + (['-p', 'cubarium-gpu'] if arm == 'tip' else [])
        with (build / f'{arm}-binaries.json').open('w') as f:
            run(['cargo', 'nextest', 'list', '--lib', *packages, '--features', 'cubarium/rtx',
                 '--list-type', 'binaries-only', '--message-format', 'json'], stdout=f)
        with (build / f'{arm}-cargo.json').open('w') as f:
            run(['cargo', 'metadata', '--format-version', '1'], stdout=f)
        (build / f'{arm}-tree.txt').write_text(str(Path.cwd()) + '\n')
        return
    for arm, commit in [('base', a.baseline), ('tip', a.tip)]:
        # Managed per-commit trees cannot be reset underneath the pending GPU phase.
        # snaprun seeds via btrfs snapshot; GPU execution later reacquires its tree lock.
        cmd = ['python3', a.root / 'scripts/lab/labkit/snaprun.py', '--repo', a.root,
               '--commit', commit, '--trees', '/build/labd/trees', '--seed', a.root / 'target',
               '--profile', 'debug', '--out', build / arm, '--', 'python3',
               a.root / 'scripts/studies/strip-lazy/prebuild.py', a.root, a.out,
               a.baseline, a.tip, a.lane, '--inside', arm]
        # Each Cargo subprocess above has its own 270s bound. This is a queued job,
        # not an interactive tool call; snapshot seeding and the four steps may take longer.
        subprocess.run(list(map(str, cmd)), check=True)
    (build / 'commits.json').write_text(json.dumps(dict(main='f47a378b8a6b26cac83d54a0a2e66caba4008091', baseline=a.baseline, tip=a.tip), indent=2) + '\n')


if __name__ == '__main__':
    main()
