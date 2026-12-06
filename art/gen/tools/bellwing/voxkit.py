"""Helpers for the bird-look voxel candidates: a voxel grid to paint parts into, a `.glb`
writer in the form `crates/cubarium/examples/fine_voxel_export.rs` writes (copied rule for
rule: metres, y up, the model's z as glTF -z, open faces only, coplanar faces of one material
merged into rectangles, `COLOR_0` linear on one matte material), a reader for the game's baked
`.cvm` models, and a small orthographic software renderer (numpy only, no window, no GPU).

Axes everywhere here: x forward (the animal's head), y up, z to the animal's right. Units are
fine voxels unless a name says otherwise.
"""
from __future__ import annotations

import json
import math
import struct

import numpy as np

# ---------------------------------------------------------------- grid


class Grid:
    """Cells `lo .. hi` (integers); cell i covers [i, i + 1), its centre at i + 0.5."""

    def __init__(self, lo, hi):
        self.lo = np.array(lo, dtype=np.int64)
        self.hi = np.array(hi, dtype=np.int64)
        self.mat = np.zeros(tuple(self.hi - self.lo), dtype=np.uint8)

    def paint(self, lo, hi, fn):
        """`fn(P)` over the cell centres in the box lo..hi (clipped): a uint8 array, 0 = leave."""
        lo = np.maximum(np.floor(np.array(lo, dtype=float)).astype(np.int64) - 1, self.lo)
        hi = np.minimum(np.ceil(np.array(hi, dtype=float)).astype(np.int64) + 1, self.hi)
        if np.any(hi <= lo):
            return
        ax = [np.arange(lo[a], hi[a], dtype=np.float32) + 0.5 for a in range(3)]
        P = np.stack(np.meshgrid(*ax, indexing="ij"), axis=-1)
        m = fn(P).astype(np.uint8)
        sl = tuple(slice(lo[a] - self.lo[a], hi[a] - self.lo[a]) for a in range(3))
        sub = self.mat[sl]
        sub[m > 0] = m[m > 0]

    def cells(self):
        """(N, 3) integer cell coordinates and (N,) materials (1-based) of the filled cells."""
        idx = np.argwhere(self.mat > 0)
        return idx + self.lo, self.mat[self.mat > 0]


def unit(v):
    v = np.asarray(v, dtype=np.float64)
    return v / np.linalg.norm(v)


def local(P, origin, axes):
    """P in a part's frame: `axes` rows are the part's unit axes in the world."""
    return (P - np.asarray(origin, dtype=np.float32)) @ np.asarray(axes, dtype=np.float32).T


def seg_dist(P, a, b):
    """Distance of P from the segment a-b, and the 0..1 position of the nearest point."""
    a = np.asarray(a, dtype=np.float32)
    b = np.asarray(b, dtype=np.float32)
    d = b - a
    t = np.clip(((P - a) @ d) / float(d @ d), 0.0, 1.0)
    return np.linalg.norm(P - (a + t[..., None] * d), axis=-1), t


def components(mat):
    """How many 6-connected pieces the filled cells make, and the size of each (largest first)."""
    left = mat > 0
    sizes = []
    while left.any():
        seed = np.zeros_like(left)
        seed[tuple(np.argwhere(left)[0])] = True
        while True:
            grown = seed.copy()
            for a in range(3):
                for s in (1, -1):
                    sh = np.roll(seed, s, axis=a)
                    edge = [slice(None)] * 3
                    edge[a] = 0 if s == 1 else -1
                    sh[tuple(edge)] = False
                    grown |= sh
            grown &= left
            if grown.sum() == seed.sum():
                break
            seed = grown
        sizes.append(int(seed.sum()))
        left &= ~seed
    return sorted(sizes, reverse=True)


# ---------------------------------------------------------------- colours


def srgb_u8(hexs):
    h = hexs.lstrip("#")
    return np.array([int(h[i:i + 2], 16) for i in (0, 2, 4)], dtype=np.float64)


def srgb_linear(hexs):
    c = srgb_u8(hexs) / 255.0
    return np.where(c <= 0.04045, c / 12.92, ((c + 0.055) / 1.055) ** 2.4)


# ---------------------------------------------------------------- glb


