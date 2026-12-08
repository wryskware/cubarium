"""Voxel helpers for the Veilhound candidate model (plain Python + numpy, no Blender), copied from
the bird kit (/build/scratch/BIRD/models/slat-throat/voxkit.py) with `main_piece` and `write_bones` added.

- `Vox`: a dense grid of material ids at the fine voxel, painted with implicit shapes.
- `write_glb`: the grid as binary glTF in the form of the repository's
  `crates/cubarium/examples/fine_voxel_export.rs` (copied rule for rule): metres, y up, the
  anchor at the origin, the model's z as glTF -z, only open faces, coplanar faces of one colour
  merged to rectangles, linear `COLOR_0` on one matte material, and each glowing colour its own
  primitive whose material's `emissiveFactor` is that colour.
- `level`: a coarser level of the fine path's chain (ball fill, majority colour), to show what
  the game would draw zoomed out.
- `cvm_cells`: the committed `.cvm` reader, copied from `scripts/blender/compare_bakes.py`.

Frame: x forward (the animal faces +x), y up, z to its side. Coordinates are fine voxels; cell
(i, j, k) covers [i, i + 1) on each axis and is tested at its centre.
"""

import json
import struct

import numpy as np

WORLD_M = 0.125


def srgb_linear(hexcode):
    h = hexcode.lstrip("#")
    out = []
    for i in (0, 2, 4):
        c = int(h[i:i + 2], 16) / 255.0
        out.append(c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4)
    return out


def unit(v):
    v = np.asarray(v, float)
    return v / np.linalg.norm(v)


