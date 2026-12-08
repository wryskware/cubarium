"""Fine voxel authoring for the colony's building models, round 2 (BUILD-MODELS-2, 2026-11-26).

A model is a dense grid of material ids at the **fine voxel**: the world's 0.125 m cell divided
by PER = 16, so 7.8125 mm, the fine bloomcrown's and the fine colonist's voxel
(`scripts/blender/bake_fine_models.py`, 125 mm / 16). Its level chain (made by downsampling in
`cubarium_gpu::fine`) is 5 levels: 7.8, 15.6, 31.25, 62.5 and 125 mm, the last on the world's
own grid. A level's box may be at most 256 voxels an axis (`cubarium_gpu::fine::MAX_DIM`), so a
model is at most 2.0 m (16 world cells) an axis at this voxel.

Frame, as round 1's (`voxlib.py`): the anchor (0, 0, 0) is the low corner of the air cell over
the building's origin face (the sim's `Building::origin`; for the rack and the latrine the face
the colonist stands on). +y up, the front faces -z, x runs left to right seen from the front.
Coordinates here are fine voxels; `C` is one world cell (16), so `3 * C` is three cells. Boxes
are half-open: `box(x0, y0, z0, x1, y1, z1)` fills x0 <= x < x1.

The file written is the fine path's `.fvx` (FVX1) unchanged: the material names are this
module's (PALETTE), and their colours go beside it in `palette.json` (a building's colours are
its own, where a plant's or an animal's come from its species' coat).
"""

import json
import math
import os
import struct

import numpy as np

PER = 16
C = PER
WORLD_M = 0.125
VOXEL_M = WORLD_M / PER
MAX_DIM = 256

# name -> (sRGB, glows). The wood make's cut timber is the built timber wall's warm brown
# (`voxel/present.rs` WALL_LOOK_SRGB, 8A5A3C) with bark left in the vaulttree's violet plates
# (species-colours: 5F36A9 -> 4A2D8E); stone is the dressed stone wall's pale lavender grey
# (9892A8) with joints toward the world's rock indigo (2C2070); packed earth is the earth
# wall's ochre (A87A40); dug soil is the world's soil violet (59206B). Ship tech is pale hull
# panels on deep indigo frames with cyan, magenta and one warm light.
PALETTE = {
    # wood
    "wood": (0x8A5A3C, False),
    "wood_b": (0x9A6846, False),
    "wood_c": (0x7C4E36, False),
    "wood_light": (0xB48052, False),
    "wood_pale": (0xCC9C6A, False),
    "wood_dark": (0x5E3A2A, False),
    "wood_seam": (0x3C2622, False),
    "bark": (0x5F36A9, False),
    "bark_b": (0x6C3EB9, False),
    "bark_dark": (0x4A2D8E, False),
    # stone, earth, soil
    "stone": (0x9892A8, False),
    "stone_b": (0x8882A0, False),
    "stone_c": (0xA9A3B9, False),
    "stone_d": (0x777196, False),
    "stone_light": (0xBAB5C8, False),
    "stone_gap": (0x40376E, False),
    "rock": (0x4A3F8C, False),
    "earth": (0xA87A40, False),
    "earth_b": (0x9A6C3A, False),
    "earth_c": (0xB6884A, False),
    "earth_dark": (0x7E5836, False),
    "soil": (0x6B2C7E, False),
    "soil_dark": (0x59206B, False),
    # ship tech
    "hull": (0xD6D2EA, False),
    "hull_b": (0xC4C0DC, False),
    "hull_shade": (0xA6A2C6, False),
    "frame": (0x3C3866, False),
    "frame_b": (0x4C487C, False),
    "frame_dark": (0x26224C, False),
    "metal": (0x6E7C9A, False),
    "metal_light": (0x93A0BC, False),
    "metal_dark": (0x4A5674, False),
    "rubber": (0x1C1836, False),
    "decal": (0xB42A9E, False),
    "decal_warm": (0xE08A3C, False),
    # soft goods
    "hide": (0xC89A72, False),
    "hide_b": (0xB88A64, False),
    "hide_dark": (0x9A7052, False),
    "rope": (0xD8BC8C, False),
    "rope_dark": (0xB09468, False),
    "cloth": (0x9C3A7E, False),
    "cloth_b": (0x8A3070, False),
    "cloth_light": (0xC8A6E0, False),
    "cloth_pale": (0xDCC6EE, False),
    "sack": (0xB8A07A, False),
    "sack_dark": (0x9A8462, False),
    "wattle": (0x8A6E4A, False),
    "wattle_b": (0x7A6040, False),
    "wattle_dark": (0x5E4832, False),
    "thatch": (0xC2A868, False),
    "thatch_b": (0xAE9458, False),
    "thatch_dark": (0x8E7646, False),
    # stock on show
    "fruit": (0xFDA243, False),
    "leaf": (0x029894, False),
    "leaf_dark": (0x01696E, False),
    "meat": (0xB8506A, False),
    "pit": (0x241038, False),
    # lights
    "glow_cyan": (0x48ECFF, True),
    "glow_magenta": (0xFF3AE8, True),
    "glow_warm": (0xFFA250, True),
    "glow_violet": (0x9A6CFF, True),
    # the 1 m bar
    "bar_light": (0xE8E6F4, False),
    "bar_dark": (0x24204A, False),
    # fire bed, from the charcoal crust to the hot splits beneath it
    "char": (0x3C2938, False),
    "ember": (0xAD432D, False),
    "ember_hot": (0xF87930, False),
    "ember_bright": (0xFFD073, False),
}
NAMES = list(PALETTE)
ID = {n: i + 1 for i, n in enumerate(NAMES)}

