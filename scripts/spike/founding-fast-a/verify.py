#!/usr/bin/env python3
"""Labd-only driver: serialized instrumented builds and byte parity, no job queries."""
import argparse
import fcntl
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys


def main():
    p = argparse.ArgumentParser(description=__doc__)
    for name in ('out', 'snaprun', 'base-source', 'tip-source', 'build-script', 'runner'):
        p.add_argument('--' + name, type=Path, required=True)
    for name in ('base', 'tip'):
        p.add_argument('--' + name, required=True)
    a = p.parse_args()
    a.out.mkdir(parents=True, exist_ok=True)
    result = dict(base=a.base, tip=a.tip, complete=False, binaries={}, source_archives={})
    try:
        # This driver is desktop-only; {lab} names repo scripts, not the build cache.
        root = Path('/build/labd').resolve(strict=True)
        trees = root / 'founding-fast-a-instrumented-trees' / a.tip[:16]
        result['build_root'] = str(root)
        with (root / 'founding-fast-a-build.lock').open('w') as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            for arm, sha, source in (('base', a.base, a.base_source), ('tip', a.tip, a.tip_source)):
                build_out = a.out / 'builds' / arm
                build_out.mkdir(parents=True, exist_ok=True)
                result['source_archives'][arm] = dict(commit=sha, sha256=hashlib.sha256(source.read_bytes()).hexdigest())
                binary = build_out / 'artifact' / 'voxel_census'
                command = [sys.executable, str(a.snaprun), '--commit', sha, '--source-tar', str(source),
                           '--trees', str(trees), '--target-dir', str(root / 'target'),
                           '--profile', 'release', '--artifact', 'voxel_census=release/examples/voxel_census',
                           '--out', str(build_out), '--', 'bash', str(a.build_script), str(build_out)]
                with (build_out / 'snaprun.log').open('w') as log:
                    subprocess.run(command, stdout=log, stderr=log, check=True,
                                   env=os.environ | {'CARGO_BUILD_JOBS': '4'})
                result['binaries'][arm] = dict(path=str(binary), sha256=hashlib.sha256(binary.read_bytes()).hexdigest())
            hooks = [json.loads((a.out / 'builds' / arm / 'instrumentation.json').read_text()) for arm in ('base', 'tip')]
            if hooks[0]['hook_sha256'] != hooks[1]['hook_sha256']:
                raise RuntimeError('measurement instrumentation differs between arms')
        a.tree = trees / a.tip[:16]
        config_hashes = {}
        for path in ('config/desktop/terrarium.toml', 'config/desktop/terrarium-d72.toml',
                     'config/desktop/terrarium-d96.toml', 'config/desktop/terrarium-wide.toml',
                     'config/desktop/voxel.toml', 'config/tachyon/voxel.toml', 'config/desktop/terrarium-512.toml'):
            hashes = [hashlib.sha256((trees / sha[:16] / path).read_bytes()).hexdigest()
                      for sha in (a.base, a.tip)]
            if hashes[0] != hashes[1]:
                raise RuntimeError(f'base/tip configs differ: {path}')
            config_hashes[path] = hashes[0]
        result['config_sha256'] = config_hashes
        command = ['bash', str(a.runner), result['binaries']['base']['path'], result['binaries']['tip']['path'],
                   str(a.out / 'evidence'), str(a.tree)]
        result['rc'] = subprocess.run(command).returncode
        result['complete'] = result['rc'] == 0
    except Exception as error:
        result['error'] = str(error)
    (a.out / 'result.json').write_text(json.dumps(result, indent=2) + '\n')
    (a.out / 'DONE').write_text(f"complete={result['complete']}; read result.json and evidence/report.txt\n")
    return 0 if result['complete'] else 1


if __name__ == '__main__':
    sys.exit(main())