class Vox:
    def __init__(self, lo, hi, materials):
        """`materials`: [(name, '#RRGGBB', glows)]; ids are 1-based in the grid."""
        self.lo = np.array(lo, int)
        self.dims = np.array(hi, int) - self.lo
        self.g = np.zeros(self.dims, np.uint8)
        self.f = np.zeros(self.dims, np.uint8)  # feature ids, for counting
        self.materials = materials
        self.mid = {m[0]: i + 1 for i, m in enumerate(materials)}
        self.features = []
        ax = [np.arange(self.lo[a], self.lo[a] + self.dims[a], dtype=np.float32) + 0.5 for a in range(3)]
        self.X = ax[0][:, None, None]
        self.Y = ax[1][None, :, None]
        self.Z = ax[2][None, None, :]

    # --- shapes: each returns a boolean mask (and helpers some coordinate) ------------------
    def rel(self, c):
        return self.X - c[0], self.Y - c[1], self.Z - c[2]

    def ell(self, c, r, axes=None):
        """Ellipsoid at `c` with radii `r` along `axes` (rows: its own unit axes; default xyz)."""
        dx, dy, dz = self.rel(c)
        if axes is None:
            return (dx / r[0]) ** 2 + (dy / r[1]) ** 2 + (dz / r[2]) ** 2 <= 1.0
        s = 0.0
        for k in range(3):
            a = axes[k]
            s = s + ((a[0] * dx + a[1] * dy + a[2] * dz) / r[k]) ** 2
        return s <= 1.0

    def ell_normal_dot(self, c, r, d, axes=None):
        """The ellipsoid's outward normal direction at each cell, dotted with unit `d`."""
        dx, dy, dz = self.rel(c)
        if axes is None:
            g = [dx / r[0] ** 2, dy / r[1] ** 2, dz / r[2] ** 2]
        else:
            g = [0.0, 0.0, 0.0]
            for k in range(3):
                a = axes[k]
                q = (a[0] * dx + a[1] * dy + a[2] * dz) / r[k] ** 2
                for i in range(3):
                    g[i] = g[i] + a[i] * q
        n = np.sqrt(g[0] ** 2 + g[1] ** 2 + g[2] ** 2) + 1e-9
        return (g[0] * d[0] + g[1] * d[1] + g[2] * d[2]) / n

    def cap(self, a, b, r0, r1=None):
        """A round tube from `a` to `b`, radius `r0` at a to `r1` at b."""
        r1 = r0 if r1 is None else r1
        a, b = np.asarray(a, float), np.asarray(b, float)
        ab = b - a
        L2 = float(ab @ ab)
        dx, dy, dz = self.rel(a)
        t = np.clip((dx * ab[0] + dy * ab[1] + dz * ab[2]) / L2, 0.0, 1.0)
        d2 = (dx - t * ab[0]) ** 2 + (dy - t * ab[1]) ** 2 + (dz - t * ab[2]) ** 2
        return d2 <= (r0 + (r1 - r0) * t) ** 2

    def slat(self, a, b, n, w0, w1, th):
        """A stiff flat bar from `a` to `b`: `th` thick along `n` (made perpendicular to the
        bar), `w0` wide at a to `w1` at b, both ends rounded in its plane. Returns the mask and
        each cell's distance along the bar from a (past b on the rounded end)."""
        a, b = np.asarray(a, float), np.asarray(b, float)
        ab = b - a
        L = float(np.linalg.norm(ab))
        d = ab / L
        n = np.asarray(n, float)
        n = unit(n - (n @ d) * d)
        dx, dy, dz = self.rel(a)
        s = dx * d[0] + dy * d[1] + dz * d[2]
        u = dx * n[0] + dy * n[1] + dz * n[2]
        t = np.clip(s / L, 0.0, 1.0)
        px, py, pz = dx - t * ab[0], dy - t * ab[1], dz - t * ab[2]
        inplane2 = px ** 2 + py ** 2 + pz ** 2 - u ** 2
        half = 0.5 * (w0 + (w1 - w0) * t)
        return (np.abs(u) <= 0.5 * th) & (inplane2 <= half ** 2), s

    def paint(self, mask, material, feature):
        if feature not in self.features:
            self.features.append(feature)
        self.g[mask] = self.mid[material]
        self.f[mask] = self.features.index(feature) + 1

    # --- reports ---------------------------------------------------------------------------
    def bounds(self, skip_features=()):
        occ = self.g > 0
        for name in skip_features:
            if name in self.features:
                occ &= self.f != self.features.index(name) + 1
        idx = np.nonzero(occ)
        lo = [int(i.min()) + int(self.lo[a]) for a, i in enumerate(idx)]
        hi = [int(i.max()) + 1 + int(self.lo[a]) for a, i in enumerate(idx)]
        return lo, hi

    def feature_counts(self):
        c = np.bincount(self.f.ravel(), minlength=len(self.features) + 1)
        return {name: int(c[i + 1]) for i, name in enumerate(self.features)}

    def material_counts(self):
        c = np.bincount(self.g.ravel(), minlength=len(self.materials) + 1)
        return {m[0]: int(c[i + 1]) for i, m in enumerate(self.materials)}

    def loose(self):
        """Voxels not joined face to face to the biggest piece (floating bits)."""
        occ = self.g > 0
        left = occ.copy()
        sizes = []
        while left.any():
            seed = tuple(np.argwhere(left)[0])
            r = np.zeros_like(occ)
            r[seed] = True
            count = 1
            while True:
                n = r.copy()
                n[1:] |= r[:-1]
                n[:-1] |= r[1:]
                n[:, 1:] |= r[:, :-1]
                n[:, :-1] |= r[:, 1:]
                n[:, :, 1:] |= r[:, :, :-1]
                n[:, :, :-1] |= r[:, :, 1:]
                n &= occ
                c = int(n.sum())
                r = n
                if c == count:
                    break
                count = c
            sizes.append(count)
            left &= ~r
            if len(sizes) > 40:
                break
        sizes.sort(reverse=True)
        return sizes


# --- glTF ------------------------------------------------------------------------------------

