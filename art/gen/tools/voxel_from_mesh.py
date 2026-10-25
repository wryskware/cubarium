#!/usr/bin/env python3
"""Voxelise a mesh (e.g. an image-to-3D GLB) at its true grid size, coloured from the views.

Sibling of voxel_from_views.py: same palette code, same .vox/.glb writers and axes
(x = figure's left, y = up, z = figure's front; GLB faces +Z, feet at the origin,
1 voxel = height_m / N metres). The geometry comes from the mesh instead of a visual hull.

Pipeline (all mechanical; no look decisions are made here):

1. Read the GLB (glTF: Y up, figure facing +Z). Sample its surface densely (area-weighted,
   about --samples-per-voxel points per voxel edge at the finest height). Drop detached
   specks: connected pieces (26-connected on a grid 4x finer than the finest voxel
   height) with fewer than --min-piece of the samples.
2. Colour every sample by projecting the views onto it (orthographic, as the mesh model
   treats its input). A view is fitted to the mesh by height (head top to sole) and by the
   horizontal shift with the best silhouette overlap. A sample takes its colour from the
   view it faces most squarely among the views that see it (z-buffer, so a hand in front
   of the torso hides the torso). Colours are indices into one shared palette (k-means in
   Oklab over the figure pixels of all views, median sRGB per cluster), as in
   voxel_from_views.py. Image pixels just outside a view's silhouette borrow the nearest
   figure pixel (a few px), so edge samples are not lost to a 1 px misfit.
   Before this, optional yaw (--yaw auto): turn the figure about the vertical so its two
   legs line up with x (principal axis of the boots/lower legs), keeping it facing +z, so
   the views are fitted to the squared figure. Off by default. (Hunyuan3D 2.1 returned
   the botanist turned ~32 deg from its own front axis; squared, the concept fits it.)
   --colour-from mesh instead takes the colour from the mesh itself (a GLB with per-vertex
   COLOR_0, e.g. TRELLIS.2's PaintMesh output): every sample interpolates its triangle's
   vertex colours (barycentric), read as sRGB = COLOR_0 ** (1/--mesh-gamma) (PaintMesh stores
   sRGB ** 2.2); the palette is k-means in Oklab over all kept samples, median sRGB per
   cluster; every sample gets a palette index (no views, no "none"). The raw mesh GLB then
   keeps these colours.
3. (yaw: see 2.)
4. Voxelise at each N: a voxel is solid when its centre is inside the mesh (ray parity
   along +-z and +-x, inside on at least 3 of the 4 votes) or the surface passes through it (any surface sample falls in it). Its
   colour is the modal palette index of the coloured samples in it; voxels with none
   (interior, or surfaces no view sees) take the colour of the nearest coloured voxel
   (breadth-first over solid voxels).
   Optional (--majority P): a surface colour majority filter, P passes (majority_filter).
5. Write <name>-<N>.vox / .glb as voxel_from_views.py does, <name>-mesh-1m.glb (the raw
   mesh, same placement, untextured) and with --render a headless comparison sheet.

    voxel_from_mesh.py --mesh M.glb --front F.png [--front-mask FM.png] [--back B.png]
        [--left L.png] [--right R.png] [--sheet S.png --sheet-order front,right,back]
        --name botanist --out DIR [--heights 32 16] [--colors 20] [--yaw auto|DEG]
    voxel_from_mesh.py --mesh M.glb --colour-from mesh --name botanist --out DIR [--heights 32 16]
        [--render --show F.png --show-back B.png --ref-dir OLD --ref-name botanist]

View directions: front = seen from +z (her front), image right = her left (+x); back =
seen from -z, image right = her right; left = seen from her left (+x), image right = her
back; right = seen from her right (-x), image right = her front. In a sheet whose side
figure faces image right, the side view is "right".
"""

from __future__ import annotations

import argparse
import json
import math
import pathlib
import struct
import subprocess
import sys
import tempfile
from collections import deque

import numpy as np
from PIL import Image, ImageDraw, ImageFont

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from voxel_from_views import (BLENDER_SCRIPT, FONT, assign, background_mask, kmeans,  # noqa: E402
                              palette_png, split_sheet, srgb_to_linear, to_oklab, write_glb, write_vox)
from img2mesh_hunyuan import components  # noqa: E402

# ---------------------------------------------------------------- mesh io


