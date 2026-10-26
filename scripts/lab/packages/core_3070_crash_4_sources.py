#!/usr/bin/env python3
"""CORE-3070 round 4: compile-only source transforms of the render core's probe sources.

Desktop only (no GPU). Reads the built-in probe sources as `core_compile_probe --dump BASE`
wrote them and writes one folder per transform, each holding the sources it changes, for
`CUBARIUM_PROBE_SOURCES=<folder>` on eidolon's RTX 3070 (`core_3070_crash_4.py`). These are
for the compile probe only: they do not draw right and never ship.

Static reading (`core_callgraph --stores`, spec 111011000001): the only called functions that
store a private global inside a loop are rcFirst (RC_STEPS, RC_SEEN), rcWaterWalk (RC_WSTEPS,
RC_DEPTH x3) and mwShade (RC_SEEN); every one is reached only by entries that crash the 3070's
compiler. The two entry points with such stores in their own body: waterExtra (crashes, but
reaches rcFirst) and shade extra (compiles).

  x1   H1, stores in loops: every private-global store inside a loop of those three functions
       deleted.
  x3a  only rcFirst's RC_STEPS store deleted (RC_STEPS is never read by refine or primary:
       a write-only private; H2, dead private stores).
  x3b  only rcFirst's RC_SEEN store deleted (RC_SEEN is read later by refine and primary).
  x4   H3, rcFirst's control flow: its two `continue`s become if/else, stores kept.
  x5   H3b: rcFirst's in-loop `return h` becomes `break` (one exit), stores kept.

    python3 core_3070_crash_4_sources.py BASE OUT
"""
import sys
from pathlib import Path

SOURCES = ('core', 'shade', 'water')  # the sources holding the six crashing entries


def span(src, name):
    """[start, end) of `fn name(` ... its closing brace."""
    start = src.find(f'\nfn {name}(')
    if start < 0 or src.find(f'\nfn {name}(', start + 1) >= 0:
        raise SystemExit(f'fn {name}: expected once')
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


def in_fn(src, name, edits):
    """Apply (old, new, count) exact replacements inside fn `name` only."""
    a, b = span(src, name)
    body = src[a:b]
    for old, new, count in edits:
        if body.count(old) != count:
            raise SystemExit(f'fn {name}: {old!r} found {body.count(old)} times, expected {count}')
        body = body.replace(old, new)
    return src[:a] + body + src[b:]


STEPS = ('        RC_STEPS += 1u;\n', '', 1)
SEEN = ('                RC_SEEN |= k1;\n', '', 1)

X4_OLD = '''                let k2 = textureLoad(brick2, rcB2(c), 0).r;
                if ((k2 & (mask | select(0u, BIT_WATER, WATER_ON))) == 0u) {
                    cur = rcSkip(o, d, rcp, st, c, 16);
                    tMax = rcBounds(o, d, rcp, st, cur.c);
                    continue;
                }
                let k1 = textureLoad(brick1, b1, 0).r;
                RC_SEEN |= k1;
                if ((k1 & mask) == 0u) {
                    cur = rcSkip(o, d, rcp, st, c, 4);
                    tMax = rcBounds(o, d, rcp, st, cur.c);
                    continue;
                }
                known = b1;
            }
        }
        let v = at(c.x, c.y, c.z);
        if (solidV(v) || (STAMPED && drawnCell(partOf(v)) && !softMark(v) && !rcPassed(v))) {
            h.c = c;
            h.axis = cur.axis;
            h.t = cur.t;
            h.v = v;
            h.found = true;
            return h;
        }
        if (tMax.x < tMax.y && tMax.x < tMax.z) {
            cur.axis = 0; cur.t = tMax.x; cur.c.x += st.x; tMax.x += tDelta.x;
        } else if (tMax.y < tMax.z) {
            cur.axis = 1; cur.t = tMax.y; cur.c.y += st.y; tMax.y += tDelta.y;
        } else {
            cur.axis = 2; cur.t = tMax.z; cur.c.z += st.z; tMax.z += tDelta.z;
        }
    }
'''
X4_NEW = '''                let k2 = textureLoad(brick2, rcB2(c), 0).r;
                if ((k2 & (mask | select(0u, BIT_WATER, WATER_ON))) == 0u) {
                    cur = rcSkip(o, d, rcp, st, c, 16);
                    tMax = rcBounds(o, d, rcp, st, cur.c);
                    skipped = true;
                } else {
                    let k1 = textureLoad(brick1, b1, 0).r;
                    RC_SEEN |= k1;
                    if ((k1 & mask) == 0u) {
                        cur = rcSkip(o, d, rcp, st, c, 4);
                        tMax = rcBounds(o, d, rcp, st, cur.c);
                        skipped = true;
                    } else {
                        known = b1;
                    }
                }
            }
        }
        if (!skipped) {
            let v = at(c.x, c.y, c.z);
            if (solidV(v) || (STAMPED && drawnCell(partOf(v)) && !softMark(v) && !rcPassed(v))) {
                h.c = c;
                h.axis = cur.axis;
                h.t = cur.t;
                h.v = v;
                h.found = true;
                return h;
            }
            if (tMax.x < tMax.y && tMax.x < tMax.z) {
                cur.axis = 0; cur.t = tMax.x; cur.c.x += st.x; tMax.x += tDelta.x;
            } else if (tMax.y < tMax.z) {
                cur.axis = 1; cur.t = tMax.y; cur.c.y += st.y; tMax.y += tDelta.y;
            } else {
                cur.axis = 2; cur.t = tMax.z; cur.c.z += st.z; tMax.z += tDelta.z;
            }
        }
    }
'''
X4_FLAG = ('        RC_STEPS += 1u;\n        if (SKIP) {\n', '        RC_STEPS += 1u;\n        var skipped = false;\n        if (SKIP) {\n', 1)
X5_RET = ('            h.found = true;\n            return h;\n', '            h.found = true;\n            break;\n', 1)

WALK_X1 = [('        RC_WSTEPS += 1u;\n', '', 1),
           ('                    RC_DEPTH = tm * dot(d, cam.fwd.xyz);\n', '', 1),
           ('                RC_DEPTH = 0.5 * (a + b) * dot(d, cam.fwd.xyz);\n', '', 2)]
SHADE_X1 = [('            RC_SEEN = BIT_WATER;\n            let wg = rcWaterWalk(', '            let wg = rcWaterWalk(', 1)]

TRANSFORMS = {
    'x1': lambda name, s: (lambda s: in_fn(s, 'mwShade', SHADE_X1) if name != 'core' else s)(
        in_fn(in_fn(s, 'rcFirst', [STEPS, SEEN]), 'rcWaterWalk', WALK_X1)),
    'x3a': lambda name, s: in_fn(s, 'rcFirst', [STEPS]),
    'x3b': lambda name, s: in_fn(s, 'rcFirst', [SEEN]),
    'x4': lambda name, s: in_fn(s, 'rcFirst', [X4_FLAG, (X4_OLD, X4_NEW, 1)]),
    'x5': lambda name, s: in_fn(s, 'rcFirst', [X5_RET]),
}


def main():
    base, out = Path(sys.argv[1]), Path(sys.argv[2])
    for label, transform in TRANSFORMS.items():
        (out / label).mkdir(parents=True, exist_ok=True)
        for name in SOURCES:
            src = (base / f'{name}.wgsl').read_text()
            new = transform(name, src)
            if new == src:
                raise SystemExit(f'{label} {name}: unchanged')
            (out / label / f'{name}.wgsl').write_text(new)
    print(' '.join(TRANSFORMS))


if __name__ == '__main__':
    main()