def write_glb(path, xyz, mats, palette, voxel_m, name):
    """xyz (N, 3) integer cells, mats (N,) 1-based indices into `palette`, a list of
    (material name, "#rrggbb", glows). The origin is cell corner (0, 0, 0)."""
    lo = xyz.min(axis=0)
    dims = xyz.max(axis=0) - lo + 1
    grid = np.zeros(tuple(dims), dtype=np.uint8)
    q = xyz - lo
    grid[q[:, 0], q[:, 1], q[:, 2]] = mats
    prims = [dict(pos=[], normal=[], colour=[], index=[], emissive=None)]
    prim_of = []
    lin = [srgb_linear(h) for _, h, _ in palette]
    for (_, _, glows), c in zip(palette, lin):
        if glows:
            prim_of.append(len(prims))
            prims.append(dict(pos=[], normal=[], colour=[], index=[], emissive=[float(x) for x in c]))
        else:
            prim_of.append(0)
    s = voxel_m
    quads = 0
    for d in range(3):
        u, v = (d + 1) % 3, (d + 2) % 3
        g = np.transpose(grid, (d, u, v))
        for side in (False, True):
            nb = np.zeros_like(g)
            if side:
                nb[:-1] = g[1:]
            else:
                nb[1:] = g[:-1]
            open_ = np.where(nb == 0, g, 0)
            for k in range(g.shape[0]):
                mask = open_[k].copy()
                if not mask.any():
                    continue
                nu, nv = mask.shape
                for j in range(nv):
                    col = mask[:, j]
                    if not col.any():
                        continue
                    i = 0
                    while i < nu:
                        m = mask[i, j]
                        if m == 0:
                            i += 1
                            continue
                        w = 1
                        while i + w < nu and mask[i + w, j] == m:
                            w += 1
                        h = 1
                        while j + h < nv and (mask[i:i + w, j + h] == m).all():
                            h += 1
                        mask[i:i + w, j:j + h] = 0
                        plane = k + (1 if side else 0)

                        def corner(x, y):
                            p = [0.0, 0.0, 0.0]
                            p[d], p[u], p[v] = plane, x, y
                            mm = [(p[a] + lo[a]) * s for a in range(3)]
                            return [mm[0], mm[1], -mm[2]]

                        n = [0.0, 0.0, 0.0]
                        n[d] = 1.0 if side else -1.0
                        n[2] = -n[2]
                        quad = [corner(i, j), corner(i + w, j), corner(i + w, j + h), corner(i, j + h)]
                        e1 = [quad[1][a] - quad[0][a] for a in range(3)]
                        e2 = [quad[3][a] - quad[0][a] for a in range(3)]
                        c = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]]
                        if c[0] * n[0] + c[1] * n[1] + c[2] * n[2] < 0.0:
                            quad[1], quad[3] = quad[3], quad[1]
                        pr = prims[prim_of[m - 1]]
                        base = len(pr["pos"])
                        pr["pos"].extend(quad)
                        pr["normal"].extend([n] * 4)
                        pr["colour"].extend([list(lin[m - 1])] * 4)
                        pr["index"].extend([base, base + 1, base + 2, base, base + 2, base + 3])
                        quads += 1
                        i += w
    prims = [p for p in prims if p["index"]]
    binb = bytearray()
    views, accessors, materials, primitives = [], [], [], []

    def push(data, target):
        while len(binb) % 4:
            binb.append(0)
        views.append({"buffer": 0, "byteOffset": len(binb), "byteLength": len(data), "target": target})
        binb.extend(data)
        return len(views) - 1

    for p in prims:
        pos = np.array(p["pos"], dtype="<f4")
        first = len(accessors)
        accessors.append({"bufferView": push(pos.tobytes(), 34962), "componentType": 5126, "count": len(pos), "type": "VEC3",
                          "min": [float(x) for x in pos.min(axis=0)], "max": [float(x) for x in pos.max(axis=0)]})
        accessors.append({"bufferView": push(np.array(p["normal"], dtype="<f4").tobytes(), 34962), "componentType": 5126,
                          "count": len(pos), "type": "VEC3"})
        accessors.append({"bufferView": push(np.array(p["colour"], dtype="<f4").tobytes(), 34962), "componentType": 5126,
                          "count": len(pos), "type": "VEC3"})
        accessors.append({"bufferView": push(np.array(p["index"], dtype="<u4").tobytes(), 34963), "componentType": 5125,
                          "count": len(p["index"]), "type": "SCALAR"})
        material = {"name": "matte", "pbrMetallicRoughness": {"metallicFactor": 0.0, "roughnessFactor": 1.0}}
        if p["emissive"] is not None:
            material["name"] = "light"
            material["emissiveFactor"] = p["emissive"]
        materials.append(material)
        primitives.append({"attributes": {"POSITION": first, "NORMAL": first + 1, "COLOR_0": first + 2},
                           "indices": first + 3, "material": len(materials) - 1})
    while len(binb) % 4:
        binb.append(0)
    doc = {"asset": {"version": "2.0", "generator": "bird-look voxkit (form of cubarium fine_voxel_export)"},
           "scene": 0, "scenes": [{"nodes": [0]}], "nodes": [{"mesh": 0, "name": name}],
           "meshes": [{"name": name, "primitives": primitives}], "materials": materials,
           "accessors": accessors, "bufferViews": views, "buffers": [{"byteLength": len(binb)}]}
    text = json.dumps(doc, separators=(",", ":")).encode()
    text += b" " * (-len(text) % 4)
    total = 12 + 8 + len(text) + 8 + len(binb)
    with open(path, "wb") as fh:
        fh.write(b"glTF" + struct.pack("<II", 2, total) + struct.pack("<I", len(text)) + b"JSON" + text)
        fh.write(struct.pack("<I", len(binb)) + b"BIN\0" + bytes(binb))
    return quads, total


