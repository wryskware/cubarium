"""Do the hands clear the clothes? Every cell of a dressed body posed rigidly by its bone (rest, and the walk at 12
phases); the hands' and forearms' cells against all the others. The rest pose hangs the arms in from the bind pose the
clothes were made in, so a hand that hangs too far in sinks into the coat's sides (FIT-LOOK; DRESS-INSTALL set each
build's hang, colonist-body lib/rig.py HANG, to clear them).
"""
import numpy as np
from scipy import ndimage


def posed(rig, J, parents, t):
    """Each bone's world rotation and joint position (cells) in pose `t` (None: rest), as the GLB writer poses them."""
    local, shift, off = rig.pose(t)
    R, T = [None] * len(J), [None] * len(J)
    for i, p in enumerate(parents):
        if p < 0:
            R[i], T[i] = local[i], J[i] + shift
        else:
            R[i], T[i] = R[p] @ local[i], T[p] + R[p] @ (J[i] - J[p] + off[i])
    return R, T


def hands(rig, body, bone, occ, phases=12):
    """{pose: (hand cells inside, deepest, forearm cells inside, deepest)}: depth in cells into the other cells."""
    N = body.names
    idx = np.argwhere(occ)
    c = idx + body.lo + .5
    bn = bone[tuple(idx.T)]
    arm = np.isin(bn, [N.index(f'arm.{k}.{s}') for k in ('upper', 'lower', 'hand') for s in 'RL'])
    sels = [np.isin(bn, [N.index(f'arm.{k}.{s}') for s in 'RL']) for k in ('hand', 'lower')]
    out = {}
    for t in [None] + list(np.arange(phases) / phases):
        R, T = posed(rig, body.J, body.parents, t)
        w = np.empty_like(c)
        for k in np.unique(bn):
            s = bn == k
            w[s] = (c[s] - body.J[k]) @ R[k].T + T[k]
        wi = np.floor(w - w.min(0)).astype(int) + 2
        grid = np.zeros(wi.max(0) + 3, bool)
        grid[tuple(wi[~arm].T)] = True
        depth = ndimage.distance_transform_edt(grid)
        row = []
        for sel in sels:
            dd = depth[tuple(wi[sel].T)]
            row += [int((dd > 0).sum()), round(float(dd.max()), 1)]
        out['rest' if t is None else f'walk {t:.2f}'] = tuple(row)
    return out