OFF = (6 * C, 0, 6 * C)
DIM = (24 * C, 16 * C, 24 * C)


def hash3(x, y, z, seed=0):
    """A cheap integer hash of integer arrays (broadcast), uint32."""
    with np.errstate(over="ignore"):
        h = (np.asarray(x).astype(np.uint32) * np.uint32(0x8DA6B343)
             ^ np.asarray(y).astype(np.uint32) * np.uint32(0xD8163841)
             ^ np.asarray(z).astype(np.uint32) * np.uint32(0xCB1AB31F)
             ^ np.uint32((seed * 0x9E3779B1) & 0xFFFFFFFF))
        h ^= h >> np.uint32(15)
        h *= np.uint32(0x2C1B3C6D)
        h ^= h >> np.uint32(12)
        h *= np.uint32(0x297A2D39)
        h ^= h >> np.uint32(15)
    return h


def ids(mats):
    if mats is None:
        return None
    if isinstance(mats, str):
        mats = [mats]
    return np.array([0 if m == "air" else ID[m] for m in mats], np.uint8)


class Fine:
    def __init__(self, name, title, idea, subject="", make="", letter="", parent=""):
        self.name, self.title, self.idea = name, title, idea
        self.subject, self.make, self.letter, self.parent = subject, make, letter, parent
        self.g = np.zeros(DIM, np.uint8)

    # --- regions ----------------------------------------------------------------------
    def _region(self, x0, y0, z0, x1, y1, z1):
        lo = [int(math.floor(min(a, b))) for a, b in ((x0, x1), (y0, y1), (z0, z1))]
        hi = [int(math.ceil(max(a, b))) for a, b in ((x0, x1), (y0, y1), (z0, z1))]
        for a in range(3):
            assert lo[a] + OFF[a] >= 0 and hi[a] + OFF[a] <= DIM[a], (self.name, "outside the canvas", lo, hi)
        sl = tuple(slice(lo[a] + OFF[a], hi[a] + OFF[a]) for a in range(3))
        X, Y, Z = np.ogrid[lo[0]:hi[0], lo[1]:hi[1], lo[2]:hi[2]]
        return sl, X, Y, Z

    def _put(self, sl, mask, mat, only=None):
        v = self.g[sl]
        if only is not None:
            mask = mask & np.isin(v, ids(only))
        if mat == "air":
            v[mask] = 0
        else:
            v[mask] = ID[mat]

    # --- primitives -------------------------------------------------------------------
    def box(self, x0, y0, z0, x1, y1, z1, mat, only=None):
        sl, X, Y, Z = self._region(x0, y0, z0, x1, y1, z1)
        self._put(sl, np.ones(self.g[sl].shape, bool), mat, only)

    def clear(self, x0, y0, z0, x1, y1, z1):
        self.box(x0, y0, z0, x1, y1, z1, "air")

    def where(self, x0, y0, z0, x1, y1, z1, fn, mat, only=None):
        """Set the voxels of the box where fn(X, Y, Z) holds (X, Y, Z: voxel middles)."""
        sl, X, Y, Z = self._region(x0, y0, z0, x1, y1, z1)
        mask = np.broadcast_to(fn(X + 0.5, Y + 0.5, Z + 0.5), self.g[sl].shape)
        self._put(sl, mask, mat, only)

    def paint(self, x0, y0, z0, x1, y1, z1, mat, only=None, fn=None):
        """Recolour what is already there (never adds a voxel)."""
        sl, X, Y, Z = self._region(x0, y0, z0, x1, y1, z1)
        mask = self.g[sl] != 0
        if fn is not None:
            mask = mask & np.broadcast_to(fn(X + 0.5, Y + 0.5, Z + 0.5), mask.shape)
        self._put(sl, mask, mat, only)

    def rbox(self, x0, y0, z0, x1, y1, z1, r, mat, axes="xyz", only=None):
        """A box with its edges chamfered by r voxels (the edges running along `axes`)."""
        sl, X, Y, Z = self._region(x0, y0, z0, x1, y1, z1)
        dx = np.minimum(X - x0, x1 - 1 - X)
        dy = np.minimum(Y - y0, y1 - 1 - Y)
        dz = np.minimum(Z - z0, z1 - 1 - Z)
        mask = np.ones(self.g[sl].shape, bool)
        if "z" in axes:
            mask &= (dx + dy) >= r
        if "y" in axes:
            mask &= (dx + dz) >= r
        if "x" in axes:
            mask &= (dy + dz) >= r
        self._put(sl, mask, mat, only)

    def cyl(self, axis, a, b, lo, hi, r, mat, r_in=0.0, only=None, sx=1.0, sz=1.0):
        """A cylinder along `axis` from lo to hi, centred at (a, b) in the other two axes (in
        x, y, z order), radius r (hollow inside r_in); sx, sz squash it to an ellipse."""
        if axis == "y":
            sl, X, Y, Z = self._region(a - r * sx - 1, lo, b - r * sz - 1, a + r * sx + 1, hi, b + r * sz + 1)
            d = np.hypot((X + 0.5 - a) / sx, (Z + 0.5 - b) / sz)
        elif axis == "x":
            sl, X, Y, Z = self._region(lo, a - r * sx - 1, b - r * sz - 1, hi, a + r * sx + 1, b + r * sz + 1)
            d = np.hypot((Y + 0.5 - a) / sx, (Z + 0.5 - b) / sz)
        else:
            sl, X, Y, Z = self._region(a - r * sx - 1, b - r * sz - 1, lo, a + r * sx + 1, b + r * sz + 1, hi)
            d = np.hypot((X + 0.5 - a) / sx, (Y + 0.5 - b) / sz)
        mask = np.broadcast_to((d <= r) & (d >= r_in), self.g[sl].shape)
        self._put(sl, mask, mat, only)

    def ball(self, c, r, mat, only=None):
        rx, ry, rz = r if isinstance(r, tuple) else (r, r, r)
        sl, X, Y, Z = self._region(c[0] - rx - 1, max(0, c[1] - ry - 1), c[2] - rz - 1, c[0] + rx + 1, c[1] + ry + 1, c[2] + rz + 1)
        d = ((X + 0.5 - c[0]) / rx) ** 2 + ((Y + 0.5 - c[1]) / ry) ** 2 + ((Z + 0.5 - c[2]) / rz) ** 2
        self._put(sl, d <= 1.0, mat, only)

    def beam(self, p0, p1, r, mat, square=False, only=None):
        """A round pole (or a square bar, its side 2r) from p0 to p1 (voxel coordinates)."""
        p0, p1 = np.array(p0, float), np.array(p1, float)
        lo = np.minimum(p0, p1) - r - 1
        hi = np.maximum(p0, p1) + r + 1
        lo[1] = max(lo[1], 0)
        sl, X, Y, Z = self._region(lo[0], lo[1], lo[2], hi[0], hi[1], hi[2])
        d = p1 - p0
        n2 = float(d @ d) or 1.0
        px, py, pz = X + 0.5 - p0[0], Y + 0.5 - p0[1], Z + 0.5 - p0[2]
        t = np.clip((px * d[0] + py * d[1] + pz * d[2]) / n2, 0.0, 1.0)
        qx, qy, qz = px - t * d[0], py - t * d[1], pz - t * d[2]
        if square:
            mask = np.maximum(np.maximum(np.abs(qx), np.abs(qy)), np.abs(qz)) <= r
        else:
            mask = qx * qx + qy * qy + qz * qz <= r * r
        self._put(sl, mask, mat, only)

    # --- surfaces ---------------------------------------------------------------------
    def tone(self, x0, y0, z0, x1, y1, z1, src, mats, cell=(1, 1, 1), seed=0, share=1.0):
        """Recolour voxels of `src` by blocks of `cell` voxels: each block takes one of
        `mats` by a hash (`share` of the blocks; the rest stay)."""
        sl, X, Y, Z = self._region(x0, y0, z0, x1, y1, z1)
        h = hash3(X // cell[0], Y // cell[1], Z // cell[2], seed)
        v = self.g[sl]
        pick = ids(mats)[(h >> np.uint32(8)) % np.uint32(len(mats))]
        mask = np.isin(v, ids(src)) & np.broadcast_to((h & np.uint32(255)) < int(share * 256), v.shape)
        v[mask] = np.broadcast_to(pick, v.shape)[mask]

    def planks(self, x0, y0, z0, x1, y1, z1, run, across, w, seed=0, mats=("wood", "wood_b", "wood_c"), seam="wood_seam",
               joint=0, only=None, grain=True):
        """Boards filling the box: their length along `run`, laid side by side along `across`,
        each `w` voxels wide with a dark seam, each board its own tone, with grain streaks and
        (joint > 0) butt joints about every `joint` voxels."""
        sl, X, Y, Z = self._region(x0, y0, z0, x1, y1, z1)
        co = {"x": X, "y": Y, "z": Z}
        lo = {"x": min(x0, x1), "y": min(y0, y1), "z": min(z0, z1)}
        third = ({"x", "y", "z"} - {run, across}).pop()
        A = co[across] - lo[across]
        R = co[run] - lo[run]
        T = co[third] - lo[third]
        board = A // w
        h = hash3(board, 0, 0, seed)
        pick = ids(mats)[h % np.uint32(len(mats))]
        v = self.g[sl]
        mask = np.ones(v.shape, bool) if only is None else np.isin(v, ids(only))
        out = np.broadcast_to(pick, v.shape).copy()
        if grain:
            g = hash3((R + (h % np.uint32(97)).astype(np.int64)) // 11, A, T // 2, seed + 1)
            streak = np.broadcast_to((g & np.uint32(15)) == 0, v.shape)
            alt = ids(mats)[(h + np.uint32(1)) % np.uint32(len(mats))]
            out[streak] = np.broadcast_to(alt, v.shape)[streak]
        seams = np.broadcast_to((A % w) == w - 1, v.shape)
        if joint:
            jpos = (R + (h % np.uint32(joint)).astype(np.int64)) % joint
            seams = seams | np.broadcast_to(jpos == 0, v.shape)
        out[seams] = ID[seam]
        v[mask] = out[mask]

    def drystone(self, x0, y0, z0, x1, y1, z1, src="stone", mats=("stone", "stone_b", "stone_c", "stone_d"), gap="stone_gap",
                 seed=0, course=7, length=13, depth=11, polar=None, relief=True):
        """Turn the voxels of `src` in the box into dry-stone: courses `course` voxels high of
        stones about `length` long and `depth` deep, the joints staggered course to course,
        each stone its own tone; joints are cut one voxel into the surface over a dark voxel,
        and (relief) some stones sit one voxel back. `polar=(cx, cz, R)` lays the stones round
        a centre (a round wall), their length measured along the circle of radius R."""
        sl, X, Y, Z = self._region(x0, y0, z0, x1, y1, z1)
        v = self.g[sl]
        shape = v.shape
        is_src = np.isin(v, ids(src))
        if polar:
            cx, cz, R = polar
            ang = np.arctan2(Z + 0.5 - cz, X + 0.5 - cx)
            U = np.floor((ang + math.pi) * R).astype(np.int64)
            W = np.floor(np.hypot(X + 0.5 - cx, Z + 0.5 - cz)).astype(np.int64)
            wrap = int(round(2 * math.pi * R))
        else:
            U, W, wrap = X - min(x0, x1) + 0 * Z, Z - min(z0, z1) + 0 * X, 0
        J = (Y - min(y0, y1)) // course
        yl = (Y - min(y0, y1)) % course

        def split(P, L, salt):
            """Stone index and whether the voxel is the stone's first, along one axis."""
            offs = (hash3(J, salt, 0, seed) % np.uint32(L)).astype(np.int64)
            q = P + offs
            i0 = q // L
            jit = lambda i: (hash3(i, J, salt, seed + 7) % np.uint32(max(1, L // 2))).astype(np.int64) - L // 4
            b0 = i0 * L + jit(i0)
            b1 = (i0 + 1) * L + jit(i0 + 1)
            idx = np.where(q >= b1, i0 + 1, np.where(q < b0, i0 - 1, i0))
            start = np.where(q >= b1, b1, np.where(q < b0, (i0 - 1) * L + jit(i0 - 1), b0))
            return idx, q == start

        iu, gu = split(U, length, 1)
        iw, gw = split(W, depth, 2)
        if wrap:
            iu = iu % max(1, wrap // length)
        stone = hash3(iu, J, iw, seed + 3)
        pick = np.broadcast_to(ids(mats)[stone % np.uint32(len(mats))], shape)
        gaps = np.broadcast_to(gu | gw | (yl == 0), shape)
        # the surface of the whole shape (any empty 6-neighbour), before anything is cut
        full = self.g != 0
        pad = np.pad(full, 1, constant_values=False)
        inner = pad[2:, 1:-1, 1:-1] & pad[:-2, 1:-1, 1:-1] & pad[1:-1, 2:, 1:-1] & pad[1:-1, 1:-1, 2:] & pad[1:-1, 1:-1, :-2]
        # the ground is not an open side: a voxel on y = 0 counts its underside as covered
        below = pad[1:-1, :-2, 1:-1].copy()
        below[:, 0, :] = True
        surface = (full & ~(inner & below))[sl]
        v[is_src] = pick[is_src]
        v[is_src & gaps] = ID[gap]
        v[is_src & gaps & surface] = 0
        if relief:
            back = np.broadcast_to(((stone >> np.uint32(9)) % np.uint32(4)) == 0, shape)
            v[is_src & back & surface & ~gaps] = 0

    def weave(self, x0, y0, z0, x1, y1, z1, run, stake=9, withy=4, mats=("wattle", "wattle", "wattle_b"), dark="wattle_dark", only=None,
              relief=False):
        """Wattle on the voxels already in the box: withies `withy` voxels high running along
        `run`, each its own tone over a one-voxel dark line, passing in front of and behind
        upright stakes every `stake` voxels. With `relief` (a flat wall, `run` x or z, the box
        its thickness) a withy that passes behind sits one voxel back on both faces. The dark
        line is a quarter of the surface and never a whole block, so the light tone leads at
        every level of the chain."""
        sl, X, Y, Z = self._region(x0, y0, z0, x1, y1, z1)
        R = (X - min(x0, x1)) if run == "x" else (Z - min(z0, z1))
        T = (Z - min(z0, z1)) if run == "x" else (X - min(x0, x1))
        thick = abs(z1 - z0) if run == "x" else abs(x1 - x0)
        row = (Y - min(y0, y1)) // withy
        bay = R // stake
        front = (((row + bay) % 2) == 0) | ((R % stake) < stake * 0.3)
        v = self.g[sl]
        mask = (v != 0) if only is None else np.isin(v, ids(only))
        out = np.broadcast_to(ids(mats)[row % len(mats)] + 0 * bay + 0 * T, v.shape).copy()
        out[np.broadcast_to(((Y - min(y0, y1)) % withy) == 0, v.shape)] = ID[dark]
        if relief:
            face = (T == 0) | (T == thick - 1)
            out[np.broadcast_to(face & ~front, v.shape)] = 0
        v[mask] = out[mask]

    # --- facts ------------------------------------------------------------------------
    def bounds(self):
        nz = np.nonzero(self.g)
        lo = [int(nz[a].min()) - OFF[a] for a in range(3)]
        hi = [int(nz[a].max()) - OFF[a] + 1 for a in range(3)]
        return lo, hi

    def info(self):
        lo, hi = self.bounds()
        size = [hi[a] - lo[a] for a in range(3)]
        assert max(size) <= MAX_DIM, (self.name, "past the fine path's 256-voxel box", size)
        cells_lo = [math.floor(lo[a] / C) for a in range(3)]
        cells_hi = [math.ceil(hi[a] / C) for a in range(3)]
        return {
            "name": self.name, "title": self.title, "idea": self.idea, "subject": self.subject, "make": self.make,
            "letter": self.letter, "parent": self.parent,
            "lo": lo, "hi": hi, "size_voxels": size,
            "size_m": [round(s * VOXEL_M, 3) for s in size],
            "world_cells": [cells_hi[a] - cells_lo[a] for a in range(3)],
            "cells_lo": cells_lo, "cells_hi": cells_hi,
            "voxels": int(np.count_nonzero(self.g)),
            "voxel_m": VOXEL_M, "per_world": PER, "levels": int(math.log2(PER)) + 1,
        }

    def write_fvx(self, path):
        """FVX1 as `scripts/blender/bake_fine_models.py` writes it: kind 0 (static, as a
        plant), no bones; a light's cells carry the accent tag (0x30) as round 1's `.cvm`s."""
        idx = np.nonzero(self.g)
        mats = self.g[idx]
        used = sorted(set(int(m) for m in np.unique(mats)))
        remap = np.zeros(256, np.uint8)
        tags = np.zeros(256, np.uint8)
        for i, m in enumerate(used):
            remap[m] = i
            tags[m] = 0x30 if PALETTE[NAMES[m - 1]][1] else 0x00
        b = bytearray(b"FVX1")
        b += struct.pack("<BfH", 0, VOXEL_M, PER)
        b += struct.pack("<B", len(used))
        for m in used:
            enc = NAMES[m - 1].encode()
            b += struct.pack("<B", len(enc)) + enc
        b += struct.pack("<B", 0)
        n = len(mats)
        b += struct.pack("<I", n)
        rec = np.zeros(n, dtype=[("x", "<i2"), ("y", "<i2"), ("z", "<i2"), ("m", "u1"), ("t", "u1"), ("b", "u1")])
        rec["x"], rec["y"], rec["z"] = idx[0] - OFF[0], idx[1] - OFF[1], idx[2] - OFF[2]
        rec["m"], rec["t"] = remap[mats], tags[mats]
        b += rec.tobytes()
        with open(path, "wb") as f:
            f.write(b)
        return len(b)


def write_palette(path):
    with open(path, "w") as f:
        json.dump({n: {"srgb": f"#{rgb:06X}", "glows": glows} for n, (rgb, glows) in PALETTE.items()}, f, indent=1)


def ruler():
    """The 1 m bar: 0.125 m square, banded every 0.25 m."""
    m = Fine("ruler", "1 m bar", "")
    for k in range(4):
        m.box(0, k * 2 * C, 0, C, (k + 1) * 2 * C, C, "bar_dark" if k % 2 == 0 else "bar_light")
    return m
