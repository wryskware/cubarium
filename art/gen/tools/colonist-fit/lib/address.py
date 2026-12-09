"""The body address and the layers (design/colonist-pieces-plan-2026-12-07.md, section 2).

A skin voxel's address is (bone, how far along that bone, which way round it from the skeleton's forward). `t` is
the distance along the bone's axis from its joint as a fraction of the bone's length; `theta` the angle round the
axis, 0 at the skeleton's forward (x, or up for a bone that points forward), positive toward the wearer's right.
A bone's axis runs from its joint to its child's (the hand's to its hold socket; the head straight up; the foot
straight forward), so the same address is the same spot of the person on every build and height.

Layers: the body's skin grown outward. A cell outside the body is in layer round(d), d its distance to the nearest
body cell (Euclidean, centre to centre), that body cell its skin voxel; layer 1 holds the face and edge neighbours.
A grown cell is noted under its skin voxel's bone with its own place along and round that bone (so no two cells
share a key, and a garment comes back voxel for voxel on the body it was made on) and its layer.
"""
import numpy as np
from scipy import ndimage

LAYERS = 12
CHILD = {'pelvis': 'spine', 'spine': 'chest', 'chest': 'neck', 'neck': 'head'}
for _s in 'RL':
    CHILD.update({f'arm.upper.{_s}': f'arm.lower.{_s}', f'arm.lower.{_s}': f'arm.hand.{_s}',
                  f'arm.hand.{_s}': f'hold.{_s}', f'leg.upper.{_s}': f'leg.lower.{_s}', f'leg.lower.{_s}': f'leg.foot.{_s}'})


def frames(J, names):
    """Per bone index: (origin, axis u, forward f, side s, length), side = u x f (toward the wearer's right on the
    trunk, where u is up)."""
    out = {}
    for i, n in enumerate(names):
        o = np.asarray(J[i], float)
        if n in CHILD:
            v = J[names.index(CHILD[n])] - o
            if n.startswith('arm.hand'):
                v = v * 2          # the hand's length: its socket is mid-palm
        elif n == 'head':
            v = np.array([0., 40, 0])
        elif n.startswith('leg.foot'):
            v = np.array([30., 0, 0])
        else:
            continue
        L = float(np.linalg.norm(v))
        u = v / L
        ref = np.array([1., 0, 0]) if abs(u[0]) < .9 else np.array([0., 1, 0])
        f = ref - u * (ref @ u)
        f /= np.linalg.norm(f)
        out[i] = (o, u, f, np.cross(u, f), L)
    return out


def address(points, bones, fr):
    """`t` and `theta` of each point (cells) about its bone (an index into `fr`)."""
    t = np.full(len(points), np.nan)
    th = np.full(len(points), np.nan)
    for k in np.unique(bones):
        if int(k) not in fr:
            continue
        o, u, f, s, L = fr[int(k)]
        m = bones == k
        r = points[m] - o
        t[m] = (r @ u) / L
        th[m] = np.arctan2(r @ s, r @ f)
    return t, th


def radius(points, bones, fr):
    """Distance of each point from its bone's axis line."""
    out = np.full(len(points), np.nan)
    for k in np.unique(bones):
        if int(k) not in fr:
            continue
        o, u, f, s, L = fr[int(k)]
        m = bones == k
        r = points[m] - o
        out[m] = np.linalg.norm(r - np.outer(r @ u, u), axis=1)
    return out


def skin(occ):
    """Body cells with an open face."""
    inner = ndimage.binary_erosion(occ, structure=ndimage.generate_binary_structure(3, 1), border_value=0)
    return occ & ~inner


class Layers:
    """The grown cells of one body: index (grid indices), layer, root (its skin voxel's grid index), bone (the skin
    voxel's), t and theta (the cell's own, about that bone)."""

    def __init__(self, body, n=LAYERS):
        d, near = ndimage.distance_transform_edt(~body.occ, return_indices=True)
        layer = np.rint(d).astype(np.int16)
        grown = (~body.occ) & (layer >= 1) & (layer <= n)
        self.idx = np.argwhere(grown)
        t = tuple(self.idx.T)
        self.layer = layer[t]
        self.root = np.stack([near[k][t] for k in range(3)], 1)
        self.bone = body.bone[tuple(self.root.T)]
        self.fr = frames(body.J, body.names)
        self.t, self.theta = address(body.centres(self.idx), self.bone, self.fr)
        self.shape = body.occ.shape
        self.lo = body.lo
        # Grid index to row, for looking cells up.
        self.row = np.full(self.shape, -1, np.int32)
        self.row[t] = np.arange(len(self.idx))
        self.dist = d[t]

    def rows_of(self, idx):
        """Rows of grid indices (-1 where a cell is not a grown cell)."""
        return self.row[tuple(np.asarray(idx).T)]


def bone_scales(body, fr):
    """Per bone: (length, typical radius): the metric that makes a step along a bone and a step round it about one
    cell each on the body a garment was made on."""
    sk = np.argwhere(skin(body.occ))
    bones = body.bone[tuple(sk.T)]
    r = radius(body.centres(sk), bones, fr)
    out = {}
    for k, (o, u, f, s, L) in fr.items():
        m = bones == k
        out[k] = (L, float(np.median(r[m])) if m.sum() > 10 else 10.0)
    return out


def girth(body, fr, k, bones, y0, y1):
    """The body's skin of `bones` (indices) between heights y0 and y1, about bone k's axis: mean distance forward-back
    and side to side from the axis."""
    sk = np.argwhere(skin(body.occ))
    m = np.isin(body.bone[tuple(sk.T)], bones)
    p = body.centres(sk[m])
    p = p[(p[:, 1] >= y0) & (p[:, 1] <= y1)]
    o, u, f, s, L = fr[k]
    r = p - o
    return float(np.mean(np.abs(r @ f))), float(np.mean(np.abs(r @ s)))
