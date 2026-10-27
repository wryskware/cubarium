#!/usr/bin/env python3
"""CORE-3070 round 6: test "a called function returns from inside a loop" without confounds,
compile the six crashing entries from the single-exit rewrite as plain WGSL, then the three
captures with a warm driver cache.

Run only through labd. Round 5 (labd 1026-013029): inline-only {rcFirst, rcProbeAt,
rcProbeFrom, rcWaterWalk} compiles all six, slowly. spirv-reduce (core-3070-reduce) kept a
struct-returning function whose loop returns its struct from inside the loop. Round 4's x5
(rcFirst single exit) left rcProbeAt/rcProbeFrom calls, so it never tested the idea.

Probe sources (`core_3070_crash_6_sources.py`; BASE = today's WGSL, the REWRITE = this
commit's built-in WGSL, every function the six reach that returned from inside a loop now
breaking out to one return after it): base, first, probes, rest, walk-strict, strict.

a. confound-free (each a control from BASE, then the same module with the one trigger left a
   call rewritten): refine inline-only {rcProbeAt, rcProbeFrom}, BASE then `first`; refine
   inline-only {rcFirst}, BASE then `probes`; waterScreen inline-only {rcFirst}, BASE then
   `rest`, then `walk-strict` (rcWaterWalk returns from no loop: its guard returns gone).
b. the six entries from the REWRITE, plain WGSL (no inlining), cold, with compile times; any
   that crash again from `strict` (rcProbeAt, rcProbeFrom, rcWaterWalk wholly single exit).
c. captures with the path that compiles all six (the REWRITE's binary, plain, when b
   compiled 6/6; else round 5's binary with inline-only): driver disk cache and app pipeline
   cache ON in one job-local folder, a warm-up run first (the water capture at 1920x1080;
   its wall time is a first launch on the 3070), then the timed captures (wide core 2560x720,
   water 1920x1080, water 2560x1440): GPU frame ms by pass, peak VRAM.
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

ENTRIES = [('core', 'refine'), ('core', 'primary'), ('water', 'waterScreen'), ('water', 'waterExtra'),
           ('shade', 'waterShade'), ('water', 'waterShade')]
# (label, source, entry, variant, module, what the hypothesis predicts)
HYPOTHESIS = [
    ('a1-refine-base-probes-inlined', 'core', 'refine', 'base', 'inline-only:rcProbeAt,rcProbeFrom', 'crash (control: rcFirst a call)'),
    ('a2-refine-first-probes-inlined', 'core', 'refine', 'first', 'inline-only:rcProbeAt,rcProbeFrom', 'compiles (rcFirst single exit)'),
    ('a3-refine-base-first-inlined', 'core', 'refine', 'base', 'inline-only:rcFirst', 'crash (control: probes calls)'),
    ('a4-refine-probes-first-inlined', 'core', 'refine', 'probes', 'inline-only:rcFirst', 'compiles (rcProbeAt single exit)'),
    ('a5-screen-base-first-inlined', 'water', 'waterScreen', 'base', 'inline-only:rcFirst', 'crash (control: rcWaterWalk a call)'),
    ('a6-screen-rest-first-inlined', 'water', 'waterScreen', 'rest', 'inline-only:rcFirst', 'compiles (no in-loop return left)'),
    ('a7-screen-walkstrict-first-inlined', 'water', 'waterScreen', 'walk-strict', 'inline-only:rcFirst', '? (rcWaterWalk without guard returns)'),
]
SEARCH_CAP = 180
PLAIN_CAP = 300
WARMUP_CAP = 20 * 60
CAPTURE_CAP = 10 * 60
PROBE_DEADLINE_S = 50 * 60  # a and b end by then; c has its own caps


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


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--probe', type=Path, required=True)
    parser.add_argument('--fwc', type=Path, required=True, help="the rewrite's free_water_capture")
    parser.add_argument('--fwc-base', type=Path, required=True, help="round 5's (today's WGSL), for inline-only")
    parser.add_argument('--sources', type=Path, required=True)
    parser.add_argument('--tree', type=Path, required=True)
    parser.add_argument('--out', type=Path, required=True)
    parser.add_argument('--commit', required=True)
    parser.add_argument('--base-commit', required=True)
    parser.add_argument('--threads', type=int, default=2)
    parser.add_argument('--sha256', nargs=3, required=True, metavar=('PROBE', 'FWC', 'FWC_BASE'))
    args = parser.parse_args()
    begun = time.monotonic()
    elapsed = lambda: time.monotonic() - begun
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    tree, probe, sources = args.tree.resolve(), args.probe.resolve(), args.sources.resolve()
    fwc, fwc_base = args.fwc.resolve(), args.fwc_base.resolve()
    for binary, sha in zip((probe, fwc, fwc_base), args.sha256):
        if hashlib.sha256(binary.read_bytes()).hexdigest() != sha:
            raise RuntimeError(f'staged {binary} differs from the compiled artifact')
    identity = subprocess.run(['nvidia-smi', '--query-gpu=name,driver_version,memory.total,memory.free,utilization.gpu', '--format=csv'],
                              text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=15)
    (out / 'gpu-identity.txt').write_text(identity.stdout)
    if identity.returncode or 'RTX 3070' not in identity.stdout:
        raise RuntimeError('expected eidolon RTX 3070; inspect gpu-identity.txt')
    threads = max(1, args.threads)
    cpus = sorted(os.sched_getaffinity(0))
    rows = [f'CORE-3070 round 6; rewrite {args.commit}, base {args.base_commit}; {threads} threads asked, '
            f'{len(cpus)} CPUs in the job\'s affinity ({",".join(map(str, cpus))}).',
            identity.stdout.strip(),
            'rc -11 = SIGSEGV (crash), 124 = timed out, 0 = compiled, 1 = error. Probe compiles: driver and app caches off.',
            'label | source entry | variant | module | rc | seconds | predicted | result']
    summary, trials = out / 'summary.txt', out / 'trials.jsonl'
    result = dict(rewrite=args.commit, base=args.base_commit, threads=threads, cpus=cpus, a={}, b={}, b_strict={}, c={})

    def write():
        summary.write_text('\n'.join(rows) + '\n')
        (out / 'result.json').write_text(json.dumps(result, indent=1) + '\n')

    write()
    base = dict(os.environ, CUBARIUM_THREADS=str(threads), FWC_THREADS=str(threads), RAYON_NUM_THREADS=str(threads),
                FWC_TIMING_ONLY='1', FWC_FOUND_TICKS='16', FWC_SEED='5')
    for key in list(base):
        if key.startswith(('FWC_', 'TLAS_CAPTURE', 'CUBARIUM_PIPELINE_CACHE', 'CUBARIUM_SERIAL', 'CUBARIUM_CORE_MODULES',
                           'CUBARIUM_SHADER_INLINE', 'CUBARIUM_PROBE_SOURCES', '__GL_SHADER_DISK_CACHE')) \
                and key not in {'FWC_THREADS', 'FWC_TIMING_ONLY', 'FWC_FOUND_TICKS', 'FWC_SEED'}:
            del base[key]
    bounded = ['python3', str(tree / 'scripts/run-study.py'), '--slot', '0', '--',
               'python3', str(Path(__file__).resolve()), '--bounded-exec', str(threads)]
    count = [0]

    def probe_mode(label, source, entry, variant, how, cap, predicted=''):
        """One compile in its own child; variant None = the binary's built-in WGSL."""
        if elapsed() > PROBE_DEADLINE_S:
            rows.append(f'{label} | {source} {entry} | {variant} | {how} | SKIPPED: probe deadline')
            write()
            return None, None
        count[0] += 1
        dest = out / 'modes' / f'{count[0]:03d}-{label}'
        if dest.exists():
            shutil.rmtree(dest)
        dest.mkdir(parents=True)
        (dest / 'nv-cache').mkdir()
        env = dict(base, __GL_SHADER_DISK_CACHE='0', __GL_SHADER_DISK_CACHE_PATH=str(dest / 'nv-cache'), CUBARIUM_PIPELINE_CACHE='')
        if variant is not None:
            env['CUBARIUM_PROBE_SOURCES'] = str(sources / variant)
        rc, secs = run_child(bounded + [str(probe), source, entry, how, SPEC], tree, env, dest, cap)
        log = (dest / 'run.log').read_text(errors='replace')
        ms = re.search(r'compiled \S+ in (\d+) ms', log)
        found = re.findall(r'module: .*', log)
        tail = '; '.join(found)[:120] or (log.strip().splitlines()[-1][:160] if log.strip() and rc not in (0, -11) else '')
        rows.append(f'{label} | {source} {entry} | {variant or "rewrite (built in)"} | {how} | {rc} | {secs:.0f} | {predicted} | '
                    f'{verdict(rc)}{f" in {ms.group(1)} ms" if ms else ""}{f"; {tail}" if tail else ""}')
        write()
        with trials.open('a') as f:
            f.write(json.dumps(dict(label=label, source=source, entry=entry, variant=variant, how=how, rc=rc,
                                    seconds=round(secs, 1), compile_ms=int(ms.group(1)) if ms else None)) + '\n')
        shutil.rmtree(dest / 'nv-cache', ignore_errors=True)
        return rc, int(ms.group(1)) if ms else None

    # a. the hypothesis, one trigger at a time.
    rows.append('-- a. confound-free: control from BASE, then the one trigger left a call rewritten')
    for label, source, entry, variant, how, predicted in HYPOTHESIS:
        rc, ms = probe_mode(label, source, entry, variant, how, SEARCH_CAP, predicted)
        result['a'][label] = dict(rc=rc, ms=ms, predicted=predicted, variant=variant, how=how)
    a = {k: v['rc'] for k, v in result['a'].items()}
    pairs = [('refine, rcFirst rewritten', 'a1-refine-base-probes-inlined', 'a2-refine-first-probes-inlined'),
             ('refine, rcProbeAt rewritten', 'a3-refine-base-first-inlined', 'a4-refine-probes-first-inlined'),
             ('waterScreen, the rest rewritten', 'a5-screen-base-first-inlined', 'a6-screen-rest-first-inlined')]
    for what, ctl, test in pairs:
        if not crashed(a.get(ctl)):
            rows.append(f'a: {what}: control did not crash ({verdict(a.get(ctl))}): pair undecided')
        else:
            rows.append(f'a: {what}: control CRASH, rewritten {verdict(a.get(test))} -> '
                        + ('SUPPORTS the hypothesis' if a.get(test) == 0 else 'REFUTES it' if crashed(a.get(test)) else 'undecided'))
    write()

    # b. the six from the rewrite, plain.
    rows.append('-- b. the six entries from the REWRITE, plain WGSL (no inlining), cold')
    for source, entry in ENTRIES:
        rc, ms = probe_mode(f'b-{source}-{entry}', source, entry, None, 'wgsl', PLAIN_CAP)
        result['b'][f'{source}:{entry}'] = dict(rc=rc, ms=ms)
    b_ok = all(v['rc'] == 0 for v in result['b'].values())
    rows.append('b: rewrite plain: ' + ('ALL SIX COMPILE' if b_ok else 'not all six') + ' ('
                + ', '.join(f'{k} {verdict(v["rc"])}' + (f' {v["ms"]} ms' if v['ms'] else '') for k, v in result['b'].items()) + ')')
    write()
    if not b_ok:
        rows.append('-- b2. the entries the rewrite did not compile, from `strict` (rcProbeAt, rcProbeFrom, rcWaterWalk wholly single exit)')
        for key, v in result['b'].items():
            if v['rc'] != 0:
                source, entry = key.split(':')
                rc, ms = probe_mode(f'b2-{source}-{entry}', source, entry, 'strict', 'wgsl', PLAIN_CAP)
                result['b_strict'][key] = dict(rc=rc, ms=ms)
        write()

    # c. captures, warm-up first, caches in one job-local folder.
    path = 'rewrite' if b_ok else 'inline-only'
    binary = fwc if b_ok else fwc_base
    cache = out / 'c-cache'
    for sub in ('nv', 'app', 'xdg'):
        (cache / sub).mkdir(parents=True, exist_ok=True)
    rows.append(f'-- c. captures, path {path} ({binary.name} of {"the rewrite" if b_ok else "round 5, CUBARIUM_CORE_MODULES=inline-only"}); '
                'driver + app caches ON in c-cache/, warm-up first')
    result['c']['path'] = path
    write()

    def fwc_mode(label, config, save_dir, size, overrides, cap):
        dest = out / label
        if dest.exists():
            shutil.rmtree(dest)
        dest.mkdir(parents=True)
        env = dict(base, __GL_SHADER_DISK_CACHE='1', __GL_SHADER_DISK_CACHE_SKIP_CLEANUP='1',
                   __GL_SHADER_DISK_CACHE_SIZE=str(4 << 30), __GL_SHADER_DISK_CACHE_PATH=str(cache / 'nv'),
                   CUBARIUM_PIPELINE_CACHE=str(cache / 'app'), XDG_CACHE_HOME=str(cache / 'xdg'))
        if not b_ok:
            env['CUBARIUM_CORE_MODULES'] = 'inline-only'
        env.update(overrides)
        before = card_used()
        with VramPeak() as vram:
            rc, secs = run_child(bounded + [str(binary), str(dest), str(config), str(save_dir), *size.split('x')], tree, env, dest, cap)
        lines = []
        if (dest / 'times.txt').exists():
            shutil.copyfile(dest / 'times.txt', out / f'times-{label}.txt')
            lines = [l for l in (dest / 'times.txt').read_text().splitlines() if l.startswith('time ')]
        log = (dest / 'run.log').read_text(errors='replace') if (dest / 'run.log').exists() else ''
        nv = sum(f.stat().st_size for f in (cache / 'nv').rglob('*') if f.is_file()) >> 20
        state = 'ok' if rc == 0 and lines else 'no time rows' if rc == 0 else verdict(rc)
        rows.append(f'{label}: rc {rc} ({state}), {secs:.0f} s wall, peak VRAM {vram.peak} MiB card '
                    f'({before} MiB before, +{vram.peak - before if before >= 0 else "?"}), {len(lines)} time rows, driver cache {nv} MiB'
                    + ''.join(f'\n  {l}' for l in lines)
                    + ('' if lines or rc == 0 else ''.join(f'\n  log: {l[:200]}' for l in log.strip().splitlines()[-3:])))
        result['c'][label] = dict(rc=rc, wall_s=round(secs, 1), vram_peak_mib=vram.peak, vram_before_mib=before, times=lines)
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
    (out / 'DONE').write_text('core-3070 round 6 done\n')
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
