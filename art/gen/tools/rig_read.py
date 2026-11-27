#!/usr/bin/env python3
"""Read a committed `.rig` (CRG2/CRG3; `crates/cubarium/src/voxel/rig.rs` has the layout) and pose
its bones as `AnimalRig::pose` does (one clip's frame at full weight, no aim, no lowering):
L(x) = R (x - h) + h + d about each bone's head h (bin voxels), composed down the chain.

    rig_read.py RIG   (prints bones, clips and bins)
"""
from __future__ import annotations

import math
import struct
import sys

import numpy as np


def read_rig(path):
    b = open(path, "rb").read()
    at = 4
    magic = b[:4]
    assert magic in (b"CRG2", b"CRG3"), path

    def take(fmt):
        nonlocal at
        v = struct.unpack_from(fmt, b, at)
        at += struct.calcsize(fmt)
        return v

    def name():
        nonlocal at
        n, = take("<B")
        s = b[at:at + n].decode()
        at += n
        return s

    bones = []
    for _ in range(take("<B")[0]):
        nm = name()
        p, = take("<B")
        bones.append((nm, None if p == 255 else p))
    order, image = 0, []
    if magic == b"CRG3":
        order, = take("<B")
        if order >= 2:
            image = list(take(f"<{len(bones)}B"))
    clips = []
    for _ in range(take("<B")[0]):
        st = name()
        mode, fps, frames = take("<BfH")
        clips.append(dict(state=st, mode=mode, fps=fps, frames=frames))
    bins = []
    for _ in range(take("<B")[0]):
        length, scale = take("<df")
        aims = [take("<ff") if magic == b"CRG3" else (math.nan, 0.0) for _ in clips]
        heads = np.array([take("<3f") for _ in bones], np.float64)
        keys = []
        for c in clips:
            keys.append(np.array([[take("<7f") for _ in bones] for _ in range(c["frames"])], np.float64))
        cells = [take("<bbbB") for _ in range(take("<I")[0])]
        bins.append(dict(length=length, scale=scale, aims=aims, heads=heads, keys=keys, cells=cells))
    assert at == len(b), path
    return dict(bones=bones, order=order, image=image, clips=clips, bins=bins)


def quat_mat(q):
    w, x, y, z = q
    n = math.sqrt(w * w + x * x + y * y + z * z) or 1.0
    w, x, y, z = w / n, x / n, y / n, z / n
    return np.array([[1 - 2 * (y * y + z * z), 2 * (x * y - w * z), 2 * (x * z + w * y)],
                     [2 * (x * y + w * z), 1 - 2 * (x * x + z * z), 2 * (y * z - w * x)],
                     [2 * (x * z - w * y), 2 * (y * z + w * x), 1 - 2 * (x * x + y * y)]])


def pose(rig, bin_i, clip_i=None, frame=0):
    """Each bone's (M, t) in the bin's voxels (x forward, y up, z side, from the anchor): the
    clip's frame at full weight (None: rest)."""
    b = rig["bins"][bin_i]
    out = []
    for k, (_, parent) in enumerate(rig["bones"]):
        if clip_i is None:
            r, d = np.eye(3), np.zeros(3)
        else:
            key = b["keys"][clip_i][frame][k]
            r, d = quat_mat(key[:4]), key[4:] * b["scale"]
        h = b["heads"][k] * b["scale"]
        t = h + d - r @ h
        if parent is not None and parent < k:
            pm, pt = out[parent]
            r, t = pm @ r, pm @ t + pt
        out.append((r, t))
    return out


def main():
    rig = read_rig(sys.argv[1])
    print("bones:", [(i, n, p) for i, (n, p) in enumerate(rig["bones"])])
    print("symmetry order", rig["order"])
    for i, c in enumerate(rig["clips"]):
        print(f"clip {i}: {c['state']} mode {c['mode']} fps {c['fps']:.1f} frames {c['frames']}")
    for i, b in enumerate(rig["bins"]):
        print(f"bin {i}: length {b['length']:.3f} m, scale {b['scale']:.3f} vox/m, {len(b['cells'])} cells")
    b = rig["bins"][-1]
    for k, (n, _) in enumerate(rig["bones"]):
        print(f"  {n}: head (vox) {np.round(b['heads'][k] * b['scale'], 2).tolist()}")


if __name__ == "__main__":
    main()
