#!/usr/bin/env python3
"""ORG-RIG: an organism's picked fine model (ORG-FINE stage 1, `org_fine.py`) given a skeleton,
weights and clips, as a normal skinned glTF and the engine's FRIG1 folder (stage 2 of the
frondgrazer's route). No Blender, no GPU, no window: the fine model's own voxels are the mesh.

    org_rig.py NAME [--seed A] [--run DIR] [--out DIR] [--plain walk=a,cropping=a] [--no-today]
               [--install assets/fine-rigs/NAME]

NAME is a row of ORGANISMS. Reads RUN/NAME/models/NAME-seedX.fvx (stage 1's fine model: its
voxels, the art's colours) and writes into OUT (default: the main checkout's
art/gen/runs/NAME-rig):

  NAME-rigged.glb   glTF 2.0: the model's exposed voxel faces, a palette texture, the skeleton,
                    at most four joints a vertex, every clip (for Blender and for artists)
  rig/              FRIG1 (`crates/cubarium-gpu/src/frig.rs`): what the fine pass loads. The
                    engine makes the level chain from it (`fine_skin::model`, `per_world` and
                    `levels` in rig.json); its finest level is stage 1's model, voxel for voxel
                    (a row's `finest` k: its cells of 2^k voxels, per_world stage 1's over 2^k)
  today/            today's coarse model and its `.rig` clips in the same form (FRIG1, one bone
                    a cell), for drawing the two side by side (`org_rig_sheets.py`)
  report.json       what was measured (grooves, limbs), the bones, each clip's checks (bones
                    keep their length, planted feet, how far neighbouring voxels pull apart)

The game loads nothing from art/ (AGENTS.md): a picked rig is installed into its tracked game
folder, `--install assets/fine-rigs/NAME` (the littershredder: `assets/fine-rigs/littershredder`,
`FineRig::littershredder()`), which copies rig/'s rig.json and the files it names there; the
commit that changes the rig carries that folder.

How, in order (every step is measured from the model; nothing is placed by hand):
1. **A sealed body.** Stage 1's model is a shell with holes; the body used for weights is
   everything a probe of `seal` voxels cannot reach from outside. The drawn voxels stay stage 1's.
2. **Skeleton** by the row's plan (PLANS). `crawler`: the back's plates are cut where the
   body's cross-section is narrowest (the `plates - 1` deepest grooves); each limb is a piece
   of the body hanging below the belly, its joints the middles of its own slices from where it
   joins the body to its tip; the front pair are the feelers, a small pair near the middle
   under the head plate the palps, the rest legs.
3. **Weights.** Every body voxel is owned by one bone (a plate by its place along the body, a
   limb voxel by its nearest limb bone). A bone's weight falls from 1 on its own voxels to 0
   over `blend` voxels of distance *through the body* (so a leg never pulls on the leg beside
   it), squared, normalised, the four heaviest kept. A mesh corner takes the mean of the body
   voxels round it, so the skin bends without steps.
4. **Clips** by the plan, as local turns about each bone's head: every clip today's `.rig`
   has, with its name and length, and `walk` (the fine pass's pose driver plays `walk` while a
   body moves and `graze` while it eats; `graze` is written as today's feeding clip). A clip
   that reads two fair ways is written twice, `<clip>.a` and `<clip>.b`; `--plain` says which
   reading also gets the plain name the app plays (default: the row's `plain`, Wrysk's pick;
   a where the row names none: a placeholder, not a pick).
5. **Checks** and the two exports.

A new organism of a plan that exists is a row in ORGANISMS; a new body plan is a function in
PLANS (its skeleton and its clips). Runs itself under `uv` for scipy.
"""
from __future__ import annotations

import argparse
import json
import math
import os
import pathlib
import struct
import sys
import time

import numpy as np

TOOLS = pathlib.Path(__file__).resolve().parent
REPO = TOOLS.parents[2]
sys.path.insert(0, str(TOOLS))
MAIN = pathlib.Path("/home/wrysk/wryskware/cubarium")
RUN = MAIN / "art/gen/runs/org-fine-2026-11-27"
WORLD_M = 0.125
FPS = 60
MAX_BONES = 64  # cubarium_gpu::fine::MAX_BONES
EPS = 1.0 / 64  # a FRIG face stands this far (voxels) inside its lattice plane: see `faces`
T0 = time.monotonic()

# Per organism: the picked seed, the body plan and its numbers. Lengths are fine voxels unless
# named otherwise; angles degrees; times seconds.
ORGANISMS = {
    "littershredder": {
        "seed": "A",
        "plan": "crawler",
        # Wrysk's pick, 2026-11-29: "littershredder walk B, cropping A"
        "plain": {"walk": "b", "cropping": "a"},
        "today_rig": "assets/voxel-models/125/littershredder.rig",
        # FINE-SIZE (Wrysk 2026-12-07: "i dont think littershredder needs to be x64.. that seems
        # like a lot of data for a small wormy thing"): the rig's finest mesh is the fine model's
        # cells of 2 x 2 x 2 voxels (per_world 32, not stage 1's 64); see `finest` in main.
        "finest": 1,
        "seal": 3,
        # the back, as seed A has it: the head plate (plough), four plates, the tail
        "plates": 6,
        "leg_pairs": 6, "leg_bones": 2, "feeler_bones": 3, "palp_bones": 2,
        "limb_min_cells": 100, "limb_min_depth": 5, "belly_strip": 6,
        "blend_plate": 6.0, "blend_limb": 4.0,
        # today's feeding loop (scripts/blender/animal_models.py LT_*): two pushes of 0.35 s
        "crop": {"push_s": 0.35, "dip_deg": 6.0, "push_m": 0.01, "rock_deg": 4.0, "sweep_deg": 20.0,
                 "pivot_height": 0.58, "squat": 1.5,
                 # reading B: the body bows (as far as its front hips stay `b_min_hip` up)
                 "b_body_deg": 3.0, "b_min_hip": 3.0, "b_rake_deg": 25.0},
        "walk": {"cycle_s": 0.5, "duty": 0.65, "lag": 1.0 / 6.0, "squat": 2.0, "lift": 2.5,
                 "stride_share": 0.8, "wave_deg": 1.5, "sway_deg": 1.5, "feeler_deg": 12.0},
    },
}


def log(msg):
    print(f"ORG-RIG {time.monotonic() - T0:6.1f}s: {msg}", flush=True)


def need_scipy():
    try:
        import scipy  # noqa: F401
    except ImportError:
        if os.environ.get("ORG_RIG_UV"):
            raise
        os.environ["ORG_RIG_UV"] = "1"
        os.execvp("uv", ["uv", "run", "--no-project", "--with", "scipy", "--with", "pillow", "--with", "numpy",
                         "python", *sys.argv])


# --- the model -------------------------------------------------------------------------------

def read_fvx(path):
    """FVX1 (`org_fine.write_fvx`): per_world, colour names (sRGB hex), cells (x, y, z), each
    cell's colour index."""
    b = pathlib.Path(path).read_bytes()
    assert b[:4] == b"FVX1", path
    _kind, _vm, per = struct.unpack_from("<BfH", b, 4)
    at = 11
    names = []
    for _ in range(b[at]):
        at += 1
        n = b[at]
        names.append(b[at + 1:at + 1 + n].decode())
        at += n
    at += 1
    assert b[at] == 0, "a static model has no bones"
    n, = struct.unpack_from("<I", b, at + 1)
    c = np.frombuffer(b, np.dtype([("x", "<i2"), ("y", "<i2"), ("z", "<i2"), ("m", "u1"), ("t", "u1"), ("b", "u1")]), n, at + 5)
    return per, names, np.c_[c["x"], c["y"], c["z"]].astype(np.int64), c["m"].astype(np.int64)


