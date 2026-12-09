"""A body as the fit tool sees it, and the test bodies: the man, the woman, both at 0.92 and 1.08 height, the heavy body.

Coordinates are fine cells (3.90625 mm), x forward, y up, z the wearer's left; cell i spans [i, i + 1), so a cell's
centre is lo + index + 0.5 and the joints (`J`, in cells) sit in the same space. Every body is padded by PAD cells
round its colonist-body grid so that layers and free parts fit inside it.
"""
from dataclasses import dataclass, field
from pathlib import Path

import numpy as np
from scipy import ndimage

PITCH = 1 / 256
PAD = np.array([30, 4, 30])
# The colonist-body tool's landmarks: ground, ankle, knee, crotch, hip, waist, shoulder, neck base (heights in cells).
LANDMARKS = ('ground', 'ankle', 'knee', 'crotch', 'hip', 'waist', 'shoulder', 'neck')


@dataclass
class Body:
    name: str
    build: str            # the sculpt it comes from: man, woman, heavy
    scale: float          # its height factor
    occ: np.ndarray       # bool grid
    bone: np.ndarray      # u1 grid, 255 empty
    label: np.ndarray     # i4 grid: 0 empty, else colours[label - 1]
    colours: list         # sRGB hex
    piece: np.ndarray     # bool grid: the head and hair (the head bone's, kept at their size under scaling)
    lo: np.ndarray        # the grid's first cell
    J: np.ndarray         # joints in cells (23 x 3, the skeleton's names)
    names: list
    parents: list
    landmarks: dict = field(default_factory=dict)

    def centres(self, idx):
        return idx + self.lo + .5

    def bone_index(self, name):
        return self.names.index(name)

    def save(self, path):
        np.savez_compressed(path, name=self.name, build=self.build, scale=self.scale, occ=self.occ, bone=self.bone,
                            label=self.label, colours=np.array(self.colours), piece=self.piece, lo=self.lo, J=self.J,
                            names=np.array(self.names), parents=np.array(self.parents),
                            landmarks=np.array([self.landmarks[k] for k in LANDMARKS]))


def load(path):
    d = np.load(path)
    return Body(str(d['name']), str(d['build']), float(d['scale']), d['occ'], d['bone'], d['label'], d['colours'].tolist(),
                d['piece'], d['lo'], d['J'], d['names'].tolist(), d['parents'].tolist(),
                dict(zip(LANDMARKS, d['landmarks'].tolist())))


def from_body_tool(bones_npz, name, build, landmarks):
    """A colonist-body tool body (`colonist-body-<build>.bones.npz`), padded."""
    d = np.load(bones_npz)
    pad = lambda a, fill: np.pad(a, [(p, p) for p in PAD], constant_values=fill)
    occ = d['material'] != 0
    return Body(name, build, 1.0, pad(occ, False), pad(d['bone'], 255), pad(d['label'], 0), d['label_srgb'].tolist(),
                pad(d['piece'], False), d['lo'] - PAD, d['joints_m'] / PITCH, d['names'].tolist(), d['parents'].tolist(),
                dict(zip(LANDMARKS, [float(v) for v in landmarks])))


def scaled(b, s):
    """The body scaled by `s` about its feet's origin, then made into voxels of the same size (design/colonist-pieces-
    plan-2026-12-07.md, choice 4 A): the body's signed distance sampled at each new cell's centre over s. The head and
    hair keep their size and move with the head joint (to the nearest cell)."""
    occ = b.occ & ~b.piece
    inside = ndimage.distance_transform_edt(occ)
    outside, near = ndimage.distance_transform_edt(~occ, return_indices=True)
    sdf = np.where(occ, .5 - inside, outside - .5).astype(np.float32)
    hi = b.lo + np.array(b.occ.shape)
    nlo = np.floor(b.lo * s).astype(int) - 4
    nhi = np.ceil(hi * s).astype(int) + 4
    shape = tuple(nhi - nlo)
    q = np.stack(np.meshgrid(*[np.arange(n) + l + .5 for n, l in zip(shape, nlo)], indexing='ij'), 0)
    src = q / s - b.lo[:, None, None, None] - .5          # fractional index into the old grid
    val = ndimage.map_coordinates(sdf, src.reshape(3, -1), order=1, mode='nearest').reshape(shape)
    nocc = val < 0
    # Each new cell's bone and colour: the old cell it falls in, or the nearest old body cell.
    ii = np.clip(np.floor(src + .5).astype(int), 0, np.array(b.occ.shape)[:, None, None, None] - 1)
    nn = tuple(near[k][tuple(ii)] for k in range(3))
    bone = np.where(nocc, b.bone[nn], 255).astype(np.uint8)
    label = np.where(nocc, b.label[nn], 0)
    piece = np.zeros(shape, bool)
    J = b.J * s
    head = b.bone_index('head')
    shift = np.rint(J[head] - b.J[head]).astype(int)
    pidx = np.argwhere(b.piece) + b.lo + shift - nlo
    keep = np.all((pidx >= 0) & (pidx < shape), axis=1)
    assert keep.all(), 'the head fell outside the scaled grid'
    t = tuple(pidx.T)
    src_t = tuple(np.argwhere(b.piece).T)
    nocc[t] = True
    bone[t] = b.bone[src_t]
    label[t] = b.label[src_t]
    piece[t] = True
    lm = {k: v * s for k, v in b.landmarks.items()}
    return Body(f'{b.name}-{round(s * 100):03d}', b.build, s, nocc, bone, label, list(b.colours), piece, nlo, J,
                list(b.names), list(b.parents), lm)


def heavy(man):
    """The heavy test body: invented for FIT-LOOK, not a game build. The man's build (lib/sculpt4.py BUILDS['man']) on
    his skeleton with a broader waist and belly, fuller chest and back, and thicker limbs and neck."""
    import copy
    P = copy.deepcopy(man)
    rows = []
    for y, x, rx, rz in P['torso']:
        belly = np.exp(-((y - 138) / 15) ** 2)
        waist = np.exp(-((y - 136) / 22) ** 2)
        low = 1.0 if y < 180 else max(0.0, 1 - (y - 180) / 12)
        rows.append((y, x + 2.4 * belly, rx + 5.5 * belly + 1.5 * low, rz + 7.0 * waist + 1.5 * low))
    P['torso'] = rows
    P['neck'] = [(y, x, z, rx + 1.2, rz + 1.2) for y, x, z, rx, rz in P['neck']]
    P['leg'] = dict(P['leg'], t=17.5, k=10.8, c=12.4, a=6.2)
    P['arm'] = 1.22
    P['hand'] = 1.0
    P['lower'] = [(u, x, rx * 1.2, rz * 1.2) for u, x, rx, rz in P['lower']]
    P['donor'] = 'man'
    return P