def read_glb(path: pathlib.Path, colours: bool = False):
    """Vertices, triangles and, with colours=True, per-vertex COLOR_0 as float RGB in [0, 1]
    (None when any primitive has none)."""
    b = path.read_bytes()
    jl = struct.unpack("<I", b[12:16])[0]
    js = json.loads(b[20:20 + jl])
    off = 20 + jl
    bl = struct.unpack("<I", b[off:off + 4])[0]
    binbuf = b[off + 8:off + 8 + bl]
    if any(k in n for n in js.get("nodes", []) for k in ("matrix", "rotation", "scale", "translation")):
        raise SystemExit("node transforms are not supported")

    def acc(i):
        a = js["accessors"][i]
        v = js["bufferViews"][a["bufferView"]]
        dt = {5126: np.float32, 5125: np.uint32, 5123: np.uint16, 5121: np.uint8}[a["componentType"]]
        if dt is not np.float32 and a.get("normalized"):  # normalised integer colours
            return acc_raw(a, v, dt).astype(np.float64) / np.iinfo(dt).max
        return acc_raw(a, v, dt)

    def acc_raw(a, v, dt):
        nc = {"SCALAR": 1, "VEC3": 3, "VEC2": 2, "VEC4": 4}[a["type"]]
        start = v.get("byteOffset", 0) + a.get("byteOffset", 0)
        stride = v.get("byteStride", 0)
        if stride and stride != nc * np.dtype(dt).itemsize:
            raw = np.frombuffer(binbuf, np.uint8, count=stride * a["count"], offset=start).reshape(a["count"], stride)
            return raw[:, :nc * np.dtype(dt).itemsize].copy().view(dt).reshape(a["count"], nc)
        return np.frombuffer(binbuf, dt, count=a["count"] * nc, offset=start).reshape(a["count"], nc)

    P, F, C = [], [], []
    for m in js["meshes"]:
        for p in m["primitives"]:
            v = acc(p["attributes"]["POSITION"]).astype(np.float64)
            f = acc(p["indices"]).reshape(-1, 3).astype(np.int64) if "indices" in p else np.arange(len(v)).reshape(-1, 3)
            F.append(f + sum(len(x) for x in P))
            P.append(v)
            C.append(acc(p["attributes"]["COLOR_0"])[:, :3].astype(np.float64) if "COLOR_0" in p["attributes"] else None)
    if not colours:
        return np.concatenate(P), np.concatenate(F)
    return np.concatenate(P), np.concatenate(F), (None if any(c is None for c in C) else np.concatenate(C))


def write_mesh_glb(path: pathlib.Path, V: np.ndarray, F: np.ndarray, lin_rgb: np.ndarray | None = None):
    """Raw mesh; lin_rgb (per vertex, linear) is written as COLOR_0 like the voxel GLBs."""
    P = V.astype(np.float32)
    I = F.astype(np.uint32).reshape(-1)
    binbuf = I.tobytes()
    pad = (-len(binbuf)) % 4
    binbuf += b"\0" * pad
    poff = len(binbuf)
    binbuf += P.tobytes()
    coff = len(binbuf)
    if lin_rgb is not None:
        binbuf += lin_rgb.astype(np.float32).tobytes()
    gltf = {
        "asset": {"version": "2.0", "generator": "cubarium voxel_from_mesh.py"},
        "scene": 0, "scenes": [{"nodes": [0]}], "nodes": [{"mesh": 0, "name": path.stem}],
        "meshes": [{"name": path.stem, "primitives": [{"attributes": {"POSITION": 1}, "indices": 0}]}],
        "buffers": [{"byteLength": len(binbuf)}],
        "bufferViews": [{"buffer": 0, "byteOffset": 0, "byteLength": len(I) * 4, "target": 34963},
                        {"buffer": 0, "byteOffset": poff, "byteLength": len(P) * 12, "target": 34962}],
        "accessors": [{"bufferView": 0, "componentType": 5125, "count": len(I), "type": "SCALAR"},
                      {"bufferView": 1, "componentType": 5126, "count": len(P), "type": "VEC3",
                       "min": P.min(0).tolist(), "max": P.max(0).tolist()}],
    }
    if lin_rgb is not None:
        gltf["bufferViews"].append({"buffer": 0, "byteOffset": coff, "byteLength": len(P) * 12, "target": 34962})
        gltf["accessors"].append({"bufferView": 2, "componentType": 5126, "count": len(P), "type": "VEC3"})
        gltf["meshes"][0]["primitives"][0]["attributes"]["COLOR_0"] = 2
    j = json.dumps(gltf, separators=(",", ":")).encode()
    j += b" " * ((-len(j)) % 4)
    out = struct.pack("<III", 0x46546C67, 2, 12 + 8 + len(j) + 8 + len(binbuf))
    out += struct.pack("<II", len(j), 0x4E4F534A) + j + struct.pack("<II", len(binbuf), 0x004E4942) + binbuf
    path.write_bytes(out)


# ---------------------------------------------------------------- sampling


