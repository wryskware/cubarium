#!/usr/bin/env python3
"""WATER-FIELDS dry/steady-rain base/tip/base timings; oracle uses M3's census runner.
Run under labd: run.py timing|oracle REPO OUT BASE TIP. OUT is labd's {out} (the run dir).
The timing-only Rust harness is identical in both source snapshots; inputs.json records its hash.
"""
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import statistics
import subprocess
import sys

CHECKPOINT = Path('/home/wrysk/wryskware/cubarium/runs/fauna-grow-3-2026-10-25/torus/seed1/full/main/s1/run/ckpt/m000090')
THREADS = 10
MINUTES = 30


def build(repo, out, arm, commit, example="water_fields_profile"):
    here = Path(__file__).resolve().parent
    cmd = [sys.executable, str(repo / 'scripts/lab/labkit/snaprun.py'), '--repo', str(repo),
           '--commit', commit, '--slots', '/build/labd/slots', '--slot-count', '4',
           '--seed', str(repo / 'target'), '--out', str(out / 'bin' / arm),
           '--artifact', f'{example}=release/examples/{example}', '--']
    cmd += ([sys.executable, str(here / 'build.py'), str(here / 'profile.rs')] if example == 'water_fields_profile' else
            ['nice', '-n', '19', 'cargo', 'build', '--release', '-p', 'cubarium', '--example', example, '-j', '2'])
    with (out / f'{arm}-build.log').open('w') as log:
        subprocess.run(cmd, check=True, stdout=log, stderr=subprocess.STDOUT,
                       env=os.environ | {'CARGO_BUILD_JOBS':'2'}, timeout=10800)
    return out / 'bin' / arm / f'artifact/{example}'


def timing(repo, out, base, tip):
    out.mkdir(parents=True, exist_ok=True)
    commits = {a: subprocess.check_output(['git','-C',str(repo),'rev-parse',c], text=True).strip()
               for a,c in [('base',base),('tip',tip)]}
    record = dict(commits=commits, checkpoint=str(CHECKPOINT), threads=THREADS, minutes=MINUTES,
                  harness_sha256=hashlib.sha256(Path(__file__).with_name('profile.rs').read_bytes()).hexdigest(),
                  checkpoint_hashes={p.name:hashlib.sha256(p.read_bytes()).hexdigest() for p in CHECKPOINT.iterdir() if p.is_file()},
                  order=['base1','tip','base2'], pass_criteria='Read tick/reflex/roam outside base1-base2 spread; behaviour differences are intended, not an equality gate.')
    (out/'inputs.json').write_text(json.dumps(record, indent=2)+'\n')
    bins = {a:build(repo,out,a,c) for a,c in commits.items()}
    # Session save names, links only: the checkpoint itself stays untouched.
    save = out/'save'
    save.mkdir(exist_ok=True)
    for src,dst in [('world.bin','world-1.voxel'),('flora.bin','flora-1.bin'),('fauna.bin','fauna-1.bin')]:
        (save/dst).symlink_to(CHECKPOINT/src)
    comparison = {}
    for weather in ['dry','steady']:
        arms = {}
        for arm in record['order']:
            folder = out/weather/arm
            folder.mkdir(parents=True)
            binary = bins['base' if arm.startswith('base') else 'tip']
            cmd = [sys.executable,str(repo/'scripts/run-study.py'),'--slot','0','--',str(binary),
                   f'save={save}',f'threads={THREADS}',f'minutes={MINUTES}',f'rain={weather}',f'checkpoint={folder}/checkpoint']
            (folder/'command.json').write_text(json.dumps(cmd)+'\n')
            affinity = []
            with (folder/'profile.jsonl').open('w') as stdout, (folder/'err.log').open('w') as stderr:
                proc = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=stderr, text=True)
                try:
                    for line in proc.stdout:
                        stdout.write(line)
                        stdout.flush()
                        if line.startswith('{'):
                            allowed = os.sched_getaffinity(proc.pid)
                            tasks = {t.name:sorted(os.sched_getaffinity(int(t.name))) for t in Path(f'/proc/{proc.pid}/task').iterdir() if t.exists()}
                            assert len(allowed) >= THREADS and all(set(c) <= allowed for c in tasks.values()), 'thread escaped L3 placement'
                            affinity.append(tasks)
                    assert proc.wait(timeout=60) == 0, f'{weather}/{arm}: failed'
                finally:
                    if proc.poll() is None:
                        proc.kill()
                        proc.wait()
            (folder/'affinity.json').write_text(json.dumps(affinity)+'\n')
            rows = [json.loads(l) for l in (folder/'profile.jsonl').read_text().splitlines() if l.startswith('{')]
            windows = [r for r in rows if r['kind']=='window']
            assert len(windows)==MINUTES, f'{arm}/{weather}: incomplete measurement'
            arms[arm] = dict(tick_ms=statistics.mean(r['tick_ms'] for r in windows),
                phases={k:statistics.mean(r['phases'][k] for r in windows) for k in windows[0]['phases']},
                rules={k:statistics.mean(r['rules'][k][0] for r in windows) for k in windows[0]['rules']})
        comparison[weather] = dict(arms=arms, tick_delta_ms=arms['tip']['tick_ms']-(arms['base1']['tick_ms']+arms['base2']['tick_ms'])/2,
            base_spread_ms=abs(arms['base1']['tick_ms']-arms['base2']['tick_ms']))
        (out/'comparison.json').write_text(json.dumps(comparison,indent=2)+'\n')
    (out/'WATER-FIELDS-TIMING-DONE').write_text('Read comparison.json, */*/profile.jsonl and */*/err.log. Compare against base spread; no minimum speedup gate.\n')