# ---------------------------------------------------------------- the game's baked models


def read_cvm(path):
    """A CVM2 animal model's last (adult) step, variant 0, full state: cells (N, 3) in the
    file's axes (x forward, y up, z side) and each cell's material name."""
    b = open(path, "rb").read()
    assert b[:4] == b"CVM2", path
    at = 6
    names = []
    for _ in range(b[5]):
        n = b[at]
        names.append(b[at + 1:at + 1 + n].decode())
        at += 1 + n
    n_states = b[at]
    at += 1
    for _ in range(n_states):
        at += 1 + b[at] + 8
    n_steps = struct.unpack_from("<H", b, at)[0]
    at += 2
    out = None
    for _ in range(n_steps):
        at += 16
        n_var = b[at]
        at += 1
        for v in range(n_var):
            for k in range(n_states):
                n = struct.unpack_from("<I", b, at)[0]
                at += 4
                if v == 0 and k == 0:
                    raw = np.frombuffer(b, dtype=np.int8, count=5 * n, offset=at).reshape(n, 5)
                    out = raw[:, :3].astype(np.int64), [names[i] for i in raw[:, 3].astype(np.uint8)]
                at += 5 * n
    return out


# ---------------------------------------------------------------- renderer

LIGHT = unit([0.45, 0.80, 0.40])


def camera(az_deg, el_deg):
    """The camera stands at azimuth az (from +x toward +z) and elevation el above the model,
    looking at it. Returns screen right, screen up and the direction toward the camera."""
    az, el = math.radians(az_deg), math.radians(el_deg)
    d = np.array([math.cos(el) * math.cos(az), math.sin(el), math.cos(el) * math.sin(az)])
    r = np.array([math.sin(az), 0.0, -math.cos(az)])
    u = np.cross(d, r)
    return r, u, d