def sample_surface(V, F, spacing, seed=0):
    """Area-weighted random points, about one per spacing^2, plus every vertex.
    Returns points, face normals (outward), face index, barycentric weights (n, 3)."""
    a, b, c = V[F[:, 0]], V[F[:, 1]], V[F[:, 2]]
    cr = np.cross(b - a, c - a)
    area = 0.5 * np.linalg.norm(cr, axis=1)
    # Orient outward: signed volume of a closed mesh is positive with outward normals.
    vol = (a * np.cross(b, c)).sum() / 6.0
    nrm = cr / np.maximum(np.linalg.norm(cr, axis=1, keepdims=True), 1e-12)
    if vol < 0:
        nrm = -nrm
    n = int(area.sum() / spacing ** 2)
    rng = np.random.default_rng(seed)
    fi = rng.choice(len(F), n, p=area / area.sum())
    r1, r2 = rng.random(n), rng.random(n)
    s = np.sqrt(r1)
    w = np.stack([1 - s, s * (1 - r2), s * r2], 1)
    pts = w[:, :1] * a[fi] + w[:, 1:2] * b[fi] + w[:, 2:] * c[fi]
    return pts, nrm[fi], fi, w


def drop_specks(pts, cell, min_frac):
    """Keep samples in 26-connected pieces holding at least min_frac of all samples."""
    key = np.floor((pts - pts.min(0)) / cell).astype(np.int64)
    cells, inv = np.unique(key, axis=0, return_inverse=True)
    inv = inv.reshape(-1)
    idx = {tuple(k): i for i, k in enumerate(cells.tolist())}
    lab = np.full(len(cells), -1, np.int64)
    nb = [(dx, dy, dz) for dx in (-1, 0, 1) for dy in (-1, 0, 1) for dz in (-1, 0, 1) if dx or dy or dz]
    cur = 0
    for i in range(len(cells)):
        if lab[i] >= 0:
            continue
        lab[i] = cur
        q = deque([i])
        while q:
            j = q.popleft()
            x, y, z = cells[j]
            for dx, dy, dz in nb:
                k = idx.get((x + dx, y + dy, z + dz))
                if k is not None and lab[k] < 0:
                    lab[k] = cur
                    q.append(k)
        cur += 1
    per = np.bincount(lab[inv], minlength=cur)
    keep_lab = per >= min_frac * len(pts)
    return keep_lab[lab[inv]], cur, int((~keep_lab).sum()), int(per[~keep_lab].sum())


# ---------------------------------------------------------------- views

DIRS = {  # toward-camera vector, image-right vector
    "front": (np.array([0, 0, 1.0]), np.array([1, 0, 0.0])),
    "back": (np.array([0, 0, -1.0]), np.array([-1, 0, 0.0])),
    "left": (np.array([1, 0, 0.0]), np.array([0, 0, -1.0])),
    "right": (np.array([-1, 0, 0.0]), np.array([0, 0, 1.0])),
}


def clean_mask(m: np.ndarray) -> np.ndarray:
    lab = components(m)
    ids, counts = np.unique(lab[lab > 0], return_counts=True)
    return np.isin(lab, ids[counts >= max(200, counts.max() * 0.002)])


def grow_index(idx: np.ndarray, steps: int) -> np.ndarray:
    """Background pixels (-1) within `steps` px of the figure borrow a neighbour's index."""
    out = idx.copy()
    for _ in range(steps):
        empty = out < 0
        if not empty.any():
            break
        for sh in ((1, 0), (-1, 0), (0, 1), (0, -1)):
            nb = np.roll(out, sh, axis=(0, 1))
            fill = empty & (nb >= 0) & (out < 0)
            out[fill] = nb[fill]
    return out


