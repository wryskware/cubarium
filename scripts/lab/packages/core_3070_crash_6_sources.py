#!/usr/bin/env python3
"""CORE-3070 round 6: the probe sources that test "a called function returns from inside a
loop" one trigger at a time, for `CUBARIUM_PROBE_SOURCES=<folder>` on eidolon's RTX 3070
(`core_3070_crash_6.py`).

Desktop only (no GPU). BASE holds the probe sources of today's WGSL and REWRITE those of the
single-exit rewrite (`core_compile_probe --dump`, built before and after it). Each variant
folder holds the sources it changes:

  first        BASE with rcFirst alone taken from REWRITE (its hit breaks out of the loop).
  probes       BASE with rcProbeAt alone taken from REWRITE (rcProbeFrom returns from no loop).
  rest         REWRITE with rcFirst put back as in BASE: every other function that returned
               from inside a loop rewritten (rcProbeAt, rcSun, rcSkyRay, cellEntry,
               surfaceNear, rcColumnSurface, mwFloorCode, tbAsk).
  walk-strict  BASE with rcWaterWalk made single exit (compile-only: its two guard returns,
               before any loop, become ifs round the rest). rcWaterWalk returns from no loop.
  strict       REWRITE with rcProbeAt, rcProbeFrom and rcWaterWalk single exit as well
               (compile-only, the same guard transform).

The compile-only transforms keep the values and branches; they are for the compile probe and
do not ship.

    python3 core_3070_crash_6_sources.py BASE REWRITE OUT
"""
import sys
from pathlib import Path

SOURCES = ('core', 'shade', 'water')  # the sources holding the six crashing entries
REWRITTEN = ('rcFirst', 'rcProbeAt', 'rcSun', 'rcSkyRay', 'cellEntry', 'surfaceNear', 'rcColumnSurface',
             'mwFloorCode', 'tbAsk')


def span(src, name):
    """[start, end) of `fn name(` ... its closing brace, or None when the source has none."""
    start = src.find(f'\nfn {name}(')
    if start < 0:
        return None
    if src.find(f'\nfn {name}(', start + 1) >= 0:
        raise SystemExit(f'fn {name}: more than once')
    start += 1
    i = src.index('{', start)
    depth = 0
    for j in range(i, len(src)):
        if src[j] == '{':
            depth += 1
        elif src[j] == '}':
            depth -= 1
            if depth == 0:
                return start, j + 1
    raise SystemExit(f'fn {name}: unbalanced')


def take(dst, src, name):
    """`dst` with fn `name` as `src` has it (both or neither hold it)."""
    a, b = span(dst, name) or (None, None), span(src, name)
    if (a[0] is None) != (b is None):
        raise SystemExit(f'fn {name}: in one source only')
    if b is None:
        return dst
    return dst[:a[0]] + src[b[0]:b[1]] + dst[a[1]:]


def in_fn(src, name, edits, ending=None):
    """Exact (old, new, count) replacements inside fn `name` only, then (with `ending`, an
    (old, new) pair) its closing statement and brace replaced; the source unchanged when it
    has no fn `name`. The body is cut out once, so edits may open or close braces."""
    s = span(src, name)
    if s is None:
        return src
    body = src[s[0]:s[1]]
    for old, new, count in edits:
        if body.count(old) != count:
            raise SystemExit(f'fn {name}: {old!r} found {body.count(old)} times, expected {count}')
        body = body.replace(old, new)
    if ending is not None:
        if not body.endswith(ending[0]):
            raise SystemExit(f'fn {name}: does not end with {ending[0]!r}')
        body = body[:-len(ending[0])] + ending[1]
    return src[:s[0]] + body + src[s[1]:]


def walk_strict(src):
    s = span(src, 'rcWaterWalk')
    if s is None:
        return src
    if src[s[0]:s[1]].count('return ') != 3:
        raise SystemExit('rcWaterWalk: expected two guard returns and the last')
    return in_fn(src, 'rcWaterWalk', [
        ('    if (!WATER_ON || (RC_SEEN & BIT_WATER) == 0u) { return res; }\n',
         '    if (WATER_ON && (RC_SEEN & BIT_WATER) != 0u) {\n', 1),
        ('    if (span.x >= span.y) { return res; }\n', '    if (span.x < span.y) {\n', 1)],
        ending=('    return res;\n}', '    }\n    }\n    return res;\n}'))


def probes_strict(src):
    s = span(src, 'rcProbeAt')
    if s is None:
        return src
    if src[s[0]:s[1]].count('return ') != 4 or 'return pr;\n        }' in src[s[0]:s[1]]:
        raise SystemExit('rcProbeAt: expected the rewrite (three guard returns and the last)')
    src = in_fn(src, 'rcProbeAt', [
        ('    RC_SEEN = select(0u, 0xFFFFFFFFu, !SKIP);\n', '    RC_SEEN = select(0u, 0xFFFFFFFFu, !SKIP);\n    var live = true;\n', 1),
        ('    if (t0 >= t1) { return pr; }\n', '    if (live && t0 < t1) {\n', 1),
        ('{ return pr; }', '{ live = false; }', 2)],
        ending=('    return pr;\n}', '    }\n    return pr;\n}'))
    old = '''    if (tStart > 0.0) {
        let pr = rcProbeAt(q, tStart);
        if (pr.kind == KIND_SKY || pr.t > tStart + 1e-3) { return pr; }
    }
    return rcProbeAt(q, 0.0);
}'''
    new = '''    var pr: Probe;
    var have = false;
    if (tStart > 0.0) {
        pr = rcProbeAt(q, tStart);
        have = pr.kind == KIND_SKY || pr.t > tStart + 1e-3;
    }
    if (!have) { pr = rcProbeAt(q, 0.0); }
    return pr;
}'''
    return in_fn(src, 'rcProbeFrom', [], ending=(old, new))


def main():
    base, rewrite, out = Path(sys.argv[1]), Path(sys.argv[2]), Path(sys.argv[3])
    variants = {
        'first': lambda b, r: take(b, r, 'rcFirst'),
        'probes': lambda b, r: take(b, r, 'rcProbeAt'),
        'rest': lambda b, r: take(r, b, 'rcFirst'),
        'walk-strict': lambda b, r: walk_strict(b),
        'strict': lambda b, r: walk_strict(probes_strict(r)),
    }
    for name in SOURCES:
        b, r = (base / f'{name}.wgsl').read_text(), (rewrite / f'{name}.wgsl').read_text()
        # The rewrite changes exactly the functions it names.
        rebuilt = b
        for fn in REWRITTEN:
            rebuilt = take(rebuilt, r, fn)
        if rebuilt != r:
            raise SystemExit(f'{name}: REWRITE differs from BASE outside {REWRITTEN}')
        for label, make in variants.items():
            new = make(b, r)
            if new in (b, r) and label not in ('rest',):
                raise SystemExit(f'{label} {name}: unchanged')
            (out / label).mkdir(parents=True, exist_ok=True)
            (out / label / f'{name}.wgsl').write_text(new)
    print(' '.join(variants))


if __name__ == '__main__':
    main()