def render(xyz, rgb, cam, px, size, centre, cell=1.0, chunk=3_000_000, depth_cue=0.10):
    """Orthographic picture of cube cells. xyz (N, 3) integer cells of edge `cell` fine voxels,
    rgb (N, 3) sRGB 0..255, `px` pixels a fine voxel, `size` (w, h), `centre` the model point
    (fine voxels) at the picture's middle. Returns float rgb (h, w, 3) and a cover mask."""
    r, u, d = cam
    w, h = size
    zbuf = np.full(w * h, -np.inf)
    out = np.zeros((w * h, 3))
    occ = {tuple(c) for c in xyz.tolist()} if len(xyz) < 5000 else None
    lo = xyz.min(axis=0)
    dims = xyz.max(axis=0) - lo + 3
    grid = np.zeros(tuple(dims), dtype=bool)
    q = xyz - lo + 1
    grid[q[:, 0], q[:, 1], q[:, 2]] = True
    ys = xyz[:, 1].astype(float)
    cue = 1.0 - depth_cue + depth_cue * (ys - ys.min()) / max(1.0, ys.max() - ys.min())
    centre = np.asarray(centre, dtype=float)
    for a in range(3):
        for sgn in (1, -1):
            if sgn * d[a] <= 1e-6:
                continue
            qq = q.copy()
            qq[:, a] += sgn
            vis = ~grid[qq[:, 0], qq[:, 1], qq[:, 2]]
            if not vis.any():
                continue
            n = np.zeros(3)
            n[a] = sgn
            shade = 0.56 + 0.44 * max(0.0, float(n @ LIGHT))
            fc = (xyz[vis] + 0.5) * cell
            fc[:, a] += 0.5 * sgn * cell
            col = rgb[vis] * (shade * cue[vis])[:, None]
            b, c = (a + 1) % 3, (a + 2) % 3
            eb, ec = np.zeros(3), np.zeros(3)
            eb[b], ec[c] = cell, cell
            E = np.array([[eb @ r, ec @ r], [-(eb @ u), -(ec @ u)]]) * px
            Minv = np.linalg.inv(E)
            dz = np.array([eb @ d, ec @ d])
            hx = (abs(E[0, 0]) + abs(E[0, 1])) / 2
            hy = (abs(E[1, 0]) + abs(E[1, 1])) / 2
            ox = np.arange(-math.ceil(hx) - 1, math.ceil(hx) + 2)
            oy = np.arange(-math.ceil(hy) - 1, math.ceil(hy) + 2)
            OX, OY = [o.ravel() for o in np.meshgrid(ox, oy)]
            cx = ((fc - centre) @ r) * px + w / 2
            cy = -((fc - centre) @ u) * px + h / 2
            cd = fc @ d
            step = max(1, chunk // len(OX))
            for s0 in range(0, len(fc), step):
                sl = slice(s0, s0 + step)
                bx = np.floor(cx[sl])[:, None] + OX[None, :]
                by = np.floor(cy[sl])[:, None] + OY[None, :]
                rx = bx + 0.5 - cx[sl][:, None]
                ry = by + 0.5 - cy[sl][:, None]
                a1 = Minv[0, 0] * rx + Minv[0, 1] * ry
                a2 = Minv[1, 0] * rx + Minv[1, 1] * ry
                ok = (np.abs(a1) <= 0.5001) & (np.abs(a2) <= 0.5001) & (bx >= 0) & (bx < w) & (by >= 0) & (by < h)
                fi, _ = np.nonzero(ok)
                idx = (by[ok] * w + bx[ok]).astype(np.int64)
                dep = cd[sl][fi] + a1[ok] * dz[0] + a2[ok] * dz[1]
                order = np.lexsort((dep, idx))
                idx, dep, fi = idx[order], dep[order], fi[order]
                last = np.ones(len(idx), dtype=bool)
                last[:-1] = idx[1:] != idx[:-1]
                idx, dep, fi = idx[last], dep[last], fi[last]
                win = dep > zbuf[idx]
                zbuf[idx[win]] = dep[win]
                out[idx[win]] = col[sl][fi[win]]
    del occ
    return out.reshape(h, w, 3), np.isfinite(zbuf).reshape(h, w)


def reduce(img, cover, k):
    """Box-average k x k blocks: the picture and its cover share."""
    h, w = cover.shape
    img = (img * cover[..., None]).reshape(h // k, k, w // k, k, 3).sum(axis=(1, 3))
    cov = cover.reshape(h // k, k, w // k, k).sum(axis=(1, 3))
    return img / np.maximum(cov, 1)[..., None], cov / (k * k)


def over(img, cov, ground):
    """The picture over a flat ground colour, as uint8."""
    g = np.asarray(ground, dtype=float)
    return np.clip(img * cov[..., None] + g * (1 - cov[..., None]) + 0.5, 0, 255).astype(np.uint8)
