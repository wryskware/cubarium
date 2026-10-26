#!/usr/bin/env python3
"""WARM-PROGRESS: isolated prebuild, then cold/warm Hosted first-frame probes."""
import argparse
import json
import os
from pathlib import Path
import subprocess

MAIN = Path('/home/wrysk/wryskware/cubarium')
OUT = MAIN / 'runs/warm-progress-2026-10-25'
CACHE = Path('/build/labd/warm-progress-2026-10-25')


def run(argv, *, cwd=None, env=None, log=None, seconds=1800):
    print('+', ' '.join(map(str, argv)), flush=True)
    with open(log, 'w') if log else open(os.devnull, 'w') as stream:
        subprocess.run(list(map(str, argv)), cwd=cwd, env=env, check=True,
                       timeout=seconds, stdout=stream if log else None,
                       stderr=subprocess.STDOUT if log else None)


def prebuild(source, commit):
    OUT.mkdir(parents=True, exist_ok=True)
    run(['python3', source / 'scripts/lab/labkit/snaprun.py', '--repo', source,
         '--commit', commit, '--slots', CACHE / 'slots', '--slot-count', '1',
         '--slot-wait-s', '0', '--seed', source / 'target', '--out', CACHE,
         '--artifact', 'warm_progress_probe=release/examples/warm_progress_probe',
         '--', 'cargo', 'build', '-j', '4', '--release', '-p', 'cubarium',
         '--features', 'rtx', '--example', 'warm_progress_probe'],
        log=OUT / 'build.log', seconds=3600)
    (OUT / 'inputs.json').write_text(json.dumps({'commit': commit, 'size': [160, 90],
        'path': 'WorldRenderer uses this same Hosted + Session hook; free camera enabled',
        'caches': 'new task-owned directories; cold and warm in separate processes'}, indent=2) + '\n')


def gpu(source, task_out):
    timings = []
    for name, config, save in [
        ('strip', MAIN / 'runs/free-water-2026-10-23/fw-config.toml',
         MAIN / 'runs/free-water-2026-10-23/world'),
        ('torus512', source / 'config/desktop/terrarium-512.toml',
         MAIN / 'runs/wrap-core-2026-10-23/torus512/save'),
    ]:
        cache = OUT / 'cache' / name
        # Never clear a cache: an existing directory means this is not a cold run.
        cache.mkdir(parents=True, exist_ok=False)
        pipeline, driver, xdg = [cache / p for p in ('pipelines', 'driver', 'xdg')]
        for path in (pipeline, driver, xdg):
            path.mkdir()
        env = os.environ | {'CUBARIUM_PIPELINE_CACHE': str(pipeline),
            '__GL_SHADER_DISK_CACHE_PATH': str(driver), 'XDG_CACHE_HOME': str(xdg),
            'RAYON_NUM_THREADS': '4', 'CUBARIUM_TIMING': '1'}
        for temperature in ('cold', 'warm'):
            child = OUT / name / temperature
            child.mkdir(parents=True, exist_ok=False)
            run([source / 'scripts/run-study.py', '--slot', '1', '--',
                 CACHE / 'artifact/warm_progress_probe', child, config, save, MAIN, pipeline],
                cwd=source, env=env, log=child / 'run.log', seconds=600)
            if not (child / 'DONE').is_file():
                raise RuntimeError(f'missing completion marker: {child}')
            timings.append(f'{name} {temperature}: {(child / "timings.txt").read_text().strip()}')
    (OUT / 'timings.txt').write_text('\n'.join(timings) + '\n')
    (OUT / 'DONE').write_text('Read strip/{cold,warm}/progress.tsv and torus512/{cold,warm}/progress.tsv; timings.txt.\n')
    task_out.mkdir(parents=True, exist_ok=True)
    (task_out / 'DONE').write_text(f'Complete: {OUT}\n')


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('phase', choices=('prebuild', 'gpu'))
    p.add_argument('--source', type=Path, required=True)
    p.add_argument('--commit')
    p.add_argument('--task-out', type=Path)
    a = p.parse_args()
    if a.phase == 'prebuild':
        prebuild(a.source, a.commit)
    else:
        try:
            gpu(a.source, a.task_out)
        except Exception as e:
            OUT.mkdir(parents=True, exist_ok=True)
            (OUT / 'FAILED').write_text(f'{type(e).__name__}: {e}\n')
            raise


if __name__ == '__main__':
    main()