class ViewFit:
    def __init__(self, name, rgb, mask):
        self.name, self.rgb, self.mask = name, rgb, mask
        ys, xs = np.nonzero(mask)
        self.top, self.bottom = ys.min(), ys.max() + 1

    def fit(self, pts, keep):
        tow, right = DIRS[self.name]
        p = pts[keep]
        u, v = p @ right, p[:, 1]
        ymin, ymax = v.min(), v.max()
        self.s = (self.bottom - self.top) / (ymax - ymin)  # px per mesh unit
        self.ymax = ymax
        # Silhouette overlap on a coarse grid (about 128 rows) over integer column shifts.
        g = max(1, (self.bottom - self.top) // 128)
        H = (self.mask.shape[0] + g - 1) // g
        W = (self.mask.shape[1] + g - 1) // g
        mk = np.zeros((H * g, W * g), bool)
        mk[:self.mask.shape[0], :self.mask.shape[1]] = self.mask
        mk = mk.reshape(H, g, W, g).mean((1, 3)) >= 0.5
        rows = ((self.top + (ymax - v) * self.s) / g).astype(int).clip(0, H - 1)
        ucol = u * self.s / g
        best = (-1, 0)
        cx_img = np.nonzero(mk)[1].mean()
        base = cx_img - ucol.mean()
        for sh in range(int(base - W / 4), int(base + W / 4) + 1):
            cols = (ucol + sh).astype(int)
            ok = (cols >= 0) & (cols < W)
            sil = np.zeros((H, W), bool)
            sil[rows[ok], cols[ok]] = True
            # close the sample gaps by one cell
            sil = sil | np.roll(sil, 1, 0) | np.roll(sil, 1, 1)
            iou = (sil & mk).sum() / max((sil | mk).sum(), 1)
            if iou > best[0]:
                best = (iou, sh)
        self.iou, self.c0 = best[0], best[1] * g
        return self.iou

    def project(self, pts):
        tow, right = DIRS[self.name]
        col = self.c0 + (pts @ right) * self.s
        row = self.top + (self.ymax - pts[:, 1]) * self.s
        return row, col, pts @ tow


def colour_samples(pts, nrm, keep, views, idx_imgs, spacing):
    """Palette index per sample (-1 none) and which view gave it."""
    best_face = np.full(len(pts), -np.inf)
    out = np.full(len(pts), -1, np.int32)
    src = np.full(len(pts), -1, np.int32)
    for vi, (v, idx) in enumerate(zip(views, idx_imgs)):
        tow, _ = DIRS[v.name]
        row, col, depth = v.project(pts)
        # z-buffer on cells of ~1.5 sample spacings
        cs = 1.5 * spacing * v.s
        cr, cc = np.floor(row / cs).astype(np.int64), np.floor(col / cs).astype(np.int64)
        cr -= cr.min()
        cc -= cc.min()
        key = cr * (cc.max() + 1) + cc
        zb = np.full(key.max() + 1, -np.inf)
        np.maximum.at(zb, key[keep], depth[keep])
        visible = keep & (depth >= zb[key] - 2.5 * spacing)
        face = nrm @ tow
        ri, ci = np.round(row).astype(int), np.round(col).astype(int)
        inside = (ri >= 0) & (ri < idx.shape[0]) & (ci >= 0) & (ci < idx.shape[1])
        pal = np.full(len(pts), -1, np.int32)
        pal[inside] = idx[ri[inside], ci[inside]]
        better = visible & (face > 0) & (pal >= 0) & (face > best_face)
        out[better], src[better], best_face[better] = pal[better], vi, face[better]
    return out, src


# ---------------------------------------------------------------- voxelise


def inside_columns(V, F, x0, z0, vs, nx, ny, nz):
    """Solid[x, y, z] for voxel centres inside the mesh: ray parity along z per (x, y) column."""
    a, b, c = V[F[:, 0]], V[F[:, 1]], V[F[:, 2]]
    lo = np.minimum(np.minimum(a, b), c)
    hi = np.maximum(np.maximum(a, b), c)
    ix0 = np.ceil((lo[:, 0] - x0) / vs - 0.5).astype(int)
    ix1 = np.floor((hi[:, 0] - x0) / vs - 0.5).astype(int)
    iy0 = np.ceil(lo[:, 1] / vs - 0.5).astype(int)
    iy1 = np.floor(hi[:, 1] / vs - 0.5).astype(int)
    nxs, nys = np.maximum(ix1 - ix0 + 1, 0), np.maximum(iy1 - iy0 + 1, 0)
    cnt = nxs * nys
    t = np.repeat(np.arange(len(F)), cnt)
    k = np.arange(cnt.sum()) - np.repeat(np.cumsum(cnt) - cnt, cnt)
    gx = ix0[t] + k % np.maximum(nxs[t], 1)
    gy = iy0[t] + k // np.maximum(nxs[t], 1)
    px, py = x0 + (gx + 0.5) * vs, (gy + 0.5) * vs
    A, B, C = a[t], b[t], c[t]
    d = (B[:, 0] - A[:, 0]) * (C[:, 1] - A[:, 1]) - (C[:, 0] - A[:, 0]) * (B[:, 1] - A[:, 1])
    ok = np.abs(d) > 1e-15
    d = np.where(ok, d, 1)
    w1 = ((px - A[:, 0]) * (C[:, 1] - A[:, 1]) - (C[:, 0] - A[:, 0]) * (py - A[:, 1])) / d
    w2 = ((B[:, 0] - A[:, 0]) * (py - A[:, 1]) - (px - A[:, 0]) * (B[:, 1] - A[:, 1])) / d
    w0 = 1 - w1 - w2
    hit = ok & (w0 >= 0) & (w1 >= 0) & (w2 >= 0)
    zh = w0 * A[:, 2] + w1 * B[:, 2] + w2 * C[:, 2]
    solid = np.zeros((nx, ny, nz), np.uint8)
    gx, gy, zh = gx[hit], gy[hit], zh[hit]
    order = np.lexsort((zh, gy, gx))
    gx, gy, zh = gx[order], gy[order], zh[order]
    zc = z0 + (np.arange(nz) + 0.5) * vs
    start = 0
    while start < len(gx):
        end = start
        while end < len(gx) and gx[end] == gx[start] and gy[end] == gy[start]:
            end += 1
        x, y = gx[start], gy[start]
        if 0 <= x < nx and 0 <= y < ny:
            zs = zh[start:end]
            n_before = np.searchsorted(zs, zc)  # crossings on the -z side of each centre
            # count both ways; votes (0, 1 or 2) so a leaky column cannot fill a whole row
            solid[x, y] = (n_before % 2 == 1).astype(np.uint8) + ((len(zs) - n_before) % 2 == 1)
        start = end
    return solid


def inside_votes(V, F, x0, z0, vs, nx, ny, nz):
    """Voxel centre inside the mesh: rays along +z, -z, +x, -x; inside on at least 3 of 4
    parity votes (a surface that is not perfectly closed then cannot fill a row)."""
    vz = inside_columns(V, F, x0, z0, vs, nx, ny, nz)
    Vs = V[:, [2, 1, 0]]
    vx = inside_columns(Vs, F, z0, x0, vs, nz, ny, nx).transpose(2, 1, 0)
    return vz.astype(np.int32) + vx >= 3


def fill_colours(solid, col):
    """Uncoloured solid voxels take the colour of the nearest coloured one (BFS, 6-neighbours)."""
    q = deque(map(tuple, np.argwhere(solid & (col >= 0))))
    X, Y, Z = solid.shape
    while q:
        x, y, z = q.popleft()
        for dx, dy, dz in ((1, 0, 0), (-1, 0, 0), (0, 1, 0), (0, -1, 0), (0, 0, 1), (0, 0, -1)):
            a, b, c = x + dx, y + dy, z + dz
            if 0 <= a < X and 0 <= b < Y and 0 <= c < Z and solid[a, b, c] and col[a, b, c] < 0:
                col[a, b, c] = col[x, y, z]
                q.append((a, b, c))
    return col


def majority_filter(solid, col, passes, share):
    """Surface colour majority filter. A surface voxel is solid with at least one empty
    6-neighbour. Per pass (all voxels updated at once from the previous pass), each surface
    voxel counts the colours of itself and its surface 26-neighbours; it takes the most common
    colour T when T differs from its own, count(T) > count(own) and count(T) >= share * the
    number of voxels counted. Solidity never changes. Returns the colours and changes per pass."""
    X, Y, Z = solid.shape
    sp = np.pad(solid, 1)
    empty6 = np.zeros_like(solid)
    for ax in range(3):
        for d in (-1, 1):
            empty6 |= ~np.roll(sp, d, ax)[1:-1, 1:-1, 1:-1]
    surf = solid & empty6 & (col >= 0)
    k = int(col.max()) + 1
    changed = []
    for _ in range(passes):
        onehot = np.zeros((X + 2, Y + 2, Z + 2, k), np.int16)
        xs, ys, zs = np.nonzero(surf)
        onehot[xs + 1, ys + 1, zs + 1, col[xs, ys, zs]] = 1
        cnt = np.zeros((X, Y, Z, k), np.int16)
        for dx in (-1, 0, 1):
            for dy in (-1, 0, 1):
                for dz in (-1, 0, 1):
                    cnt += onehot[1 + dx:X + 1 + dx, 1 + dy:Y + 1 + dy, 1 + dz:Z + 1 + dz]
        c = cnt[xs, ys, zs]
        top = c.argmax(1)
        own = col[xs, ys, zs]
        ctop, cown, tot = c[np.arange(len(top)), top], c[np.arange(len(top)), own], c.sum(1)
        sw = (top != own) & (ctop > cown) & (ctop >= share * tot)
        new = col.copy()
        new[xs[sw], ys[sw], zs[sw]] = top[sw]
        col = new
        changed.append(int(sw.sum()))
    return col, changed


def leg_yaw(pts, H, ymin):
    band = pts[(pts[:, 1] > ymin + 0.03 * H) & (pts[:, 1] < ymin + 0.25 * H)]
    xz = band[:, [0, 2]] - band[:, [0, 2]].mean(0)
    w, v = np.linalg.eigh(xz.T @ xz)
    ax = v[:, -1]  # major axis (x, z)
    ang = math.degrees(math.atan2(ax[1], ax[0]))
    ang = (ang + 90) % 180 - 90  # the smallest turn that lays the axis on x
    return ang


def rot_y(deg):
    """Rotation turning the direction at angle `deg` (from +x toward +z) onto +x."""
    t = math.radians(deg)
    c, s = math.cos(t), math.sin(t)
    return np.array([[c, 0, s], [0, 1, 0], [-s, 0, c]])


# ---------------------------------------------------------------- render

MESH_SCRIPT = r'''
import bpy, sys, math
from mathutils import Vector
argv = sys.argv[sys.argv.index("--") + 1:]
glb, prefix = argv[0], argv[1]
bpy.ops.wm.read_factory_settings(use_empty=True)
bpy.ops.import_scene.gltf(filepath=glb)
sc = bpy.context.scene
sc.render.engine = "BLENDER_WORKBENCH"
sc.view_settings.view_transform = "Standard"
sh = sc.display.shading
sh.color_type = "SINGLE"
sh.single_color = (0.62, 0.62, 0.64)
sh.light = "STUDIO"
sh.background_type = "VIEWPORT"
sh.background_color = (0.86, 0.86, 0.86)
sc.render.resolution_x, sc.render.resolution_y = 640, 900
cd = bpy.data.cameras.new("cam"); cd.type = "ORTHO"; cd.ortho_scale = 1.25
cam = bpy.data.objects.new("cam", cd); sc.collection.objects.link(cam); sc.camera = cam
t = Vector((0, 0, 0.5))
for tag, az in (("front34", -35), ("back34", 145)):
    a, el = math.radians(az), math.radians(20)
    cam.location = t + Vector((math.sin(a) * math.cos(el), -math.cos(a) * math.cos(el), math.sin(el))) * 5
    cam.rotation_euler = (t - cam.location).to_track_quat("-Z", "Y").to_euler()
    sc.render.filepath = prefix + "-" + tag + ".png"
    bpy.ops.render.render(write_still=True)
'''


def blender(script: str, glb: pathlib.Path, prefix: pathlib.Path):
    with tempfile.TemporaryDirectory() as td:
        bs = pathlib.Path(td) / "render.py"
        bs.write_text(script)
        subprocess.run(["timeout", "240", "blender", "-b", "--factory-startup", "--python", str(bs),
                        "--", str(glb), str(prefix)], check=True,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def compare_sheet(out, name, heights, height_m, show, show_back, ref, title, show_label):
    font = ImageFont.truetype(FONT, 40)
    small = ImageFont.truetype(FONT, 26)

    def fit_img(p):
        c = Image.open(p).convert("RGB")
        c.thumbnail((640, 900), Image.LANCZOS)
        canvas = Image.new("RGB", (640, 900), (219, 219, 219))
        canvas.paste(c, ((640 - c.width) // 2, (900 - c.height) // 2))
        return canvas

    cols = [("input", [fit_img(show), fit_img(show_back) if show_back else None]),
            ("raw mesh", [Image.open(out / f"render-{name}-mesh-{t}.png").convert("RGB") for t in ("front34", "back34")])]
    for n in heights:
        cols.append((f"{n} tall ({height_m / n * 1000:g} mm)",
                     [Image.open(out / f"render-{name}-{n}-{t}.png").convert("RGB") for t in ("front34", "back34")]))
    if ref:
        cols.append(("old hull carve, 32 tall",
                     [Image.open(f"{ref}-{t}.png").convert("RGB") for t in ("front34", "back34")]))
    tb, band, sub, pad = 64, 70, 40, 20
    W = len(cols) * 640 + pad * (len(cols) + 1)
    H = tb + band + 2 * (sub + 900) + pad
    sheet = Image.new("RGB", (W, H), (219, 219, 219))
    d = ImageDraw.Draw(sheet)
    d.rectangle([0, 0, W, tb + band], fill=(34, 34, 40))
    d.text((pad, 12), title, font=small, fill=(200, 200, 205))
    x = pad
    for label, ims in cols:
        tw = d.textlength(label, font=font)
        d.text((x + (640 - tw) / 2, tb + 12), label, font=font, fill=(245, 245, 245))
        for r, im in enumerate(ims):
            y = tb + band + r * (sub + 900)
            if label == "input":
                s = (show_label if r == 0 else "colour source, back") if im is not None else ""
            else:
                s = "front three-quarter" if r == 0 else "back three-quarter"
            d.text((x + 8, y + 6), s, font=small, fill=(40, 40, 40))
            if im is not None:
                sheet.paste(im, (x, y + sub))
        x += 640 + pad
    sheet.save(out / f"{name}-compare.png")


# ---------------------------------------------------------------- main


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--mesh", required=True)
    for v in DIRS:
        ap.add_argument(f"--{v}")
        ap.add_argument(f"--{v}-mask", help="figure mask (white = figure), same size as the view")
    ap.add_argument("--sheet", help="three-view sheet (split like voxel_from_views.py)")
    ap.add_argument("--sheet-order", default="front,right,back", help="view per sheet figure; 'skip' leaves one out")
    ap.add_argument("--heights", type=int, nargs="+", default=[32, 16])
    ap.add_argument("--colors", type=int, default=20)
    ap.add_argument("--height-m", type=float, default=1.0)
    ap.add_argument("--bg-thresh", type=float, default=0.06)
    ap.add_argument("--samples-per-voxel", type=float, default=6.0)
    ap.add_argument("--min-piece", type=float, default=0.002)
    ap.add_argument("--yaw", default="0", help="'auto' (legs onto x) or degrees")
    ap.add_argument("--colour-from", choices=("views", "mesh"), default="views",
                    help="views: project the given views (default); mesh: the mesh's own vertex colours (COLOR_0)")
    ap.add_argument("--mesh-gamma", type=float, default=2.2,
                    help="mesh mode: sRGB = COLOR_0 ** (1/gamma) (ComfyUI PaintMesh stores sRGB ** 2.2)")
    ap.add_argument("--majority", type=int, default=0,
                    help="surface colour majority filter passes after colouring (0 = off)")
    ap.add_argument("--majority-share", type=float, default=0.5,
                    help="the winning colour needs at least this share of the counted voxels")
    ap.add_argument("--render", action="store_true")
    ap.add_argument("--show", help="image for the comparison's input column (front row)")
    ap.add_argument("--show-back", help="image for the input column's back row")
    ap.add_argument("--show-label", default="concept (mesh input)")
    ap.add_argument("--ref", help="old renders prefix, e.g. DIR/render-botanist-32 (-front34/-back34.png)")
    ap.add_argument("--title", default="")
    ap.add_argument("--name", required=True)
    ap.add_argument("--out", required=True)
    a = ap.parse_args()
    out = pathlib.Path(a.out).resolve()
    out.mkdir(parents=True, exist_ok=True)

    # Views
    raw = []
    if a.sheet:
        rgb = np.asarray(Image.open(a.sheet).convert("RGB"))
        mask = background_mask(rgb, a.bg_thresh)
        for (s0, e0), nm in zip(split_sheet(mask), a.sheet_order.split(",")):
            if nm == "skip":  # a view left out (e.g. a pose that does not match the mesh)
                continue
            raw.append((nm, rgb[:, s0:e0], clean_mask(mask[:, s0:e0])))
    for v in DIRS:
        p = getattr(a, v)
        if p:
            rgb = np.asarray(Image.open(p).convert("RGB"))
            mp = getattr(a, f"{v}_mask")
            m = np.asarray(Image.open(mp).convert("L")) > 127 if mp else clean_mask(background_mask(rgb, a.bg_thresh))
            raw.append((v, rgb, m))
    def make_palette(allrgb, allidx):
        palette, counts = [], []
        for j in range(a.colors):
            sel = allrgb[allidx == j]
            counts.append(len(sel))
            palette.append(tuple(int(v) for v in np.median(sel, 0)) if len(sel) else (255, 0, 255))
        palette_png(palette, counts).save(out / f"{a.name}-palette.png")
        return palette

    rng = np.random.default_rng(0)
    if a.colour_from == "views":
        if not raw:
            raise SystemExit("--colour-from views needs at least one view")
        labs = [to_oklab(r[m].astype(np.float64)) for _, r, m in raw]
        allp = np.concatenate(labs)
        centres, _ = kmeans(allp[rng.choice(len(allp), min(60_000, len(allp)), replace=False)], a.colors)
        idx_imgs, allidx = [], []
        for (_, r, m), lab in zip(raw, labs):
            img = np.full(m.shape, -1, np.int32)
            img[m] = assign(lab, centres)
            allidx.append(img[m])
            idx_imgs.append(grow_index(img, 4))
        palette = make_palette(np.concatenate([r[m] for _, r, m in raw]), np.concatenate(allidx))

    # Mesh and samples
    if a.colour_from == "mesh":
        V, F, VC = read_glb(pathlib.Path(a.mesh), colours=True)
        if VC is None:
            raise SystemExit("--colour-from mesh: the mesh has no COLOR_0")
        vsrgb = np.clip(VC, 0, 1) ** (1 / a.mesh_gamma) * 255  # per-vertex sRGB 0..255
    else:
        V, F = read_glb(pathlib.Path(a.mesh))
    H0 = V[:, 1].max() - V[:, 1].min()
    spacing = H0 / (max(a.heights) * a.samples_per_voxel)
    pts, nrm, sfi, sw = sample_surface(V, F, spacing)
    keep, pieces, dropped, dropped_n = drop_specks(pts, H0 / (4 * max(a.heights)), a.min_piece)
    print(f"mesh: {len(V)} vertices, {len(F)} triangles; {len(pts)} surface samples "
          f"(spacing {spacing:.4f} = 1/{a.samples_per_voxel:g} voxel at N={max(a.heights)}); "
          f"{pieces} pieces, dropped {dropped} specks ({dropped_n} samples)")
    # Placement: optional yaw (before the views are fitted, so they see the squared figure),
    # feet at y = 0, scale to height_m.
    ymin = pts[keep, 1].min()
    H = pts[keep, 1].max() - ymin
    yaw = leg_yaw(pts[keep], H, ymin) if a.yaw == "auto" else float(a.yaw)
    R = rot_y(yaw)
    print(f"yaw: {yaw:.1f} deg ({'auto, legs onto x' if a.yaw == 'auto' else 'given'})")
    Vr = (V - [0, ymin, 0]) @ R.T
    pr = (pts - [0, ymin, 0]) @ R.T
    nr = nrm @ R.T

    if a.colour_from == "mesh":
        # Each sample: its triangle's vertex colours, interpolated at the sample (sRGB). Palette:
        # k-means in Oklab over the kept samples (area-weighted, as sampled), median sRGB per cluster.
        srgb = (sw[:, :, None] * vsrgb[F[sfi]]).sum(1)
        lab = to_oklab(srgb[keep])
        centres, _ = kmeans(lab[rng.choice(len(lab), min(60_000, len(lab)), replace=False)], a.colors)
        pal = np.full(len(pts), -1, np.int32)
        pal[keep] = assign(lab, centres)
        palette = make_palette(srgb[keep], pal[keep])
        print(f"samples coloured: mesh COLOR_0 100% ({int(keep.sum())} samples)")
    else:
        views = [ViewFit(nm, r, m) for nm, r, m in raw]
        for v in views:
            print(f"view {v.name}: silhouette IoU after fit {v.fit(pr, keep):.2f}")
        pal, src = colour_samples(pr, nr, keep, views, idx_imgs, spacing)
        print("samples coloured: " + ", ".join(f"{v.name} {int((src[keep] == i).sum() / keep.sum() * 100)}%"
                                               for i, v in enumerate(views))
              + f", none {int((keep & (pal < 0)).sum() / keep.sum() * 100)}%")
    low = keep & (pr[:, 1] < 0.25 * H)
    cx, cz = pr[low, 0].mean(), pr[low, 2].mean()
    unit = a.height_m / H
    write_mesh_glb(out / f"{a.name}-mesh-1m.glb", (Vr - [cx, 0, cz]) * unit, F,
                   srgb_to_linear(vsrgb) if a.colour_from == "mesh" else None)

    for n in a.heights:
        vs = H / n
        half_x = int(np.ceil(max(cx - pr[keep, 0].min(), pr[keep, 0].max() - cx) / vs)) + 1
        half_z = int(np.ceil(max(cz - pr[keep, 2].min(), pr[keep, 2].max() - cz) / vs)) + 1
        x0, z0 = cx - half_x * vs, cz - half_z * vs
        nx, nz = 2 * half_x, 2 * half_z
        solid = inside_votes(Vr, F, x0, z0, vs, nx, n, nz)
        gi = np.floor((pr[keep] - [x0, 0, z0]) / vs).astype(int)
        gi[:, 1] = gi[:, 1].clip(0, n - 1)
        inside_only = solid.sum()
        solid[gi[:, 0], gi[:, 1], gi[:, 2]] = True
        # modal colour of coloured samples per voxel
        cnt = np.zeros((nx, n, nz, a.colors), np.int32)
        pk = pal[keep]
        okc = pk >= 0
        np.add.at(cnt, (gi[okc, 0], gi[okc, 1], gi[okc, 2], pk[okc]), 1)
        col = np.where(cnt.sum(-1) > 0, cnt.argmax(-1), -1).astype(np.int32)
        surf_coloured = int((solid & (col >= 0)).sum())
        col = fill_colours(solid, col)
        if a.majority:
            col, changed = majority_filter(solid, col, a.majority, a.majority_share)
            print(f"N={n}: majority filter, {a.majority} pass(es), share {a.majority_share:g}: "
                  f"{changed} surface voxels recoloured of {int(solid.sum())}")
        # trim empty margins symmetrically about the leg centre line (keeps it on a cell boundary)
        used_x = np.where(solid.any((1, 2)))[0]
        ex = max(half_x - used_x[0], used_x[-1] + 1 - half_x)
        used_z = np.where(solid.any((0, 1)))[0]
        ez = max(half_z - used_z[0], used_z[-1] + 1 - half_z)
        solid = solid[half_x - ex:half_x + ex, :, half_z - ez:half_z + ez]
        col = col[half_x - ex:half_x + ex, :, half_z - ez:half_z + ez]
        vm = a.height_m / n
        write_vox(out / f"{a.name}-{n}.vox", solid, col, palette)
        quads = write_glb(out / f"{a.name}-{n}.glb", solid, col, palette, vm, (ex, ez))
        X, Y, Z = solid.shape
        print(f"N={n}: voxel {vm * 1000:.2f} mm, grid {X}x{Y}x{Z} (w x h x d), {solid.sum()} voxels "
              f"({inside_only} centre-inside, rest surface-crossing), {quads} faces, "
              f"{surf_coloured} coloured from samples, {len(set(col[solid].tolist()))} palette entries used")
    if a.render:
        blender(MESH_SCRIPT, out / f"{a.name}-mesh-1m.glb", out / f"render-{a.name}-mesh")
        for n in a.heights:
            blender(BLENDER_SCRIPT, out / f"{a.name}-{n}.glb", out / f"render-{a.name}-{n}")
        compare_sheet(out, a.name, a.heights, a.height_m, a.show, a.show_back, a.ref, a.title, a.show_label)
        print(f"comparison: {out / (a.name + '-compare.png')}")


if __name__ == "__main__":
    main()
