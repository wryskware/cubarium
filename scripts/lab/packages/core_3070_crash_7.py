#!/usr/bin/env python3
"""CORE-3070 round 7: the strict single-exit WGSL, built in, on eidolon's RTX 3070.

Run only through labd. Round 6 (labd 1026-022949): the `strict` transform compiled all six
crashing entries plain; the app captures (round 5's binary, inline-only) still died 30-210 s
in, after the last water-shade log line. Round 7 made strict real (71e9336c), rewrote every
other struct-returning function with two returns that an entry reaches (5590ca75: rcSolidFace,
msShade, skFogSpan, mwMirror, mwTermsOf, rcReflectHit), and names each pipeline before the
driver compiles it (CUBARIUM_PIPELINE_TRACE=1, f2d9854f).

a. Probe, plain WGSL from the committed tree, cold (driver and app caches off), each entry the
   static audit marked, with compile ms; the ray-query modules (water-rtx, mesh-rtx) first:
   never probed before, and the app builds them after the frame starts.
b. Captures of the strict build, plain, CUBARIUM_PIPELINE_TRACE=1, driver and app caches ON in
   a job-local folder: a warm-up (water 1920x1080, cap 20 min; its wall time is a first launch
   on the 3070), then wide core 2560x720, water 1920x1080, water 2560x1440 (cap 10 min each).
   GPU frame ms by pass, card VRAM before and peak, the slowest pipeline creations, and for a
   crash the pipelines created but never finished (the trace's `create` lines with no `ok`).
A crash is a signal exit (rc < 0); a timeout (124) is no crash but no pass either.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
from core_3070_crash_4 import CAPTURES, SPEC, crashed, run_child  # noqa: E402
from core_3070_crash_5 import VramPeak  # noqa: E402

# (source, entry), most telling first: the never-probed ray-query water, round 6's six, the
# mesh ray-query shade, then the rest the audit marked (they compiled in round 2).
ENTRIES = [('water-rtx', 'waterScreen'), ('water-rtx', 'waterExtra'), ('water-rtx', 'waterShade'),
           ('core', 'refine'), ('core', 'primary'), ('water', 'waterScreen'), ('water', 'waterExtra'),
           ('shade', 'waterShade'), ('water', 'waterShade'),
           ('mesh-rtx', 'shade'), ('mesh-rtx', 'extra'), ('mesh-rtx', 'extraJob'),
           ('core', 'atmos'), ('shade', 'shade'), ('shade', 'extra'), ('shade', 'extraJob'),
           ('shade', 'waterExtra'), ('shade', 'waterScreen')]
# Round 6's `strict` transform, cold on the same card (b2), for the comparison.
ROUND6_STRICT_MS = {'core:refine': 30150, 'core:primary': 124328, 'water:waterScreen': 16555,
                    'water:waterExtra': 142553, 'shade:waterShade': 114208, 'water:waterShade': 110635}
PLAIN_CAP = 300
WARMUP_CAP = 20 * 60
CAPTURE_CAP = 10 * 60
PROBE_DEADLINE_S = 35 * 60  # a ends by then; b has its own caps


def verdict(rc):
    return ('COMPILES' if rc == 0 else 'no crash (timed out)' if rc == 124 else 'CRASH' if crashed(rc)
            else 'not run' if rc is None else f'rc {rc}')


def card_used():
    try:
        out = subprocess.run(['nvidia-smi', '--query-gpu=memory.used', '--format=csv,noheader,nounits'],
                             text=True, capture_output=True, timeout=10).stdout.split()
        return int(out[0])
    except (subprocess.SubprocessError, OSError, ValueError, IndexError):
        return -1


def trace_summary(log):
    """(pipelines created, the `create` lines with no `ok` after them, the five slowest `ok`s)."""
    pending, done = {}, []
    for line in log.splitlines():
        m = re.match(r'pipeline-trace: (create|ok) (.*?)(?: (\d+) ms)?$', line.strip())
        if not m:
            continue
        what = m.group(2)
        if m.group(1) == 'create':
            pending[what] = pending.get(what, 0) + 1
        else:
            pending[what] = pending.get(what, 0) - 1
            done.append((int(m.group(3) or 0), what))
    open_ = [w for w, n in pending.items() if n > 0]
    return len(done), open_, sorted(done, reverse=True)[:5]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--probe', type=Path, required=True)
    parser.add_argument('--fwc', type=Path, required=True, help="the strict build's free_water_capture")
    parser.add_argument('--tree', type=Path, required=True)
    parser.add_argument('--out', type=Path, required=True)
    parser.add_argument('--commit', required=True)
    parser.add_argument('--threads', type=int, default=8)
    parser.add_argument('--sha256', nargs=2, required=True, metavar=('PROBE', 'FWC'))
    args = parser.parse_args()
    begun = time.monotonic()
    elapsed = lambda: time.monotonic() - begun
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    tree, probe, fwc = args.tree.resolve(), args.probe.resolve(), args.fwc.resolve()
    for binary, sha in zip((probe, fwc), args.sha256):
        if hashlib.sha256(binary.read_bytes()).hexdigest() != sha:
            raise RuntimeError(f'staged {binary} differs from the compiled artifact')
    identity = subprocess.run(['nvidia-smi', '--query-gpu=name,driver_version,memory.total,memory.free,utilization.gpu', '--format=csv'],
                              text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=15)
    (out / 'gpu-identity.txt').write_text(identity.stdout)
    if identity.returncode or 'RTX 3070' not in identity.stdout:
        raise RuntimeError('expected eidolon RTX 3070; inspect gpu-identity.txt')
    threads = max(1, args.threads)
    cpus = sorted(os.sched_getaffinity(0))
    rows = [f'CORE-3070 round 7; strict build {args.commit}; {threads} threads asked (captures use them; '
            f'probes run one at a time so compile ms compare with round 6), {len(cpus)} CPUs in the job\'s affinity '
            f'({",".join(map(str, cpus))}).',
            identity.stdout.strip(),
            'rc -11 = SIGSEGV (crash), 124 = timed out, 0 = compiled, 1 = error. Probes: driver and app caches off.',
            '-- a. every audited entry, plain WGSL from the committed tree, cold',
            'label | source entry | rc | seconds | result | round 6 strict transform']
    summary = out / 'summary.txt'
    result = dict(commit=args.commit, threads=threads, cpus=cpus, a={}, b={})

    def write():
        summary.write_text('\n'.join(rows) + '\n')
        (out / 'result.json').write_text(json.dumps(result, indent=1) + '\n')

    write()
    base = dict(os.environ, CUBARIUM_THREADS=str(threads), FWC_THREADS=str(threads), RAYON_NUM_THREADS=str(threads),
                FWC_TIMING_ONLY='1', FWC_FOUND_TICKS='16', FWC_SEED='5')
    for key in list(base):
        if key.startswith(('FWC_', 'TLAS_CAPTURE', 'CUBARIUM_PIPELINE_CACHE', 'CUBARIUM_SERIAL', 'CUBARIUM_CORE_MODULES',
                           'CUBARIUM_SHADER_INLINE', 'CUBARIUM_PROBE_SOURCES', 'CUBARIUM_PIPELINE_TRACE', '__GL_SHADER_DISK_CACHE')) \
                and key not in {'FWC_THREADS', 'FWC_TIMING_ONLY', 'FWC_FOUND_TICKS', 'FWC_SEED'}:
            del base[key]
    bounded = lambda n: ['python3', str(tree / 'scripts/run-study.py'), '--slot', '0', '--',
                         'python3', str(Path(__file__).resolve()), '--bounded-exec', str(n)]

    # a. the audited entries, one compile each in its own child.
    for i, (source, entry) in enumerate(ENTRIES, 1):
        key, label = f'{source}:{entry}', f'a{i:02d}-{source}-{entry}'
        if elapsed() > PROBE_DEADLINE_S:
            rows.append(f'{label} | {source} {entry} | SKIPPED: probe deadline')
            result['a'][key] = dict(rc=None, ms=None)
            write()
            continue
        dest = out / 'modes' / label
        if dest.exists():
            shutil.rmtree(dest)
        dest.mkdir(parents=True)
        (dest / 'nv-cache').mkdir()
        env = dict(base, __GL_SHADER_DISK_CACHE='0', __GL_SHADER_DISK_CACHE_PATH=str(dest / 'nv-cache'),
                   CUBARIUM_PIPELINE_CACHE='', CUBARIUM_PIPELINE_TRACE='1')
        rc, secs = run_child(bounded(threads) + [str(probe), source, entry, 'wgsl', SPEC], tree, env, dest, PLAIN_CAP)
        log = (dest / 'run.log').read_text(errors='replace')
        ms = re.search(r'compiled \S+ in (\d+) ms', log)
        ms = int(ms.group(1)) if ms else None
        tail = '' if rc in (0, -11) or not log.strip() else log.strip().splitlines()[-1][:160]
        r6 = ROUND6_STRICT_MS.get(key)
        rows.append(f'{label} | {source} {entry} | {rc} | {secs:.0f} | {verdict(rc)}{f" in {ms} ms" if ms else ""}'
                    f'{f"; {tail}" if tail else ""} | {f"{r6} ms" if r6 else "-"}')
        result['a'][key] = dict(rc=rc, ms=ms, seconds=round(secs, 1), round6_strict_ms=r6)
        shutil.rmtree(dest / 'nv-cache', ignore_errors=True)
        write()
    a = result['a']
    bad = [k for k, v in a.items() if v['rc'] not in (0, None)]
    not_ok = ', '.join(f'{k} {verdict(a[k]["rc"])}' for k in bad)
    skipped = sum(v['rc'] is None for v in a.values())
    rows.append(f'a: {sum(v["rc"] == 0 for v in a.values())}/{len(a)} compile'
                + (f'; NOT: {not_ok}' if bad else '') + (f'; skipped {skipped}' if skipped else ''))
    write()

    # b. captures of the strict build, plain, traced, caches in one job-local folder.
    cache = out / 'b-cache'
    for sub in ('nv', 'app', 'xdg'):
        (cache / sub).mkdir(parents=True, exist_ok=True)
    rows.append('-- b. captures, the strict build plain (no CUBARIUM_CORE_MODULES), CUBARIUM_PIPELINE_TRACE=1; '
                'driver + app caches ON in b-cache/, warm-up first')
    write()

    def fwc_mode(label, config, save_dir, size, overrides, cap):
        dest = out / label
        if dest.exists():
            shutil.rmtree(dest)
        dest.mkdir(parents=True)
        env = dict(base, __GL_SHADER_DISK_CACHE='1', __GL_SHADER_DISK_CACHE_SKIP_CLEANUP='1',
                   __GL_SHADER_DISK_CACHE_SIZE=str(4 << 30), __GL_SHADER_DISK_CACHE_PATH=str(cache / 'nv'),
                   CUBARIUM_PIPELINE_CACHE=str(cache / 'app'), XDG_CACHE_HOME=str(cache / 'xdg'),
                   CUBARIUM_PIPELINE_TRACE='1')
        env.update(overrides)
        before = card_used()
        with VramPeak() as vram:
            rc, secs = run_child(bounded(threads) + [str(fwc), str(dest), str(config), str(save_dir), *size.split('x')],
                                 tree, env, dest, cap)
        lines = []
        if (dest / 'times.txt').exists():
            shutil.copyfile(dest / 'times.txt', out / f'times-{label}.txt')
            lines = [l for l in (dest / 'times.txt').read_text().splitlines() if l.startswith('time ')]
        log = (dest / 'run.log').read_text(errors='replace') if (dest / 'run.log').exists() else ''
        made, unfinished, slowest = trace_summary(log)
        traces = [l for l in log.splitlines() if l.startswith('pipeline-trace: ')]
        nv = sum(f.stat().st_size for f in (cache / 'nv').rglob('*') if f.is_file()) >> 20
        state = 'ok' if rc == 0 and lines else 'no time rows' if rc == 0 else verdict(rc)
        rows.append(f'{label}: rc {rc} ({state}), {secs:.0f} s wall, peak VRAM {vram.peak} MiB card '
                    f'({before} MiB before, +{vram.peak - before if before >= 0 else "?"}), {len(lines)} time rows, '
                    f'driver cache {nv} MiB, {made} pipelines created'
                    + ''.join(f'\n  {l}' for l in lines)
                    + ''.join(f'\n  slow: {ms} ms {what}' for ms, what in slowest if ms >= 1000)
                    + ('' if rc == 0 else
                       f'\n  last trace line: {traces[-1][:200] if traces else "(none)"}'
                       + ''.join(f'\n  created, never finished: {w[:200]}' for w in unfinished)
                       + ''.join(f'\n  log: {l[:200]}' for l in log.strip().splitlines()[-3:])))
        result['b'][label] = dict(rc=rc, wall_s=round(secs, 1), vram_peak_mib=vram.peak, vram_before_mib=before,
                                  times=lines, pipelines=made, unfinished=unfinished,
                                  last_trace=traces[-1] if traces else None, slowest=slowest)
        write()
        return rc

    water_1080 = [c for c in CAPTURES if c[0] == 'capture-water-1920x1080'][0]
    _, size, config, save, overrides = water_1080
    fwc_mode('warmup-water-1920x1080', tree / config, tree / 'inputs' / save, size, overrides, WARMUP_CAP)
    for label, size, config, save, overrides in CAPTURES:
        save_dir = out / 'wide-world' if save == 'wide-world' else tree / 'inputs' / save
        fwc_mode(label, tree / config, save_dir, size, overrides, CAPTURE_CAP)
    shutil.rmtree(out / 'wide-world', ignore_errors=True)
    shutil.rmtree(cache, ignore_errors=True)
    rows.append(f'DONE in {elapsed() / 60:.1f} min')
    write()
    (out / 'DONE').write_text('core-3070 round 7 done\n')
    print('\n'.join(rows), flush=True)
    return 0


if __name__ == '__main__':
    if sys.argv[1:2] == ['--bounded-exec']:
        n = int(sys.argv[2])
        cpus = sorted(os.sched_getaffinity(0))[:n]
        os.sched_setaffinity(0, cpus)
        print(f'instance CPUs: {cpus}', file=sys.stderr, flush=True)
        os.execv(sys.argv[3], sys.argv[3:])
    raise SystemExit(main())
