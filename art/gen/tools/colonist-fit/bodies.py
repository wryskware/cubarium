"""Stage 1: the test bodies, as lib/body.py grids in RUN/bodies/<name>.npz.

  python bodies.py RUN
Needs RUN/bodies/colonist-body-{man,woman}.bones.npz from the colonist-body tool (`make.py man|woman RUN/bodies`);
makes the heavy test body with that tool's own code (its sculpt with lib/body.py's `heavy` build added, on the man's
skeleton, wearing the man's head), then the man and the woman at 0.92 and 1.08 height.
"""
import os, sys, runpy
from pathlib import Path
HERE = Path(__file__).resolve().parent
BODY_TOOL = HERE.parent / 'colonist-body'
RUN = Path(sys.argv[1]).resolve()
OUT = RUN / 'bodies'
os.environ['BODY_DONOR'] = 'man'
os.environ['BODY_ART_WORK'] = str(OUT)
sys.path.insert(0, str(BODY_TOOL / 'lib'))
sys.path.insert(1, str(HERE / 'lib'))
import sculpt4, heads
import body as B

if not (OUT / 'colonist-body-heavy.bones.npz').exists():
    sculpt4.BUILDS['heavy'] = B.heavy(sculpt4.BUILDS['man'])
    heads.PIECES['heavy'] = heads.PIECES['man']
    argv = sys.argv
    sys.argv = ['make.py', 'heavy', str(OUT)]
    runpy.run_path(str(BODY_TOOL / 'make.py'), run_name='__main__')
    sys.argv = argv
for build in ('man', 'woman', 'heavy'):
    lm = sculpt4.BUILDS['man' if build == 'heavy' else build]['landmarks']
    b = B.from_body_tool(OUT / f'colonist-body-{build}.bones.npz', build, build, lm)
    b.save(OUT / f'{build}.npz')
    print(build, 'cells', int(b.occ.sum()), 'grid', b.occ.shape, flush=True)
    if build != 'heavy':
        for s in (.92, 1.08):
            sb = B.scaled(b, s)
            sb.save(OUT / f'{sb.name}.npz')

            print(sb.name, 'cells', int(sb.occ.sum()), 'grid', sb.occ.shape, flush=True)
