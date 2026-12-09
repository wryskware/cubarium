"""Stage 3: each dressed body as a skinned GLB for review renders (the colonist-body tool's writer: surface quads, one
primitive a colour, weights from the bones' smoothed occupancy, rest and walk clips).

  python glb.py RUN [NAME ...]
Reads RUN/bodies/<body>.npz and RUN/dressed/<body>-<gen|hand>.npz; writes RUN/glb/<body>-<gen|hand>.glb. A shell
cell carries its skin voxel's bone, so its weights follow the skin under it; free parts, like the head and hair, are
weighted wholly to their bone (`whole`). A scaled body's skeleton is its scaled joints, and its walk's period and
stride scale with it (only its rest pose is rendered). Each body hangs its arms as its build does (colonist-body
lib/rig.py HANG; the heavy body as the man). The hands are checked against the clothes (lib/clear.py): on the game's
two bodies (man-gen, woman-gen) no hand cell may sink into the rest of the body at rest or through the walk.
"""
import os, sys
from pathlib import Path
HERE = Path(__file__).resolve().parent
os.environ.setdefault('BODY_DONOR', 'man')
sys.path.insert(0, str(HERE.parent / 'colonist-body' / 'lib'))
sys.path.insert(1, str(HERE / 'lib'))
import numpy as np
import rig
import build
import body as B
import design as D
import clear

RUN = Path(sys.argv[1]).resolve()
SEC0 = rig.SEC
names = sys.argv[2:] or sorted(p.stem for p in (RUN / 'dressed').glob('*.npz'))
(RUN / 'glb').mkdir(exist_ok=True)
for name in names:
    bname = name.rsplit('-', 1)[0]
    b = B.load(RUN / 'bodies' / f'{bname}.npz')
    d = np.load(RUN / 'dressed' / f'{name}.npz')
    mat, bone, free = d['mat'], d['bone'], d['free']
    assert b.names == rig.NAMES
    rig.J[:] = b.J                      # build.py shares rig's array
    rig.SEC = build.SEC = SEC0 * b.scale  # a scaled body's stride scales with it (the existing resize's rule)
    rig.hang = rig.HANG.get(b.build, rig.HANG['man'])
    colours = list(b.colours) + [D.PALETTE[m] for m in D.MATERIALS]
    label = b.label.copy()
    label[mat > 0] = len(b.colours) + mat[mat > 0].astype(np.int32)
    bones = b.bone.copy()
    bones[mat > 0] = bone[mat > 0]
    # Crop to the occupied box (keeps the writer's arrays small).
    occ = label > 0
    box = tuple(slice(i.min(), i.max() + 1) for i in np.nonzero(occ))
    lo = b.lo + np.array([s.start for s in box])
    faces = build.write_glb(RUN / 'glb' / f'{name}.glb', label[box], bones[box], lo, colours,
                            whole=(b.piece | free)[box])
    cl = clear.hands(rig, b, bones, label > 0)
    worst = max(v[1] for v in cl.values()), max(v[3] for v in cl.values())
    print(name, 'quads', faces, 'hang', rig.hang, 'hands: rest (cells in, deepest; forearms the same)', cl['rest'],
          'deepest of rest and walk: hand', worst[0], 'forearm', worst[1], flush=True)
    if name in ('man-gen', 'woman-gen'):
        assert worst[0] == 0, f'{name}: a hand sinks {worst[0]} cells into the body or its clothes'