def _merge(M):
    """Open faces of one slice (material + 1, 0 none), [u, v], as rectangles (i, j, w, h, m)."""
    nu, nv = M.shape
    A = np.zeros((nv, nu + 2), M.dtype)
    A[:, 1:-1] = M.T
    flat = A.ravel()
    ch = np.nonzero(flat[1:] != flat[:-1])[0] + 1
    starts, ends = ch[:-1], ch[1:]
    vals = flat[starts]
    keep = vals != 0
    starts, ends, vals = starts[keep], ends[keep], vals[keep]
    js = (starts // (nu + 2)).tolist()
    i0 = (starts % (nu + 2) - 1).tolist()
    ws = (ends - starts).tolist()
    vals = vals.tolist()
    rects, prev, prev_j = [], {}, -2
    idx, n = 0, len(js)
    while idx < n:
        jj, cur = js[idx], {}
        while idx < n and js[idx] == jj:
            key = (i0[idx], ws[idx], vals[idx])
            cur[key] = prev.pop(key) if (jj == prev_j + 1 and key in prev) else jj
            idx += 1
        for key, j0 in prev.items():
            rects.append((key[0], j0, key[1], prev_j - j0 + 1, key[2]))
        prev, prev_j = cur, jj
    for key, j0 in prev.items():
        rects.append((key[0], j0, key[1], prev_j - j0 + 1, key[2]))
    return rects


def write_glb(path, g, lo, voxel_m, materials, name):
    """`g`: uint8 [x, y, z], 0 empty, else material id (1-based into `materials`)."""
    lo = np.asarray(lo, float)
    quads = []  # d, side, plane, i, j, w, h, m
    for d in range(3):
        u, v = (d + 1) % 3, (d + 2) % 3
        G = g.transpose(d, u, v)
        for side in (0, 1):
            nb = np.zeros_like(G)
            if side:
                nb[:-1] = G[1:]
            else:
                nb[1:] = G[:-1]
            F = np.where(nb == 0, G, 0)
            for k in np.nonzero(F.any(axis=(1, 2)))[0]:
                for (i, j, w, h, m) in _merge(F[k]):
                    quads.append((d, side, int(k) + side, i, j, w, h, m))
    Q = np.array(quads, dtype=np.int64)
    n = len(Q)
    d, side, plane = Q[:, 0], Q[:, 1], Q[:, 2]
    i, j, w, h, m = Q[:, 3], Q[:, 4], Q[:, 5], Q[:, 6], Q[:, 7]
    u, v = (d + 1) % 3, (d + 2) % 3
    P = np.zeros((n, 4, 3))
    rows = np.arange(n)
    for c, (x, y) in enumerate(((i, j), (i + w, j), (i + w, j + h), (i, j + h))):
        P[rows, c, d] = plane
        P[rows, c, u] = x
        P[rows, c, v] = y
    P = (P + lo) * voxel_m
    P[:, :, 2] *= -1.0
    N = np.zeros((n, 3))
    N[rows, d] = np.where(side == 1, 1.0, -1.0)
    N[:, 2] *= -1.0
    e1, e2 = P[:, 1] - P[:, 0], P[:, 3] - P[:, 0]
    flip = (np.cross(e1, e2) * N).sum(axis=1) < 0
    P[flip] = P[flip][:, [0, 3, 2, 1]]

    colours = [srgb_linear(c) for _, c, _ in materials]
    prim_of = np.zeros(len(materials) + 1, int)
    prims = [None]
    for k, (_, _, glows) in enumerate(materials):
        if glows:
            prim_of[k + 1] = len(prims)
            prims.append(colours[k])
    which = prim_of[m]
    bin_, views, accessors, mats, primitives = bytearray(), [], [], [], []

    def push(data, target):
        while len(bin_) % 4:
            bin_.append(0)
        views.append({"buffer": 0, "byteOffset": len(bin_), "byteLength": len(data), "target": target})
        bin_.extend(data)
        return len(views) - 1

    cols = np.array([[0, 0, 0]] + colours)
    for p, emissive in enumerate(prims):
        sel = which == p
        if not sel.any():
            continue
        pos = P[sel].reshape(-1, 3).astype("<f4")
        nor = np.repeat(N[sel], 4, axis=0).astype("<f4")
        col = np.repeat(cols[m[sel]], 4, axis=0).astype("<f4")
        base = (np.arange(int(sel.sum())) * 4)[:, None]
        ind = (base + np.array([0, 1, 2, 0, 2, 3])[None, :]).astype("<u4").ravel()
        first = len(accessors)
        accessors.append({"bufferView": push(pos.tobytes(), 34962), "componentType": 5126, "count": len(pos),
                          "type": "VEC3", "min": pos.min(axis=0).tolist(), "max": pos.max(axis=0).tolist()})
        accessors.append({"bufferView": push(nor.tobytes(), 34962), "componentType": 5126, "count": len(nor), "type": "VEC3"})
        accessors.append({"bufferView": push(col.tobytes(), 34962), "componentType": 5126, "count": len(col), "type": "VEC3"})
        accessors.append({"bufferView": push(ind.tobytes(), 34963), "componentType": 5125, "count": len(ind), "type": "SCALAR"})
        mat = {"name": "matte", "pbrMetallicRoughness": {"metallicFactor": 0.0, "roughnessFactor": 1.0}}
        if emissive is not None:
            mat["name"] = "light"
            mat["emissiveFactor"] = [float(x) for x in emissive]
        mats.append(mat)
        primitives.append({"attributes": {"POSITION": first, "NORMAL": first + 1, "COLOR_0": first + 2},
                           "indices": first + 3, "material": len(mats) - 1})
    while len(bin_) % 4:
        bin_.append(0)
    doc = {
        "asset": {"version": "2.0", "generator": "Veilhound candidate model (after cubarium fine_voxel_export)"},
        "scene": 0, "scenes": [{"nodes": [0]}], "nodes": [{"mesh": 0, "name": name}],
        "meshes": [{"name": name, "primitives": primitives}], "materials": mats,
        "accessors": accessors, "bufferViews": views, "buffers": [{"byteLength": len(bin_)}],
    }
    text = json.dumps(doc, separators=(",", ":")).encode()
    text += b" " * (-len(text) % 4)
    total = 12 + 8 + len(text) + 8 + len(bin_)
    with open(path, "wb") as fh:
        fh.write(b"glTF" + struct.pack("<II", 2, total))
        fh.write(struct.pack("<I", len(text)) + b"JSON" + text)
        fh.write(struct.pack("<I", len(bin_)) + b"BIN\0" + bytes(bin_))
    return {"voxels": int((g > 0).sum()), "rectangles": int(n), "primitives": len(primitives), "bytes": total}


# --- the fine path's coarser levels ------------------------------------------------------------

def level(g, lo, edge):
    """The level whose voxel is `edge` fine voxels (a power of two), as the fine path makes it
    (`cubarium_gpu::fine`, `Fill::Ball`): a coarse voxel is drawn when a set fine voxel's middle
    lies within half its edge of its middle; its colour is the commonest among its fine voxels.
    Voxel index 0 begins at the anchor at every level. Returns (grid, lo) in level voxels."""
    lo = np.asarray(lo, int)
    clo = np.floor_divide(lo, edge)
    chi = -np.floor_divide(-(lo + np.array(g.shape)), edge)
    cd = chi - clo
    big = np.zeros(cd * edge, np.uint8)
    off = lo - clo * edge
    big[off[0]:off[0] + g.shape[0], off[1]:off[1] + g.shape[1], off[2]:off[2] + g.shape[2]] = g
    B = big.reshape(cd[0], edge, cd[1], edge, cd[2], edge).transpose(0, 2, 4, 1, 3, 5).reshape(cd[0], cd[1], cd[2], -1)
    c = np.arange(edge) + 0.5 - edge / 2
    ball = ((c[:, None, None] ** 2 + c[None, :, None] ** 2 + c[None, None, :] ** 2) <= (edge / 2) ** 2).ravel()
    drawn = (B[..., ball] > 0).any(axis=-1)
    nm = int(g.max()) + 1
    counts = np.stack([(B == k).sum(axis=-1) for k in range(1, nm)], axis=-1)
    major = counts.argmax(axis=-1).astype(np.uint8) + 1
    return np.where(drawn, major, 0).astype(np.uint8), clo


# --- the committed coarse models ----------------------------------------------------------------

def cvm_cells(path):
    """CVM2 reader, from `scripts/blender/compare_bakes.py`."""
    with open(path, "rb") as fh:
        data = fh.read()
    assert data[:4] == b"CVM2", path
    at = 5

    def take(fmt):
        nonlocal at
        values = struct.unpack_from(fmt, data, at)
        at += struct.calcsize(fmt)
        return values

    def name():
        nonlocal at
        size, = take("<B")
        value = data[at:at + size].decode()
        at += size
        return value

    palette = [name() for _ in range(take("<B")[0])]
    states = []
    for _ in range(take("<B")[0]):
        states.append((name(), take("<d")[0]))
    cells = {}
    for step in range(take("<H")[0]):
        _, _, variants = take("<ddB")
        for variant in range(variants):
            for state in range(len(states)):
                for _ in range(take("<I")[0]):
                    x, y, z, mat, tag = take("<bbbBB")
                    cells[(step, variant, states[state][0], x, y, z)] = (palette[mat], tag)
    assert at == len(data), path
    return cells


# --- one piece, and the bones' side file ---------------------------------------------------------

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


def write_bones(path, bone, lo, voxel_m, names, parents, joints_m, matrices):
    """The side file beside a model: which bone each voxel belongs to.

    A numpy .npz (np.load): `bone` uint8 [x, y, z] over the model's box, 255 = empty, else an
    index into `names`; `lo` the box's first voxel (the cell [i, j, k] covers
    (lo + [i, j, k]) * voxel_m .. + voxel_m, metres, x forward, y up, z to the animal's right);
    `voxel_m`; `names`, `parents` (-1 = none); `joints_m` each bone's joint in the rest
    (standing) pose; `matrices` each bone's 4 x 4 map from the rest pose to this pose
    (identity in the standing models)."""
    np.savez_compressed(path, bone=bone, lo=np.asarray(lo, np.int32), voxel_m=np.float64(voxel_m),
                        names=np.array(names), parents=np.asarray(parents, np.int32),
                        joints_m=np.asarray(joints_m, np.float64), matrices=np.asarray(matrices, np.float64))
