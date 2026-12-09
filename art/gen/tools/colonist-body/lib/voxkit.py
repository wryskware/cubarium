"""Two helpers kept from round 1's voxel kit (art/gen/runs/colonist-model-2026-12-07/round-1/voxkit.py)."""
import numpy as np


def srgb_linear(hexcode):
    h = hexcode.lstrip("#")
    out = []
    for i in (0, 2, 4):
        c = int(h[i:i + 2], 16) / 255.0
        out.append(c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4)
    return out


def main_piece(occ, seed):
    """The cells joined face to face to `seed` (an index), by sweeps along whole runs."""
    r = np.zeros_like(occ)
    r[tuple(seed)] = occ[tuple(seed)]
    count = -1
    while True:
        for ax in range(3):
            n = occ.shape[ax]
            shape = [1, 1, 1]
            shape[ax] = n
            idx = np.arange(n, dtype=np.int32).reshape(shape)
            for flip in (False, True):
                o = np.flip(occ, ax) if flip else occ
                q = np.flip(r, ax) if flip else r
                block = np.maximum.accumulate(np.where(o, -1, idx), axis=ax)
                got = np.maximum.accumulate(np.where(q, idx, -1), axis=ax)
                q2 = o & (got > block)
                r = np.flip(q2, ax) if flip else q2
        c = int(r.sum())
        if c == count:
            return r
        count = c