def oracle(repo,out,_base,tip):
    # Reuse the prior stage's build and census exactly, with this stage's marker/readout.
    spec = importlib.util.spec_from_file_location('fm3',repo/'scripts/studies/fauna-maps-3/run.py')
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    mod.THREADS = THREADS
    mod.build = lambda repo,out,arm,commit: build(repo,out,arm,commit,'voxel_census')
    mod.oracle(repo,out,tip)
    value = json.loads((out/'oracle.json').read_text())
    lines = (out/'seed1/oracle/err.log').read_text().splitlines()
    value['water_choice'] = value['rows'].get('water_choice')
    value['exact_rows_differences'] = sum(v['differences'] for k,v in value['rows'].items() if k not in ('water_choice','wade_mask_age'))
    value['water_walk_gap'] = [l for l in lines if l.startswith('oracle-water:')][-1:]
    (out/'oracle.json').write_text(json.dumps(value,indent=2)+'\n')
    (out/'FM3-DONE').unlink()
    (out/'WATER-FIELDS-ORACLE-DONE').write_text('Read oracle.json water_choice and water_walk_gap: differences expected; positive old_minus_new_steps means a shorter new walk.\n')


def submit_fork(repo,out,base,tip):
    """Avoid ab's implicit builds (daemon-wide job count): supply two exact -j2 binaries."""
    out.mkdir(parents=True,exist_ok=True)
    bins = {a:build(repo,out,a,c,'voxel_census') for a,c in [('base',base),('tip',tip)]}
    fork_out = out.parent.parent/'ecology'
    fork_out.mkdir(parents=True,exist_ok=True)
    marker = fork_out/'WATER-FIELDS-ECOLOGY-DONE'
    if not marker.is_symlink():
        marker.symlink_to('DONE')
    spec = dict(kind='ab',name='water-fields-ecology',config_path='config/desktop/terrarium-wide.toml',
        hours=2,threads=3,seeds='1-2',segment_min=20,est_h=2.5,early_read=False,
        expect=['fauna.maps.water_fields','fauna.maps.water_film_every_s'],
        expect_metric=['eggs_laid_ripple-snail','founders_ripple-snail'],
        start_library=dict(ages=[240,720]),out=str(fork_out),
        arms={a:dict(tree=str(repo),commit=c,bin=str(bins[a])) for a,c in [('base',base),('tip',tip)]})
    path = out/'ecology.json'
    path.write_text(json.dumps(spec,indent=2)+'\n')
    # Submit only. The daemon owns the fork, staged liveness and final marker.
    result = subprocess.run([str(repo/'scripts/lab/lab'),'submit',str(path)],check=True,text=True,capture_output=True)
    (out/'ecology-job.txt').write_text(result.stdout+result.stderr)
    (out/'WATER-FIELDS-ECOLOGY-SUBMITTED').write_text(result.stdout)
    print(result.stdout,flush=True)


if __name__=='__main__':
    mode,repo,out,base,tip = sys.argv[1:]
    try:
        {'timing':timing,'oracle':oracle,'ecology':submit_fork}[mode](Path(repo),Path(out),base,tip)
    except Exception as error:
        Path(out).mkdir(parents=True,exist_ok=True)
        (Path(out)/f'WATER-FIELDS-{mode.upper()}-FAILED').write_text(repr(error)+'\n')
        raise