class Body:
    """The model on a padded grid in the rig's frame: +x head, +y up, feet on y = 0, the body's
    box centred on x = 0 and z = 0 to a whole voxel (so the lattice is stage 1's). Cell (i, j, k)
    is the cube [i, i+1) x [j, j+1) x [k, k+1); `g = cell + off` indexes the grids."""

    PAD = 8

    def __init__(self, cells, mat, seal):
        from scipy import ndimage as ndi
        lo, hi = cells.min(0), cells.max(0) + 1
        self.shift = np.array([-((lo[0] + hi[0]) // 2), -lo[1], -((lo[2] + hi[2]) // 2)])
        self.cells = cells + self.shift
        self.mat = mat
        self.off = np.array([self.PAD - self.cells[:, 0].min(), self.PAD, self.PAD - self.cells[:, 2].min()])
        dims = self.cells.max(0) + self.off + self.PAD + 1
        self.shell = np.zeros(dims, bool)
        g = self.cells + self.off
        self.shell[tuple(g.T)] = True
        self.colour = np.full(dims, -1, np.int32)
        self.colour[tuple(g.T)] = mat
        # Sealed: outside is what a probe `seal` voxels wide reaches from the box's corner, grown
        # back through empty cells that far, so holes in the shell do not let the outside in.
        s26 = np.ones((3, 3, 3), bool)
        far = ndi.distance_transform_edt(~self.shell) > seal
        lab = ndi.label(far)[0]
        out = lab == lab[0, 0, 0]
        for _ in range(seal + 2):
            out = ndi.binary_dilation(out, s26) & ~self.shell
        self.solid = ~out
        self.zc = float(self.cells[:, 2].min() + self.cells[:, 2].max() + 1) / 2.0  # the mirror plane

    def g(self, p):
        return np.asarray(p) + self.off


def solid_graph(solid):
    """The body's cells as a graph: each joined to its 26 neighbours by their distance."""
    from scipy import sparse
    ids = np.full(solid.shape, -1, np.int64)
    n = int(solid.sum())
    ids[solid] = np.arange(n)
    rows, cols, vals = [], [], []
    X, Y, Z = solid.shape
    for dx in (-1, 0, 1):
        for dy in (-1, 0, 1):
            for dz in (-1, 0, 1):
                if (dx, dy, dz) <= (0, 0, 0):
                    continue
                a = ids[max(0, -dx):X - max(0, dx), max(0, -dy):Y - max(0, dy), max(0, -dz):Z - max(0, dz)]
                b = ids[max(0, dx):X - max(0, -dx), max(0, dy):Y - max(0, -dy), max(0, dz):Z - max(0, -dz)]
                m = (a >= 0) & (b >= 0)
                rows.append(a[m])
                cols.append(b[m])
                vals.append(np.full(int(m.sum()), math.sqrt(dx * dx + dy * dy + dz * dz), np.float32))
    r, c, v = np.concatenate(rows), np.concatenate(cols), np.concatenate(vals)
    gr = sparse.coo_matrix((np.r_[v, v], (np.r_[r, c], np.r_[c, r])), shape=(n, n)).tocsr()
    return ids, gr


# --- pose mathematics ------------------------------------------------------------------------

def rot(axis, deg):
    a = math.radians(deg)
    c, s = math.cos(a), math.sin(a)
    if axis == "x":
        return np.array([[1, 0, 0], [0, c, -s], [0, s, c]])
    if axis == "y":
        return np.array([[c, 0, s], [0, 1, 0], [-s, 0, c]])
    return np.array([[c, -s, 0], [s, c, 0], [0, 0, 1]])


def rot_between(u, v):
    """The least turn taking direction u to direction v."""
    u, v = u / np.linalg.norm(u), v / np.linalg.norm(v)
    w = np.cross(u, v)
    c = float(u @ v)
    if np.linalg.norm(w) < 1e-9:
        if c > 0:
            return np.eye(3)
        o = np.cross(u, [1.0, 0, 0] if abs(u[0]) < 0.9 else [0, 1.0, 0])
        o /= np.linalg.norm(o)
        return 2 * np.outer(o, o) - np.eye(3)
    k = np.array([[0, -w[2], w[1]], [w[2], 0, -w[0]], [-w[1], w[0], 0]])
    return np.eye(3) + k + k @ k / (1 + c)


def bump(u):
    return math.sin(math.pi * min(max(u, 0.0), 1.0)) ** 2


class Rig:
    """Bones (name, parent, head, tail: fine voxels, rig frame) and a pose as local turns: bone
    k maps a rest point x to M_parent(R_k (x - h_k) + h_k + d_k) (`voxel/rig.rs`'s rule)."""

    def __init__(self):
        self.names, self.parent, self.head, self.tail, self.kind = [], [], [], [], []

    def add(self, name, parent, head, tail, kind):
        assert name not in self.names
        self.names.append(name)
        self.parent.append(-1 if parent is None else self.names.index(parent))
        self.head.append(np.asarray(head, float))
        self.tail.append(np.asarray(tail, float))
        self.kind.append(kind)
        return name

    def i(self, name):
        return self.names.index(name)

    def __len__(self):
        return len(self.names)


class Pose:
    def __init__(self, rig):
        self.rig = rig
        n = len(rig)
        self.R = [np.eye(3) for _ in range(n)]
        self.d = [np.zeros(3) for _ in range(n)]
        self._w = {}

    def turn(self, name, R, d=None):
        k = self.rig.i(name)
        self.R[k] = self.R[k] @ R
        if d is not None:
            self.d[k] = self.d[k] + d
        self._w.clear()

    def world(self, k):
        """Bone k's world map (A, b): x -> A x + b."""
        if k in self._w:
            return self._w[k]
        r = self.rig
        h = r.head[k]
        A, b = self.R[k], h + self.d[k] - self.R[k] @ h
        p = r.parent[k]
        if p >= 0:
            pa, pb = self.world(p)
            A, b = pa @ A, pa @ b + pb
        self._w[k] = (A, b)
        return A, b

    def at(self, name, x):
        A, b = self.world(self.rig.i(name))
        return A @ np.asarray(x, float) + b

    def set_world_rot(self, name, A):
        """Give bone `name` the world turn A (its parent's pose already final)."""
        k = self.rig.i(name)
        p = self.rig.parent[k]
        pa = self.world(p)[0] if p >= 0 else np.eye(3)
        self.R[k] = pa.T @ A
        self._w.clear()

    def matrices(self):
        return [self.world(k) for k in range(len(self.rig))]


def about(R, pivot, head):
    """The displacement that makes a bone's turn R (about its head) a turn about `pivot`."""
    return (R - np.eye(3)) @ (np.asarray(head, float) - np.asarray(pivot, float))


def leg_ik(pose, leg, target):
    """Two bones of fixed length from the hip to `target` (world), bent the way they rest.
    Returns how far the tip ends from the target (0 when it is within reach)."""
    r = pose.rig
    up, low = leg["bones"]
    H, K, T = r.head[r.i(up)], r.head[r.i(low)], leg["tip"]
    a, b = np.linalg.norm(K - H), np.linalg.norm(T - K)
    pa = pose.world(r.parent[r.i(up)])[0]
    ph = pose.at(r.names[r.parent[r.i(up)]], H)
    v = np.asarray(target, float) - ph
    dist = np.linalg.norm(v)
    d = min(max(dist, abs(a - b) + 1e-3), (a + b) * 0.999)
    e = v / max(dist, 1e-9)
    hint = pa @ (K - H)
    hint = hint - (hint @ e) * e
    if np.linalg.norm(hint) < 1e-6:
        hint = np.array([0.0, 1.0, 0.0]) - e[1] * e
    hint /= np.linalg.norm(hint)
    along = (a * a - b * b + d * d) / (2 * d)
    kw = ph + e * along + hint * math.sqrt(max(a * a - along * along, 0.0))
    A_up = rot_between(pa @ (K - H), kw - ph) @ pa
    pose.set_world_rot(up, A_up)
    tip = ph + e * d
    pose.set_world_rot(low, rot_between(A_up @ (T - K), tip - kw) @ A_up)
    return float(abs(dist - d))


def keep_off_ground(pose, chain, tip, floor=1.0):
    """Curl a hanging chain up (each bone the same turn about the side axis) until its joints
    and its tip lie on the ground rather than under it (`floor`: the chain's own half
    thickness, voxels). A chain whose root is already lower stays as low as its root."""
    r = pose.rig
    base = [pose.R[r.i(n)].copy() for n in chain]

    def low(a):
        for n, R0 in zip(chain, base):
            pose.R[r.i(n)] = R0 @ rot("z", a)
        pose._w.clear()
        ys = [pose.at(chain[-1], tip)[1]] + [pose.at(n, r.head[r.i(n)])[1] for n in chain[1:]]
        return min(ys)

    # A chain whose root is already under `floor` (a mouthpart pressed to the ground) is laid
    # forward along the ground at its root's height, not curled over itself.
    root_y = pose.at(chain[0], r.head[r.i(chain[0])])[1]
    need = min(floor, root_y) - 1e-6
    if low(0.0) >= need:
        return 0.0
    hi = next((a for a in np.arange(2.5, 92.5, 2.5) if low(a) >= need), None)
    if hi is None:
        hi = max(np.arange(0.0, 92.5, 2.5), key=low)
    else:
        lo = hi - 2.5
        for _ in range(8):
            mid = (lo + hi) / 2
            if low(mid) >= need:
                hi = mid
            else:
                lo = mid
    low(hi)
    return float(hi)


# --- the crawler plan ------------------------------------------------------------------------

def crawler_skeleton(body, o, rep):
    """A long body of plates along x on rows of short legs (the littershredder)."""
    from scipy import ndimage as ndi
    solid, off = body.solid, body.off
    xs = np.arange(solid.shape[0])
    zc = body.zc
    zg = int(math.floor(zc)) + off[2]
    # The belly: the body's underside along the middle. Limbs hang below it.
    mid = solid[:, :, zg - 2:zg + 3].any(2)
    has = mid.any(1)
    belly = np.where(has, mid.argmax(1), 0) - off[1]
    x0, x1 = xs[has].min(), xs[has].max()
    span = slice(x0 + (x1 - x0) // 5, x1 - (x1 - x0) // 5)
    cut = int(o.get("limb_cut", round(float(np.median(belly[span]))) - 1))
    # The plates: the deepest grooves across the back. Four outlines are read along the body
    # (the back's height on the middle line and on lines 0.3 and 0.55 of the half width to
    # either side, and the cross-section's area above the belly); a groove's depth is how far
    # each dips below the lower of the crests within a twentieth of the body either side,
    # summed. Grooves stand at least `groove_gap` of the body's length apart.
    trunk = solid[:, cut + off[1]:, :]
    half = float(np.abs(np.argwhere(trunk)[:, 2] - off[2] - zc).max())

    def back(dz):
        cols = []
        for sgn in ((1,) if dz == 0 else (1, -1)):
            z = int(round(zc + sgn * dz)) + off[2]
            col = solid[:, :, z - 2:z + 3].any(2)
            cols.append(np.where(col.any(1), solid.shape[1] - 1 - col[:, ::-1].argmax(1), 0))
        return np.minimum.reduce(cols).astype(float)

    win = max(4, int(round(0.05 * (x1 - x0))))
    total = np.zeros(len(xs))
    for f in (back(0), back(0.3 * half), back(0.55 * half), trunk.sum((1, 2)).astype(float)):
        f = np.convolve(f, np.ones(3) / 3, "same")
        for x in range(x0 + win, x1 - win + 1):
            crest = min(f[x - win:x].max(), f[x + 1:x + win + 1].max())
            if crest > 0:
                total[x] += max(0.0, 1 - f[x] / crest)
    gap = o.get("groove_gap", 0.06) * (x1 - x0)
    grooves = []
    for x in np.argsort(-total):
        if total[x] <= 0:
            break
        if all(abs(int(x) - off[0] - g) > gap for _, g in grooves):
            grooves.append((float(total[x]), int(x) - off[0]))
    want = o["plates"] - 1
    assert len(grooves) >= want, f"only {len(grooves)} grooves for {o['plates']} plates"
    rep["grooves_found"] = [(round(d, 3), int(x)) for d, x in grooves[:want + 3]]
    G = sorted((x for _, x in grooves[:want]), reverse=True)  # from the head back
    top = np.where(solid.any(2).any(1), solid.shape[1] - 1 - solid.any(2)[:, ::-1].argmax(1), 0) - off[1]

    def axis(x):
        gx = int(np.clip(x + off[0], x0, x1))
        return np.array([float(x), (top[gx] + 1 + max(belly[gx], cut)) / 2.0, zc])

    rig = Rig()
    head_x, tail_x = float(x1 - off[0] + 1), float(x0 - off[0])
    names = ["plough"] + [f"plate.{k}" for k in range(1, o["plates"] - 1)] + ["tail"]
    edges = [head_x] + [float(g) for g in G] + [tail_x]  # plate k spans edges[k+1] .. edges[k]
    rig.add("root", None, axis(0.0), axis(0.0) + [8, 0, 0], "root")
    c1 = (edges[1] + edges[2]) / 2
    rig.add("plate.1", "root", axis(c1), axis(edges[1]), "plate")
    # the plough turns about its rear, as today's does (`LT_PLOUGH_PIVOT`)
    gx = int(G[0] + off[0])
    pivot = np.array([float(G[0]), cut + (top[gx] + 1 - cut) * o["crop"]["pivot_height"], zc])
    rig.add("plough", "plate.1", pivot, [head_x, pivot[1], zc], "plate")
    for k in range(2, len(names)):
        rig.add(names[k], names[k - 1], axis(edges[k]), axis(edges[k + 1]), "plate")
    plate_of = lambda x: names[int(np.searchsorted(-np.array(edges[1:-1]), -x, side="left"))]

    # Limbs: the pieces of the body below the belly, paired across the mirror plane.
    low = solid.copy()
    low[:, cut + off[1]:, :] = False
    lab, n = ndi.label(low, np.ones((3, 3, 3), bool))
    comps = []
    for i in range(1, n + 1):
        q = np.argwhere(lab == i)
        # a limb reaches well below the belly; a thin crumb of the underside is the body's
        if len(q) >= o["limb_min_cells"] and cut + off[1] - q[:, 1].min() >= o["limb_min_depth"]:
            comps.append({"label": i, "cells": q, "c": q.mean(0) + 0.5 - off})
    pairs, used = [], set()
    for a in range(len(comps)):
        for b in range(len(comps)):
            if a < b and a not in used and b not in used:
                ca, cb = comps[a]["c"], comps[b]["c"]
                if abs(ca[0] - cb[0]) < 4 and abs(ca[1] - cb[1]) < 4 and abs(ca[2] + cb[2] - 2 * zc) < 4 and abs(ca[2] - zc) > 3:
                    pairs.append((comps[a], comps[b]) if ca[2] > cb[2] else (comps[b], comps[a]))  # (left +z, right)
                    used |= {a, b}
    pairs.sort(key=lambda p: -p[0]["c"][0])
    rep["limb_cut"] = cut
    rep["limb_pieces"] = [{"cells": [int(len(p[0]["cells"])), int(len(p[1]["cells"]))], "middle_left": np.round(p[0]["c"], 1).tolist()} for p in pairs]
    rep["unpaired_pieces"] = [{"cells": int(len(c["cells"])), "middle": np.round(c["c"], 1).tolist()} for i, c in enumerate(comps) if i not in used]
    # the front pair are the feelers; a pair under the head plate nearer the middle than half
    # the widest limb is a palp pair; the rest are legs
    widest = max(abs(p[0]["c"][2] - zc) for p in pairs)
    feelers, palps, legs = [pairs[0]], [], []
    for p in pairs[1:]:
        (palps if p[0]["c"][0] > G[0] and abs(p[0]["c"][2] - zc) < widest / 2 else legs).append(p)
    assert len(legs) == o["leg_pairs"], f"{len(legs)} leg pairs found, the row says {o['leg_pairs']}: {rep['limb_pieces']}"

    def chain(comp, nb):
        """Joint points down a limb: the middles of its slices by distance from where it joins
        the body (its top layer) to its tip."""
        q = comp["cells"]
        sub = np.zeros(solid.shape, bool)
        sub[tuple(q.T)] = True
        d = np.full(solid.shape, -1.0)
        frontier = sub & (np.arange(solid.shape[1])[None, :, None] == cut + off[1] - 1)
        if not frontier.any():
            frontier = sub & (np.arange(solid.shape[1])[None, :, None] == q[:, 1].max())
        d[frontier] = 0
        step = 0
        while frontier.any():
            step += 1
            frontier = ndi.binary_dilation(frontier, np.ones((3, 3, 3), bool)) & sub & (d < 0)
            d[frontier] = step
        dq = d[tuple(q.T)]
        dq[dq < 0] = dq.max()
        s = dq / max(dq.max(), 1)
        pts = [q[dq == 0].mean(0) + 0.5 - off + [0, 2.0, 0]]
        for k in range(1, nb):
            band = np.abs(s - k / nb) < 0.5 / nb * 0.6
            pts.append(q[band].mean(0) + 0.5 - off)
        tip = q[s >= np.quantile(s, 0.97)].mean(0) + 0.5 - off
        pts.append(tip)
        return [np.asarray(p, float) for p in pts]

    limbs = {"legs": [], "feelers": [], "palps": []}
    owners = {}
    under_head = []

    def limb(kind, name, comp, nb, parts):
        pts = chain(comp, nb)
        parent = plate_of(pts[0][0])
        if kind == "legs" and parent == names[0]:
            # The head plate is a shield over the body's front: a leg under it hangs from the
            # body, which here is the first plate behind the shield.
            parent = names[1]
            under_head.append(pts[0][0])
        bones = []
        for k in range(nb):
            bn = f"{name}.{parts[k]}" if nb > 1 else name
            rig.add(bn, parent if k == 0 else bones[-1], pts[k], pts[k + 1], "limb")
            bones.append(bn)
        owners[comp["label"]] = bones
        limbs[kind].append({"name": name, "bones": bones, "tip": pts[-1], "parent": parent, "side": 1 if pts[0][2] > zc else -1})

    for i, (l, r_) in enumerate(legs, 1):
        for side, comp in (("L", l), ("R", r_)):
            limb("legs", f"leg.{side}.{i}", comp, o["leg_bones"], ["upper", "claw", "toe"])
            limbs["legs"][-1]["index"] = i - 1
    for side, comp in (("L", feelers[0][0]), ("R", feelers[0][1])):
        limb("feelers", f"feeler.{side}", comp, o["feeler_bones"], [str(k) for k in range(o["feeler_bones"])])
    for i, (l, r_) in enumerate(palps, 1):
        for side, comp in (("L", l), ("R", r_)):
            limb("palps", f"palp.{side}" + ("" if len(palps) == 1 else f".{i}"), comp, o["palp_bones"], [str(k) for k in range(o["palp_bones"])])

    # Who owns each body voxel: a limb piece's voxels its nearest limb bone, everything else
    # the plate it lies along.
    owner = np.full(solid.shape, -1, np.int32)
    gx = np.arange(solid.shape[0]) - off[0] + 0.5
    plate_idx = np.array([rig.i(plate_of(x)) for x in gx], np.int32)
    owner[solid] = np.broadcast_to(plate_idx[:, None, None], solid.shape)[solid]
    if under_head:
        # ... and so does the strip of belly those legs hang from (`belly_strip` voxels deep,
        # to a little in front of the front hips): the shield turns over it.
        x_end = int(math.ceil(max(under_head) + o["belly_strip"])) + off[0]
        strip = solid.copy()
        strip[:int(G[0]) + off[0]] = False
        strip[x_end:] = False
        strip[:, cut + off[1] + int(o["belly_strip"]):, :] = False
        owner[strip] = rig.i(names[1])
        rep["belly_strip_under_head_plate"] = {"from_x": float(G[0]), "to_x": float(x_end - off[0]), "below_y": cut + int(o["belly_strip"]), "voxels": int(strip.sum())}
    for label, bones in owners.items():
        q = np.argwhere(lab == label)
        p = q + 0.5 - off
        best = np.full(len(q), np.inf)
        own = np.zeros(len(q), np.int32)
        for bn in bones:
            a, b = rig.head[rig.i(bn)], rig.tail[rig.i(bn)]
            t = np.clip(((p - a) @ (b - a)) / max((b - a) @ (b - a), 1e-9), 0, 1)
            dd = np.linalg.norm(p - (a + t[:, None] * (b - a)), axis=1)
            own[dd < best] = rig.i(bn)
            best = np.minimum(best, dd)
        owner[tuple(q.T)] = own
    blend = np.array([0.0 if k == "root" else o["blend_limb"] if k == "limb" else o["blend_plate"] for k in rig.kind])
    for k, nm in enumerate(names):
        length = edges[k] - edges[k + 1]
        blend[rig.i(nm)] = min(o["blend_plate"], 0.4 * length)
    rep["plates"] = [{"name": nm, "from_x": edges[k + 1], "to_x": edges[k]} for k, nm in enumerate(names)]
    rep["limbs"] = {k: [{"name": l["name"], "parent": l["parent"], "tip": np.round(l["tip"], 1).tolist(),
                         "bone_lengths": [round(float(np.linalg.norm(rig.tail[rig.i(b)] - rig.head[rig.i(b)])), 1) for b in l["bones"]]} for l in v]
                    for k, v in limbs.items()}
    # the plough's lip: the lowest of the head plate's own voxels in the front tenth of the body
    q = np.argwhere((owner == rig.i("plough")) & (np.arange(solid.shape[0])[:, None, None] >= x1 - (x1 - x0) // 10))
    low_y = q[:, 1].min()
    lip = q[q[:, 1] == low_y].mean(0) + 0.5 - off
    rep["plough_lip"] = np.round(lip, 1).tolist()
    parts = {"limbs": limbs, "plates": names, "edges": edges, "lip": lip, "cut": cut, "zc": zc}
    return rig, owner, blend, parts


def crawler_clips(rig, parts, o, rep):
    """`cropping` (today's loop) and `walk`, each in two readings (a, b). Returns
    [(name, frames, loop, speed_voxels_per_s or None, [Pose per frame], note)] and each clip's
    foot targets for the checks."""
    legs, feelers, palps = parts["limbs"]["legs"], parts["limbs"]["feelers"], parts["limbs"]["palps"]
    clips = []

    def finish(pose):
        for f in feelers + palps:
            keep_off_ground(pose, f["bones"], f["tip"])

    # Every clip stands the body on its feet: the rest pose rests on its feelers with the feet
    # in the air, so the body is lowered by the feet's clearance and a little more (the legs
    # rest nearly straight and need the slack to step or to follow a moving hip).
    clear = float(np.median([l["tip"][1] for l in legs]))
    rear = np.array([parts["edges"][-1], 0.0, parts["zc"]])
    root_h = rig.head[rig.i("root")]

    # --- cropping: two pushes a loop, the plough rocked to one side then the other -----------
    c = o["crop"]
    loop = 2 * c["push_s"]
    frames = round(loop * FPS)
    push_vox = c["push_m"] / (WORLD_M / o["per_world"])
    lever = np.linalg.norm(parts["lip"] - rig.head[rig.i("plough")])
    push_deg = math.degrees(math.asin(min(push_vox / lever, 0.9)))
    drop = clear + c["squat"]

    def stand(p, bow):
        Rb = rot("z", -bow)
        p.turn("root", Rb, about(Rb, rear, root_h) + np.array([0, -drop, 0]))

    def to_litter(bow):
        """The plough's turn that puts its lip on the litter."""
        for ang in np.arange(0.0, 60.0, 0.25):
            p = Pose(rig)
            stand(p, bow)
            p.turn("plough", rot("z", -ang))
            if p.at("plough", parts["lip"])[1] <= 0.5:
                break
        return float(ang)

    for reading in ("a", "b"):
        miss = 0.0
        # b: the body bows as far as its front legs fold
        bow = 0.0
        if reading == "b":
            front = min(legs, key=lambda l: -rig.head[rig.i(l["bones"][0])][0])
            H = rig.head[rig.i(front["bones"][0])]
            bow = min(c["b_body_deg"], math.degrees(math.asin(max(H[1] - drop - c["b_min_hip"], 0.0) / (H[0] - rear[0]))))
        reach_litter = to_litter(bow)
        rep[f"cropping.{reading}.pose"] = {"body_lowered_voxels": round(drop, 2), "body_bow_deg": round(bow, 2), "plough_turn_to_litter_deg": reach_litter}

        def frame(t, lunge):
            k, u = divmod(t, c["push_s"])
            push = bump(u / c["push_s"])
            side = 1 if int(k) % 2 == 0 else -1
            sweep = c["sweep_deg"] * math.sin(2 * math.pi * t / loop)
            p = Pose(rig)
            stand(p, bow)
            p.turn("root", np.eye(3), np.array([lunge * push, 0, 0]))
            if reading == "a":
                # today's motion: the plough dipped, driven down into the litter and lifted at
                # each push (its own turn, as far as the litter), rocked; the feelers sweep
                # side to side together
                dip = min(c["dip_deg"] + push_deg * push, reach_litter)
                p.turn("plough", rot("z", -dip) @ rot("x", side * c["rock_deg"] * push))
                for fl in feelers:
                    p.turn(fl["bones"][0], rot("y", sweep))
            else:
                # the lip held in the litter and shoved through it at each push; the feelers
                # and palps rake the litter back under it, on the side the plough rocks to
                p.turn("plough", rot("z", -reach_litter) @ rot("x", side * c["rock_deg"] * push))
                for fl in feelers + palps:
                    rake = c["b_rake_deg"] * push * (1.0 if fl["side"] == side else 0.25)
                    p.turn(fl["bones"][0], rot("y", fl["side"] * rake))
            miss = max(leg_ik(p, leg, np.array([leg["tip"][0], 0.0, leg["tip"][2]])) for leg in legs)
            finish(p)
            return p, miss

        # The forward drive is the body's lunge over planted feet: as much of today's push as
        # the legs reach (a plate cannot slide off the body as today's cubes do).
        lunge = push_vox
        while lunge > 0 and max(frame(f / FPS, lunge)[1] for f in range(0, frames, 3)) > 0.05:
            lunge = max(0.0, lunge - 0.5)
        poses = []
        for f in range(frames):
            p, m = frame(f / FPS, lunge)
            miss = max(miss, m)
            poses.append(p)
        clips.append((f"cropping.{reading}", frames, True, None, poses,
                      {"feet": "planted under where they rest", "worst_planted_foot_miss_voxels": round(miss, 3),
                       "lunge_voxels": round(lunge, 2), "todays_push_voxels": round(push_vox, 2)}))

    # --- walk: a wave of steps passing back along the rows of legs ------------------------------
    w = o["walk"]
    frames = round(w["cycle_s"] * FPS)
    drop = clear + w["squat"]
    reach = []
    for l in legs:
        up, lowb = l["bones"]
        H, K, T = rig.head[rig.i(up)], rig.head[rig.i(lowb)], l["tip"]
        full = 0.97 * (np.linalg.norm(K - H) + np.linalg.norm(T - K))
        reach.append(math.sqrt(max(full ** 2 - (H[1] - drop) ** 2 - (T[2] - H[2]) ** 2, 0.0)))
    stride = w["stride_share"] * 2 * min(reach)
    speed = stride / (w["duty"] * w["cycle_s"])  # voxels a second
    for l, rmax in zip(legs, reach):
        H, T = rig.head[rig.i(l["bones"][0])], l["tip"]
        slack = max(rmax - stride / 2, 0.0)
        l["stance_x"] = H[0] + float(np.clip(T[0] - H[0], -slack, slack))
    for reading in ("a", "b"):
        poses, miss, slide = [], 0.0, 0.0
        for f in range(frames):
            tau = f / frames
            p = Pose(rig)
            p.turn("root", np.eye(3), np.array([0, -drop, 0]))
            for j, nm in enumerate(parts["plates"]):
                ph = 2 * math.pi * (tau - (j - 1) * w["lag"])
                if nm == "plate.1":
                    continue
                if reading == "a":
                    p.turn(nm, rot("z", w["wave_deg"] * math.sin(ph) * (0.5 if nm == "plough" else 1.0)))
                else:
                    p.turn(nm, rot("y", w["sway_deg"] * math.sin(ph) * (0.5 if nm == "plough" else 1.0)))
            for fl in feelers:
                s = w["feeler_deg"] * math.sin(2 * math.pi * tau)
                p.turn(fl["bones"][0], rot("y", s if reading == "a" else s * fl["side"]))
            for l in legs:
                # a: the two legs of a pair step together; b: the right leg half a cycle after
                # the left. Either way each pair steps `lag` of a cycle after the pair in front.
                phi = (tau - l["index"] * w["lag"] + (0.5 if reading == "b" and l["side"] < 0 else 0.0)) % 1.0
                if phi < w["duty"]:
                    x, y = l["stance_x"] + stride * (0.5 - phi / w["duty"]), 0.0
                else:
                    u = (phi - w["duty"]) / (1 - w["duty"])
                    x, y = l["stance_x"] + stride * (-0.5 + u * u * (3 - 2 * u)), w["lift"] * bump(u)
                target = np.array([x, y, l["tip"][2]])
                m = leg_ik(p, l, target)
                if phi < w["duty"]:
                    miss = max(miss, m)
            finish(p)
            poses.append(p)
        clips.append((f"walk.{reading}", frames, True, speed, poses,
                      {"stride_voxels": round(stride, 2), "body_lowered_voxels": round(drop, 2), "duty": w["duty"],
                       "worst_planted_foot_miss_voxels": round(miss, 3)}))
    return clips


PLANS = {"crawler": (crawler_skeleton, crawler_clips)}


# --- weights ---------------------------------------------------------------------------------

def weights(body, rig, owner, blend):
    """Per body cell, each bone's weight: 1 on the bone's own cells, falling to 0 over its
    `blend` voxels of distance through the body, squared; normalised. Returns the cell ids
    grid and a (cells x bones) sparse matrix."""
    from scipy import sparse
    from scipy.sparse.csgraph import dijkstra
    ids, gr = solid_graph(body.solid)
    n = gr.shape[0]
    own = owner[body.solid]
    rows, cols, vals = [], [], []
    for k in range(len(rig)):
        src = np.flatnonzero(own == k)
        if not len(src) or blend[k] <= 0:
            continue
        d = dijkstra(gr, directed=False, indices=src, min_only=True, limit=float(blend[k]))
        m = np.isfinite(d)
        w = (1 - d[m] / blend[k]) ** 2
        keep = w > 1e-4
        rows.append(np.flatnonzero(m)[keep])
        cols.append(np.full(int(keep.sum()), k))
        vals.append(w[keep])
    W = sparse.coo_matrix((np.concatenate(vals), (np.concatenate(rows), np.concatenate(cols))), shape=(n, len(rig))).tocsr()
    s = np.asarray(W.sum(1)).ravel()
    assert (s > 0).all()
    return ids, sparse.diags(1 / s) @ W


def top4(Wd):
    """Dense (n x bones) weights -> joints u8 (n, 4), weights u8 (n, 4) summing to 255."""
    n = len(Wd)
    order = np.argsort(-Wd, axis=1)[:, :4]
    w = np.take_along_axis(Wd, order, 1)
    w = w / w.sum(1, keepdims=True) * 255
    fl = np.floor(w).astype(np.int64)
    rem = 255 - fl.sum(1)
    rank = np.argsort(-(w - fl), axis=1)
    for k in range(4):
        fl[np.arange(n), rank[:, k]] += (rem > k)
    j = np.where(fl > 0, order, 0)
    assert (fl.sum(1) == 255).all()
    return j.astype(np.uint8), fl.astype(np.uint8)


def corner_weights(body, ids, W, corners):
    """A lattice corner's weights: the mean of the body cells round it (the 8 that touch it;
    where none is body, the 64, 512 or 4096 round it: the last for a mesh of 8-voxel cells)."""
    from scipy import sparse
    n = len(corners)
    out = sparse.csr_matrix((n, W.shape[1]))
    todo = np.arange(n)
    gc = corners + body.off
    for r in (1, 2, 4, 8):
        if not len(todo):
            break
        rows, cols = [], []
        for dx in range(-r, r):
            for dy in range(-r, r):
                for dz in range(-r, r):
                    q = gc[todo] + [dx, dy, dz]
                    ok = ((q >= 0) & (q < body.solid.shape)).all(1)
                    c = np.full(len(todo), -1)
                    c[ok] = ids[tuple(q[ok].T)]
                    m = c >= 0
                    rows.append(np.flatnonzero(m))
                    cols.append(c[m])
        inc = sparse.coo_matrix((np.ones(sum(map(len, rows))), (np.concatenate(rows), np.concatenate(cols))), shape=(len(todo), W.shape[0])).tocsr()
        part = inc @ W
        s = np.asarray(part.sum(1)).ravel()
        good = s > 0
        sel = sparse.coo_matrix((np.ones(int(good.sum())), (todo[good], np.flatnonzero(good))), shape=(n, len(todo))).tocsr()
        out = out + sel @ (sparse.diags(np.where(good, 1 / np.maximum(s, 1e-30), 0)) @ part)
        todo = todo[~good]
    assert not len(todo), "a mesh corner far from the body"
    return np.asarray(out.todense())


# --- the mesh --------------------------------------------------------------------------------

def faces(filled, colour, off):
    """Every face between a set cell and an unset one: (corner coordinates (F, 4, 3) in
    lattice units of this grid less `off`, normal (F, 3), colour (F,)), wound anticlockwise
    seen from the unset side."""
    P, N, C = [], [], []
    for a in range(3):
        u, v = (a + 1) % 3, (a + 2) % 3
        for s in (1, -1):
            nb = np.zeros_like(filled)
            src = [slice(None)] * 3
            dst = [slice(None)] * 3
            src[a] = slice(1, None) if s > 0 else slice(None, -1)
            dst[a] = slice(None, -1) if s > 0 else slice(1, None)
            nb[tuple(dst)] = filled[tuple(src)]
            q = np.argwhere(filled & ~nb)
            base = q.astype(np.float64)
            base[:, a] += 1 if s > 0 else 0
            quad = np.zeros((len(q), 4, 3))
            for k, (du, dv) in enumerate([(0, 0), (1, 0), (1, 1), (0, 1)] if s > 0 else [(0, 0), (0, 1), (1, 1), (1, 0)]):
                quad[:, k] = base
                quad[:, k, u] += du
                quad[:, k, v] += dv
            nrm = np.zeros((len(q), 3))
            nrm[:, a] = s
            P.append(quad - off)
            N.append(nrm)
            C.append(colour[tuple(q.T)])
    return np.concatenate(P), np.concatenate(N), np.concatenate(C)


def mesh_of(body, ids, W, level):
    """The drawn cells' exposed faces at `level` (0: stage 1's cells; k: cells of 2^k voxels,
    set where two or more of their children are, in their commonest colour), as shared
    vertices: positions (voxels, on the lattice), normal, colour index, joints, weights, and
    triangles. A vertex is shared by the faces of one colour and one facing at a corner."""
    f = 1 << level
    if level == 0:
        filled, colour, off = body.shell, body.colour, body.off.astype(float)
    else:
        sh = body.shell
        dims = [-(-d // f) for d in sh.shape]
        pad = [(0, dims[a] * f - sh.shape[a]) for a in range(3)]
        blocks = np.pad(sh, pad).reshape(dims[0], f, dims[1], f, dims[2], f)
        filled = blocks.sum((1, 3, 5)) >= 2
        cb = np.pad(body.colour, pad, constant_values=-1).reshape(dims[0], f, dims[1], f, dims[2], f).transpose(0, 2, 4, 1, 3, 5).reshape(*dims, -1)
        ncol = int(body.colour.max()) + 1
        counts = np.stack([(cb == c).sum(-1) for c in range(ncol)], -1)
        colour = counts.argmax(-1)
        off = body.off / f
    quad, nrm, col = faces(filled, colour, off)
    quad *= f
    F = len(quad)
    corner = np.rint(quad.reshape(-1, 3)).astype(np.int64)
    direction = np.repeat((np.abs(nrm) @ [0, 2, 4] + (nrm.sum(1) < 0)).astype(np.int64), 4)
    key = np.c_[corner, direction, np.repeat(col, 4)]
    uniq, inv = np.unique(key, axis=0, return_inverse=True)
    inv = inv.ravel()
    cu, cinv = np.unique(uniq[:, :3], axis=0, return_inverse=True)
    j, w = top4(corner_weights(body, ids, W, cu))
    quads = inv.reshape(F, 4)
    tris = np.concatenate([quads[:, [0, 1, 2]], quads[:, [0, 2, 3]]])
    dirs = np.array([[1, 0, 0], [-1, 0, 0], [0, 1, 0], [0, -1, 0], [0, 0, 1], [0, 0, -1]], float)
    return {"p": uniq[:, :3].astype(float), "n": dirs[uniq[:, 3]], "c": uniq[:, 4], "j": j[cinv.ravel()], "w": w[cinv.ravel()],
            "t": tris.astype(np.uint32), "faces": F}


# --- checks ----------------------------------------------------------------------------------

def frame_matrices(poses):
    """(frames, bones, 3, 4) world maps, voxels."""
    out = np.zeros((len(poses), len(poses[0].rig), 3, 4))
    for f, p in enumerate(poses):
        for k, (A, b) in enumerate(p.matrices()):
            out[f, k, :, :3] = A
            out[f, k, :, 3] = b
    return out


def tearing(body, ids, W, M, names):
    """How far neighbouring drawn voxels pull apart under a clip: per frame, the distances
    between the skinned middles of every pair of drawn cells that share a face (1 at rest).
    The fine pass widens a face up to twice its edge, so a pair over 2 apart can show a gap."""
    sh = body.shell
    cells = np.argwhere(sh)
    Wd = np.asarray(W[ids[tuple(cells.T)]].todense())
    j, w = top4(Wd)
    wf = w.astype(np.float64) / 255
    mid = cells + 0.5 - body.off
    lut = np.full(sh.shape, -1, np.int64)
    lut[tuple(cells.T)] = np.arange(len(cells))
    pairs = []
    for a in range(3):
        d = np.zeros(3, np.int64)
        d[a] = 1
        q = cells + d
        ok = (q < sh.shape).all(1)
        o_ = np.full(len(cells), -1)
        o_[ok] = lut[tuple(q[ok].T)]
        m = o_ >= 0
        pairs.append(np.c_[np.flatnonzero(m), o_[m]])
    pairs = np.concatenate(pairs)
    hom = np.c_[mid, np.ones(len(mid))]
    rows = []
    for f in range(len(M)):
        pos = np.zeros((len(mid), 3))
        for k in range(4):
            pos += wf[:, k, None] * np.einsum("nij,nj->ni", M[f][j[:, k]], hom)
        d = np.linalg.norm(pos[pairs[:, 0]] - pos[pairs[:, 1]], axis=1)
        over = d > 2.0
        where = {}
        for b in j[pairs[over, 0], 0]:
            where[names[b]] = where.get(names[b], 0) + 1
        rows.append({"frame": f, "max": float(d.max()), "p999": float(np.quantile(d, 0.999)), "over_1_5": int((d > 1.5).sum()),
                     "over_2": int(over.sum()), "min": float(d.min()), "over_2_by_heaviest_bone": where})
    worst = max(rows, key=lambda r: (r["over_2"], r["over_1_5"], r["max"]))
    return {"pairs": int(len(pairs)), "worst_frame": worst["frame"], "worst": worst,
            "max_over_clip": max(r["max"] for r in rows), "frames_with_pairs_over_2": sum(r["over_2"] > 0 for r in rows)}


# --- exports ---------------------------------------------------------------------------------

VERTEX = np.dtype([("p", "<f4", 3), ("c", "u1", 4), ("j", "u1", 4), ("w", "u1", 4), ("pad", "u1", 8)])


def to_cm(M, unit):
    """(frames, bones, 3, 4) world maps in voxels -> FRIG's column-major 4 x 4, metres."""
    F, B = M.shape[:2]
    out = np.zeros((F, B, 4, 4), "<f4")
    out[:, :, :3, :3] = M[:, :, :, :3]
    out[:, :, :3, 3] = M[:, :, :, 3] * unit
    out[:, :, 3, 3] = 1
    return out.transpose(0, 1, 3, 2).copy()


def write_frig(out, name, unit, length_m, bones, meshes, clips, extra):
    """`bones`: [(name, parent, head, tail)] in voxels; `meshes`: [(name, mesh, rgb table)];
    `clips`: [(name, loop, speed_mps or None, (frames, bones, 3, 4) in voxels, note)]."""
    out.mkdir(parents=True, exist_ok=True)
    doc = {"format": "FRIG1", "units": "m", "length_m": length_m, "vertex_stride": 32, "reserved_tail_bytes": 8,
           "bones": [{"name": n, "parent": int(p), "head": (np.asarray(h) * unit).tolist(), "tail": (np.asarray(t) * unit).tolist()} for n, p, h, t in bones],
           "meshes": [], "clips": []}
    doc.update(extra)
    for mname, m, rgb in meshes:
        v = np.zeros(len(m["p"]), VERTEX)
        # A face stands EPS inside its lattice plane, so the engine's voxeliser (a voxel is set
        # when its middle is within half a voxel of the surface) sets the cell behind the face
        # and never the empty one in front of it: the chain's finest level is the model itself.
        v["p"] = (m["p"] - EPS * m["n"]) * unit
        v["c"][:, :3] = rgb[m["c"]]
        v["c"][:, 3] = 255
        v["j"], v["w"] = m["j"], m["w"]
        file = f"{mname}.bin"
        with (out / file).open("wb") as f:
            f.write(v.tobytes())
            f.write(m["t"].astype("<u4").tobytes())
        doc["meshes"].append({"name": mname, "vertices": int(len(v)), "triangles": int(len(m["t"])), "file": file})
    for cname, loop, speed, M, note in clips:
        file = f"{cname}.bin"
        (out / file).write_bytes(to_cm(M, unit).tobytes())
        e = {"name": cname, "fps": FPS, "frames": int(len(M)), "loop": bool(loop), "file": file}
        if speed is not None:
            e["speed_mps"] = float(speed)
        e.update(note)
        doc["clips"].append(e)
    (out / "rig.json").write_text(json.dumps(doc, indent=1) + "\n")
    return doc


def quat(R):
    """A rotation matrix's quaternion (x, y, z, w)."""
    t = np.trace(R)
    if t > 0:
        s = math.sqrt(t + 1) * 2
        q = [(R[2, 1] - R[1, 2]) / s, (R[0, 2] - R[2, 0]) / s, (R[1, 0] - R[0, 1]) / s, s / 4]
    else:
        i = int(np.argmax(np.diag(R)))
        j, k = (i + 1) % 3, (i + 2) % 3
        s = math.sqrt(max(1 + R[i, i] - R[j, j] - R[k, k], 1e-12)) * 2
        q = [0.0] * 4
        q[i] = s / 4
        q[j] = (R[j, i] + R[i, j]) / s
        q[k] = (R[k, i] + R[i, k]) / s
        q[3] = (R[k, j] - R[j, k]) / s
    q = np.array(q)
    return q / np.linalg.norm(q)


def write_glb(path, name, unit, rig, mesh, rgb, clips):
    """glTF 2.0 binary: one skinned mesh (palette texture, nearest), joints as nodes (rest:
    a translation each, no turn), one animation a clip (each joint's translation and rotation
    at 60 fps, the loop's first frame again at its end). `clips`: [(name, speed_mps, poses)]."""
    import io
    from PIL import Image
    blob = bytearray()
    views, accessors = [], []

    def add(data, ctype, kind, target=None, normalized=False, minmax=False):
        while len(blob) % 4:
            blob.append(0)
        a = np.ascontiguousarray(data)
        views.append({"buffer": 0, "byteOffset": len(blob), "byteLength": a.nbytes, **({"target": target} if target else {})})
        blob.extend(a.tobytes())
        acc = {"bufferView": len(views) - 1, "componentType": ctype, "count": len(a), "type": kind}
        if normalized:
            acc["normalized"] = True
        if minmax:
            acc["min"], acc["max"] = np.atleast_1d(a.min(0)).tolist(), np.atleast_1d(a.max(0)).tolist()
        accessors.append(acc)
        return len(accessors) - 1

    ncol = len(rgb)
    side = int(math.ceil(math.sqrt(ncol)))
    tex = np.zeros((side, side, 3), np.uint8)
    tex.reshape(-1, 3)[:ncol] = rgb
    png = io.BytesIO()
    Image.fromarray(tex).save(png, "PNG")
    uv = np.c_[(mesh["c"] % side + 0.5) / side, (mesh["c"] // side + 0.5) / side].astype("<f4")
    prim = {"attributes": {
        "POSITION": add((mesh["p"] * unit).astype("<f4"), 5126, "VEC3", 34962, minmax=True),
        "NORMAL": add(mesh["n"].astype("<f4"), 5126, "VEC3", 34962),
        "TEXCOORD_0": add(uv, 5126, "VEC2", 34962),
        "JOINTS_0": add(mesh["j"], 5121, "VEC4", 34962),
        "WEIGHTS_0": add(mesh["w"], 5121, "VEC4", 34962, normalized=True)},
        "indices": add(mesh["t"].astype("<u4").ravel(), 5125, "SCALAR", 34963), "material": 0}
    while len(blob) % 4:
        blob.append(0)
    views.append({"buffer": 0, "byteOffset": len(blob), "byteLength": len(png.getvalue())})
    blob.extend(png.getvalue())
    image_view = len(views) - 1
    n = len(rig)
    ibm = np.tile(np.eye(4, dtype="<f4"), (n, 1, 1))
    for k in range(n):
        ibm[k, 3, :3] = -rig.head[k] * unit  # column-major: the translation is the last column
    nodes = [{"name": name, "mesh": 0, "skin": 0}]
    for k in range(n):
        rel = rig.head[k] - (rig.head[rig.parent[k]] if rig.parent[k] >= 0 else 0)
        node = {"name": rig.names[k], "translation": (rel * unit).tolist()}
        kids = [c + 1 for c in range(n) if rig.parent[c] == k]
        if kids:
            node["children"] = kids
        nodes.append(node)
    roots = [k + 1 for k in range(n) if rig.parent[k] < 0]
    doc = {"asset": {"version": "2.0", "generator": "cubarium art/gen/tools/org_rig.py"}, "scene": 0,
           "scenes": [{"name": name, "nodes": [0] + roots}], "nodes": nodes,
           "meshes": [{"name": name, "primitives": [prim]}],
           "skins": [{"name": f"{name} skeleton", "joints": list(range(1, n + 1)), "inverseBindMatrices": add(ibm.reshape(n, 16), 5126, "MAT4"), "skeleton": roots[0]}],
           "materials": [{"name": "the art's colours", "pbrMetallicRoughness": {"baseColorTexture": {"index": 0}, "metallicFactor": 0.0, "roughnessFactor": 0.9}}],
           "textures": [{"sampler": 0, "source": 0}], "samplers": [{"magFilter": 9728, "minFilter": 9728, "wrapS": 33071, "wrapT": 33071}],
           "images": [{"bufferView": image_view, "mimeType": "image/png"}], "animations": []}
    for cname, speed, poses in clips:
        frames = len(poses)
        clock = add((np.arange(frames + 1) / FPS).astype("<f4"), 5126, "SCALAR", minmax=True)
        anim = {"name": cname, "channels": [], "samplers": []}
        if speed is not None:
            anim["extras"] = {"speed_mps": float(speed)}
        seq = poses + poses[:1]
        for k in range(n):
            rel = rig.head[k] - (rig.head[rig.parent[k]] if rig.parent[k] >= 0 else 0)
            tr = np.array([(rel + p.d[k]) * unit for p in seq], "<f4")
            qs = []
            for p in seq:
                q = quat(p.R[k])
                if qs and q @ qs[-1] < 0:
                    q = -q
                qs.append(q)
            qs = np.array(qs, "<f4")
            moving_t = np.abs(tr - tr[0]).max() > 1e-9 or np.abs(tr[0] - rel * unit).max() > 1e-9
            moving_r = np.abs(qs - [0, 0, 0, 1]).max() > 1e-7
            for prop, data, kind, on in (("translation", tr, "VEC3", moving_t), ("rotation", qs, "VEC4", moving_r)):
                if on:
                    anim["samplers"].append({"input": clock, "output": add(data, 5126, kind), "interpolation": "LINEAR"})
                    anim["channels"].append({"sampler": len(anim["samplers"]) - 1, "target": {"node": k + 1, "path": prop}})
        doc["animations"].append(anim)
    doc["bufferViews"], doc["accessors"] = views, accessors
    while len(blob) % 4:
        blob.append(0)
    doc["buffers"] = [{"byteLength": len(blob)}]
    js = json.dumps(doc, separators=(",", ":")).encode()
    js += b" " * ((-len(js)) % 4)
    total = 12 + 8 + len(js) + 8 + len(blob)
    pathlib.Path(path).write_bytes(struct.pack("<III", 0x46546C67, 2, total) + struct.pack("<II", len(js), 0x4E4F534A) + js
                                   + struct.pack("<II", len(blob), 0x004E4942) + bytes(blob))
    return total


def today_frig(a, o, out):
    """Today's coarse model (stage 1's NAME-today.fvx: the adult bin in the app's colours) and
    its `.rig`'s clips as a FRIG1 folder: one bone a cell, moved rigidly, each clip sampled at
    60 fps (and its feeding clip again as `graze`), so the two rigs draw by one path."""
    import rig_read
    per, names, cells, mat = read_fvx(a.run / a.name / "models" / f"{a.name}-today.fvx")
    assert per == 1
    old = rig_read.read_rig(REPO / o["today_rig"])
    b = old["bins"][-1]
    bone_at = {(x, y, z): k for x, y, z, k in b["cells"]}
    body = Body(cells, mat, 1)
    body.cells, body.shift = cells, np.zeros(3, np.int64)  # today's own anchor: no recentring
    body.off = np.array([Body.PAD - cells[:, 0].min(), Body.PAD, Body.PAD - cells[:, 2].min()])
    quad, nrm, col = faces(body.shell, body.colour, body.off.astype(float))
    F = len(quad)
    cell_of = np.floor(quad.mean(1) - nrm * 0.5).astype(int)
    bone = np.array([bone_at.get(tuple(c), 0) for c in cell_of])
    m = {"p": quad.reshape(-1, 3), "n": np.repeat(nrm, 4, 0), "c": np.repeat(col, 4),
         "j": np.c_[np.repeat(bone, 4), np.zeros((F * 4, 3), int)].astype(np.uint8),
         "w": np.tile(np.array([255, 0, 0, 0], np.uint8), (F * 4, 1)),
         "t": np.concatenate([np.arange(F)[:, None] * 4 + [0, 1, 2], np.arange(F)[:, None] * 4 + [0, 2, 3]]).astype(np.uint32)}
    rgb = np.array([[int(n[i:i + 2], 16) for i in (0, 2, 4)] for n in names], np.uint8)
    heads = b["heads"] * b["scale"]
    bones = [(n, -1 if p is None else p, heads[k], heads[k] + [0.25, 0, 0]) for k, (n, p) in enumerate(old["bones"])]
    clips = []
    for ci, c in enumerate(old["clips"]):
        secs = c["frames"] / c["fps"]
        frames = round(secs * FPS)
        M = np.zeros((frames, len(bones), 3, 4))
        for f in range(frames):
            s = f / FPS * c["fps"]
            f0 = int(math.floor(s)) % c["frames"]
            f1, u = (f0 + 1) % c["frames"], s - math.floor(s)
            pa, pb = rig_read.pose(old, len(old["bins"]) - 1, ci, f0), rig_read.pose(old, len(old["bins"]) - 1, ci, f1)
            for k in range(len(bones)):
                # between two of today's frames: the mean turn, made a pure turn again
                uu, _, vv = np.linalg.svd(pa[k][0] * (1 - u) + pb[k][0] * u)
                M[f, k, :, :3] = uu @ vv
                M[f, k, :, 3] = pa[k][1] * (1 - u) + pb[k][1] * u
        clips.append((c["state"], c["mode"] == 0, None, M, {"today_fps": c["fps"], "today_frames": c["frames"], "today_mode": c["mode"]}))
        if c["state"] == "cropping":
            clips.append(("graze", True, None, M, {"same_as": "cropping"}))
    lo, hi = cells.min(0), cells.max(0) + 1
    doc = write_frig(out, a.name + "-today", WORLD_M, float((hi[0] - lo[0]) * WORLD_M), bones, [("full", m, rgb)], clips,
                     {"per_world": 1, "levels": 1, "box_voxels": [lo.tolist(), hi.tolist()], "source": o["today_rig"]})
    return doc


def validate(out, nb):
    """Read the FRIG1 folder back: sizes match rig.json, weights sum to 255, joints are bones,
    every matrix finite and a pure turn (bones keep their length)."""
    doc = json.loads((out / "rig.json").read_text())
    res = {"bones": len(doc["bones"]), "meshes": [], "clips": []}
    assert len(doc["bones"]) == nb <= MAX_BONES
    for m in doc["meshes"]:
        raw = (out / m["file"]).read_bytes()
        assert len(raw) == m["vertices"] * 32 + m["triangles"] * 12, m
        v = np.frombuffer(raw, VERTEX, m["vertices"])
        t = np.frombuffer(raw, "<u4", m["triangles"] * 3, m["vertices"] * 32)
        assert (v["w"].astype(int).sum(1) == 255).all() and v["j"].max() < nb and t.max() < m["vertices"] and np.isfinite(v["p"]).all()
        res["meshes"].append({"name": m["name"], "vertices": m["vertices"], "triangles": m["triangles"],
                              "box_m": [v["p"].min(0).round(4).tolist(), v["p"].max(0).round(4).tolist()],
                              "influences_mean": float((v["w"] > 0).sum(1).mean())})
    for c in doc["clips"]:
        M = np.fromfile(out / c["file"], "<f4").reshape(c["frames"], nb, 4, 4).transpose(0, 1, 3, 2)
        A = M[:, :, :3, :3].astype(np.float64)
        err = np.abs(A @ A.transpose(0, 1, 3, 2) - np.eye(3)).max()
        assert np.isfinite(M).all() and err < 1e-4, (c["name"], err)
        res["clips"].append({"name": c["name"], "frames": c["frames"], "seconds": c["frames"] / c["fps"], "turn_error": float(err)})
    return res


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("name")
    ap.add_argument("--seed")
    ap.add_argument("--run", type=pathlib.Path, default=RUN)
    ap.add_argument("--out", type=pathlib.Path)
    ap.add_argument("--plain", default="", help="which reading takes each clip's plain name: walk=a,cropping=b")
    ap.add_argument("--no-today", action="store_true")
    ap.add_argument("--install", type=pathlib.Path, help="copy the FRIG1 folder (rig.json and the files it names) into this game folder, e.g. assets/fine-rigs/NAME")
    ap.add_argument("--measure", action="store_true", help="stop after the skeleton: print what was measured")
    a = ap.parse_args()
    need_scipy()
    o = dict(ORGANISMS[a.name])
    seed = a.seed or o["seed"]
    out = (a.out or MAIN / f"art/gen/runs/{a.name}-rig").resolve()
    out.mkdir(parents=True, exist_ok=True)
    per, names, cells, mat = read_fvx(a.run / a.name / "models" / f"{a.name}-seed{seed}.fvx")
    o["per_world"] = per
    unit = WORLD_M / per
    rgb = np.array([[int(n[i:i + 2], 16) for i in (0, 2, 4)] for n in names], np.uint8)
    body = Body(cells, mat, o["seal"])
    log(f"{a.name} seed {seed}: {len(cells)} drawn voxels of {unit * 1000:.3f} mm, sealed body {int(body.solid.sum())} voxels")
    rep = {"organism": a.name, "seed": seed, "voxel_m": unit, "per_world": per, "drawn_voxels": int(len(cells)),
           "sealed_body_voxels": int(body.solid.sum()), "shift_voxels": body.shift.tolist()}
    skeleton, clip_maker = PLANS[o["plan"]]
    rig, owner, blend, parts = skeleton(body, o, rep)
    assert len(rig) <= MAX_BONES, f"{len(rig)} bones, the fine pass takes {MAX_BONES}"
    rep["bones"] = [{"name": n, "parent": rig.names[p] if p >= 0 else None, "head": np.round(h, 2).tolist(), "tail": np.round(t, 2).tolist(), "blend": float(bl)}
                    for n, p, h, t, bl in zip(rig.names, rig.parent, rig.head, rig.tail, blend)]
    log(f"skeleton: {len(rig)} bones; grooves {rep['grooves_found']}; limbs below y {rep['limb_cut']}")
    if a.measure:
        print(json.dumps(rep, indent=1))
        return
    ids, W = weights(body, rig, owner, blend)
    log("weights solved")
    made = clip_maker(rig, parts, o, rep)
    plain = {"walk": "a", "cropping": "a", **o.get("plain", {})}
    plain.update(dict(kv.split("=") for kv in a.plain.split(",") if kv))
    clips, glb_clips = [], []
    rep["clips"] = {}
    for cname, frames, loop, speed, poses, note in made:
        M = frame_matrices(poses)
        note = dict(note)
        note["reading"] = cname.rsplit(".", 1)[1]
        tear = tearing(body, ids, W, M, rig.names)
        rep["clips"][cname] = {"frames": frames, "seconds": frames / FPS, **note, "voxels_pulled_apart": tear}
        speed_m = None if speed is None else speed * unit
        clips.append((cname, loop, speed_m, M, note))
        glb_clips.append((cname, speed_m, poses))
        base, reading = cname.rsplit(".", 1)
        if plain.get(base) == reading:
            alias = [base] + (["graze"] if base == "cropping" else [])
            for nm in alias:
                clips.append((nm, loop, speed_m, M, {**note, "same_as": cname}))
                glb_clips.append((nm, speed_m, poses))
        log(f"clip {cname}: {frames} frames, pulled apart at worst {tear['max_over_clip']:.2f} voxels, {tear['frames_with_pairs_over_2']} frames with a pair over 2")
    # The row's `finest` (default 0): the full mesh is the model's cells of 2^finest voxels and
    # the rig's per_world is stage 1's over 2^finest; half and quarter are the next two levels.
    finest = int(o.get("finest", 0))
    assert per >> finest >= 1 and (per >> finest) << finest == per, (per, finest)
    meshes = [(nm, mesh_of(body, ids, W, finest + k), rgb) for k, nm in enumerate(("full", "half", "quarter"))]
    log("meshes: " + ", ".join(f"{nm} {len(m['p'])} vertices {len(m['t'])} triangles" for nm, m, _ in meshes))
    length_m = float((cells[:, 0].max() + 1 - cells[:, 0].min()) * unit)
    bones = [(rig.names[k], rig.parent[k], rig.head[k], rig.tail[k]) for k in range(len(rig))]
    write_frig(out / "rig", a.name, unit, length_m, bones, meshes, clips,
               {"per_world": per >> finest, "levels": int(math.log2(per >> finest)) + 1, "organism": a.name, "seed": seed, "plain_names": plain})
    rep["frig"] = validate(out / "rig", len(rig))
    size = write_glb(out / f"{a.name}-rigged.glb", a.name, unit, rig, meshes[0][1], rgb, glb_clips)
    rep["glb_bytes"] = size
    if not a.no_today and o.get("today_rig"):
        doc = today_frig(a, o, out / "today")
        rep["today"] = {"bones": [b["name"] for b in doc["bones"]], "clips": [(c["name"], c["frames"], c["fps"]) for c in doc["clips"]],
                        "validated": validate(out / "today", len(doc["bones"]))}
    (out / "report.json").write_text(json.dumps(rep, indent=1) + "\n")
    log(f"wrote {out}")
    if a.install:
        install_frig(out / "rig", a.install)


def install_frig(src: pathlib.Path, dest: pathlib.Path):
    """Copy a FRIG1 folder's rig.json and the files it names (meshes, clips, tints.json when
    present) into the game folder `dest`, replacing what was there."""
    import shutil
    doc = json.loads((src / "rig.json").read_text())
    names = ["rig.json"] + [x["file"] for x in doc.get("meshes", []) + doc.get("clips", [])]
    names += [n for n in ("tints.json",) if (src / n).exists()]
    dest = dest.resolve()
    dest.mkdir(parents=True, exist_ok=True)
    for old in dest.iterdir():
        if old.is_file():
            old.unlink()
    for n in names:
        shutil.copy2(src / n, dest / n)
    log(f"installed {len(names)} files into {dest}")


if __name__ == "__main__":
    main()
