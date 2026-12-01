#!/usr/bin/env python3
"""Mock-up: latticevine drawn as sub-voxel cubes, four candidate rules beside plain cells.

    python3 art/gen/tools/vine_fine_mock.py OUT_DIR

A look mock-up for Wrysk to pick from (2026-12-01); nothing here is in the renderer. It
builds one mock rock wall (12 x 8 faces, a ledge, an overhang, a recess), grows a cover
on it the way the simulation holds one (covered faces, each with a leafiness, a spur, a
parent face toward its root), and turns that cover into cubes by each candidate RULE. A
rule reads only what a renderer would have for a face: its leafiness, its spur, which
neighbouring faces are covered, its parent and children, and hashes of world positions.

Each candidate's finest cubes go through the fine models' level chain as
`crates/cubarium-gpu/src/fine.rs` makes it (mean cover per level, the colour covering
most, drawn by the ball rule), so the coarser pictures are what the chain would draw.

Pictures are drawn here, with no GPU and no window: an orthographic view, three flat face
tones (top, front, side), no shadows and no ambient occlusion, antialiased by drawing at
twice the size. Writes into OUT_DIR:

    vine-candidates-sheet.png   the labelled sheet
    vine-<name>.glb             the close wall of each column (rock and vine as two objects)
    vine-counts.json            cubes and drawn faces per covered face, by level
    panels/                     every panel on its own
"""

from __future__ import annotations

import json
import math
import pathlib
import random
import struct
import sys

import numpy as np
from PIL import Image, ImageDraw, ImageFont

# ------------------------------------------------------------------ the mock wall

F = 8  # finest cells per world voxel (a world voxel is 0.125 m)
NX, NY, NZ = 12, 10, 5  # voxels: y 0 is the floor, y 1..8 the wall, y 9 open air
VOXEL_M = 0.125

DIRS = {
    "PZ": dict(n=(0, 0, 1), u=(1, 0, 0), v=(0, 1, 0)),
    "PX": dict(n=(1, 0, 0), u=(0, 0, 1), v=(0, 1, 0)),
    "NX": dict(n=(-1, 0, 0), u=(0, 0, 1), v=(0, 1, 0)),
    "DN": dict(n=(0, -1, 0), u=(1, 0, 0), v=(0, 0, 1)),
}
UP, RIGHT, DOWN, LEFT = 0, 1, 2, 3

# Palette. The vine colours are `colours::vine`'s and the dossier's (D15), unchanged.
PAL = [
    ("empty", 0x000000),
    ("rock0", 0x4A2EA8),
    ("rock1", 0x452A9E),
    ("rock2", 0x5034B0),
    ("floor", 0x3A2378),
    ("leaf_dark", 0x1E2798),   # Density::Thin body, the shingle ramp's base
    ("leaf", 0x2B6AD0),        # Density::Full body
    ("leaf_tip", 0x42C5F8),    # the glint: newest scale, bell mouth, bead seed
    ("runner_old", 0x2A0E4A),  # Density::Bare body
    ("runner", 0x3A1A7A),      # Density::Bare glint, the bud
    ("holdfast", 0x510B6D),
    ("bell", 0xB99BE6),
    ("bead", 0xFF2AFC),
]
C = {name: i for i, (name, _) in enumerate(PAL)}
INK = (0x14, 0x0A, 0x3C)  # colours.rs: shadows lean toward the scene's deep indigo
TONE = {"top": 0.0, "front": 0.20, "side": 0.42}  # how far each face leans toward INK
BG = (0x0C, 0x08, 0x18)


def h32(*vals) -> int:
    x = 0x9E3779B9
    for v in vals:
        x ^= int(v) & 0xFFFFFFFF
        x = (x * 0x85EBCA6B) & 0xFFFFFFFF
        x ^= x >> 13
        x = (x * 0xC2B2AE35) & 0xFFFFFFFF
        x ^= x >> 16
    return x


def h01(*vals) -> float:
    return h32(*vals) / 4294967296.0


def front_of(x: int, y: int) -> int:
    """The frontmost rock voxel's z in column (x, y) of the wall."""
    f = 1
    if x <= 4 and 1 <= y <= 3:
        f = 2  # the ledge block
    if x <= 1 and y == 1:
        f = 3  # a step at its foot
    if 6 <= x <= 9 and 6 <= y <= 7:
        f = 3  # the overhang
    if x >= 10 and y >= 5:
        f = 0  # a recess
    if 7 <= x <= 8 and y <= 2:
        f = 2  # a boulder at the foot
    return f


class Face:
    def __init__(self, x, y, z, d, fid):
        self.x, self.y, self.z, self.d, self.id = x, y, z, d, fid
        self.nb = [None] * 4
        self.blocked = h01(fid, 4321) < 0.07  # a face no vine takes: holes in the cover
        self.covered = False
        self.owner = None
        self.parent_side = None
        self.root_side = None
        self.child_sides = []
        self.dist = 0
        self.L = 0.0
        self.spur = "bare"

    @property
    def frame(self):
        return DIRS[self.d]

    def corner(self):
        x, y, z = self.x, self.y, self.z
        return {"PZ": (x, y, z + 1), "PX": (x + 1, y, z), "NX": (x, y, z), "DN": (x, y, z)}[self.d]

    def edge_key(self, side):
        o = np.array(self.corner())
        u, v = np.array(self.frame["u"]), np.array(self.frame["v"])
        p, axis = {UP: (o + v, u), RIGHT: (o + u, v), DOWN: (o, u), LEFT: (o, v)}[side]
        return (int(p[0]), int(p[1]), int(p[2]), int(np.argmax(axis)))

    def base(self, fc):
        x, y, z = self.x, self.y, self.z
        return {
            "PZ": (fc * x, fc * y, fc * (z + 1)),
            "PX": (fc * (x + 1), fc * y, fc * z),
            "NX": (fc * x - 1, fc * y, fc * z),
            "DN": (fc * x, fc * y - 1, fc * z),
        }[self.d]

    def cell(self, fc, i, j, k):
        b, f = self.base(fc), self.frame
        return tuple(b[a] + i * f["u"][a] + j * f["v"][a] + k * f["n"][a] for a in range(3))

    def plane(self, fc):
        """(hash of the plane, U of local i = 0, V of local j = 0): features hashed from
        plane coordinates are the same seen from either of two coplanar faces."""
        b, f = self.base(fc), self.frame
        dot = lambda a, c: sum(a[t] * c[t] for t in range(3))
        return h32(sum(map(ord, self.d)), dot(b, f["n"])), dot(b, f["u"]), dot(b, f["v"])

    @property
    def side_face(self):
        return self.d != "DN"


class Scene:
    def __init__(self, seed=20261201):
        self.rock = np.zeros((NX, NY, NZ), bool)
        for x in range(NX):
            self.rock[x, 0, :] = True
            for y in range(1, 9):
                self.rock[x, y, : front_of(x, y) + 1] = True
        self.faces = []
        for x in range(NX):
            for y in range(1, 9):
                for z in range(NZ):
                    if not self.rock[x, y, z]:
                        continue
                    for d, fr in DIRS.items():
                        q = (x + fr["n"][0], y + fr["n"][1], z + fr["n"][2])
                        if 0 <= q[0] < NX and 0 <= q[2] < NZ and not self.rock[q]:
                            self.faces.append(Face(x, y, z, d, len(self.faces)))
        edges = {}
        for f in self.faces:
            for s in range(4):
                edges.setdefault(f.edge_key(s), []).append((f, s))
        for group in edges.values():
            for f, s in group:
                others = [g for g, _ in group if g is not f]
                others.sort(key=lambda g: g.d != f.d)  # a coplanar neighbour first
                f.nb[s] = others[0] if others else None
        self.grow(seed)

    def air(self, cell, fc):
        v = (cell[0] // fc, cell[1] // fc, cell[2] // fc)
        return 0 <= v[0] < NX and 0 <= v[1] < NY and 0 <= v[2] < NZ and not self.rock[v]

    def find(self, x, y, z, d):
        return next(f for f in self.faces if (f.x, f.y, f.z, f.d) == (x, y, z, d))

    def grow(self, seed):
        """Three vines, grown face to face from a root as the simulation spreads one, so
        every covered face has a parent toward its root."""
        rng = random.Random(seed)
        roots = [  # (first face, the side its root is on, face count, climbs?)
            (self.find(3, 1, 2, "PZ"), DOWN, 24, True),   # rooted in the soil at the foot
            (self.find(8, 7, 3, "PZ"), UP, 34, False),    # rooted on top of the overhang
            (self.find(1, 4, 1, "PZ"), DOWN, 28, True),   # rooted on the ledge
            (self.find(10, 1, 1, "PZ"), DOWN, 9, True),   # a young one at the foot on the right
        ]
        counts = []
        for owner, (f, side, _, _) in enumerate(roots):
            f.covered, f.owner, f.root_side, f.dist, f.blocked = True, owner, side, 0, False
            counts.append(1)
        live = True
        while live:
            live = False
            for owner, (_, _, target, climbs) in enumerate(roots):
                if counts[owner] >= target:
                    continue
                options = []
                for f in self.faces:
                    if not f.covered or f.owner != owner:
                        continue
                    for s in range(4):
                        g = f.nb[s]
                        if g is None or g.covered or g.blocked:
                            continue
                        w = 1.0 / (1.0 + 0.2 * f.dist)
                        if f.side_face and s == (UP if climbs else DOWN):
                            w *= 2.5
                        if f.side_face and s == (DOWN if climbs else UP):
                            w *= 0.4
                        options.append((w, f, s, g))
                if not options:
                    continue
                live = True
                _, f, s, g = rng.choices(options, weights=[o[0] for o in options])[0]
                g.covered, g.owner, g.dist = True, owner, f.dist + 1
                g.parent_side = g.nb.index(f) if f in g.nb else None
                f.child_sides.append(s)
                counts[owner] += 1
        self.covered = [f for f in self.faces if f.covered]
        for f in self.covered:  # a leafiness gradient: full on the left, bare runner on the right
            f.L = float(np.clip(1.3 - 0.105 * f.x + 0.16 * (h01(f.id, 77) - 0.5), 0.0, 1.0))
            if f.L < 0.14:
                f.L = 0.0
        self.spurs()

    def spurs(self):
        """A few spurs in flower and in fruit, clustered as the simulation's scatter can
        leave them, and two buds."""
        def near(cx, cy, n, free):
            c = sorted(free, key=lambda f: (f.x - cx) ** 2 + (f.y - cy) ** 2 + 0.3 * h01(f.id, 5))
            return c[:n]
        free = [f for f in self.covered if f.side_face]
        for cx, cy, n, phase in [(2.5, 6.5, 5, "flower"), (8.0, 6.5, 2, "flower"), (6.0, 3.5, 4, "fruit"),
                                 (10.5, 2.5, 2, "fruit"), (1.0, 2.0, 2, "bud"), (4.5, 7.5, 1, "bud")]:
            for f in near(cx, cy, n, free):
                f.spur = phase
                free.remove(f)

    def state(self, dormant=False, full=False):
        """Set the wall's state: as grown, dormant (leafless; flowers and buds stop, fruit
        hangs on), or every face full with no spur (the cost ceiling)."""
        for f in self.covered:
            if not hasattr(f, "L0"):
                f.L0, f.spur0 = f.L, f.spur
            f.L = 0.0 if dormant else 1.0 if full else f.L0
            f.spur = (f.spur0 if f.spur0 == "fruit" else "bare") if dormant else "bare" if full else f.spur0


def lsm(f: Face, a: float, b: float) -> float:
    """Leafiness at a point of a face (a, b in 0..1), blended toward each neighbour's across
    their shared edge (a bare neighbour counts 0), so density has no step at a face edge
    and thins toward the edge of the cover."""
    L = f.L
    e = [(L + (g.L if g is not None and g.covered else 0.0)) / 2 for g in f.nb]
    g = [[(e[LEFT] + e[DOWN]) / 2, e[LEFT], (e[LEFT] + e[UP]) / 2],
         [e[DOWN], L, e[UP]],
         [(e[RIGHT] + e[DOWN]) / 2, e[RIGHT], (e[RIGHT] + e[UP]) / 2]]
    x, y = min(max(a, 0.0), 1.0) * 2, min(max(b, 0.0), 1.0) * 2
    ix, iy = min(1, int(x)), min(1, int(y))
    fx, fy = x - ix, y - iy
    return ((g[ix][iy] * (1 - fx) + g[ix + 1][iy] * fx) * (1 - fy)
            + (g[ix][iy + 1] * (1 - fx) + g[ix + 1][iy + 1] * fx) * fy)


def vnoise(seed, x, y, wl):
    gx, gy = x / wl, y / wl
    ix, iy = math.floor(gx), math.floor(gy)
    fx, fy = gx - ix, gy - iy
    fx, fy = fx * fx * (3 - 2 * fx), fy * fy * (3 - 2 * fy)
    v = lambda a, b: h01(seed, a, b)
    return ((v(ix, iy) * (1 - fx) + v(ix + 1, iy) * fx) * (1 - fy)
            + (v(ix, iy + 1) * (1 - fx) + v(ix + 1, iy + 1) * fx) * fy)


# ------------------------------------------------------------------ cubes

class Canvas:
    """The finest cubes of one candidate: world cell -> palette index, air cells only."""

    def __init__(self, sc: Scene, fc: int):
        self.sc, self.fc, self.cells = sc, fc, {}

    def put(self, f: Face, i, j, k, col, over=True):
        c = f.cell(self.fc, i, j, k)
        if not self.sc.air(c, self.fc):
            return False
        if over or c not in self.cells:
            self.cells[c] = col
        return True

    def has(self, f, i, j, k):
        return f.cell(self.fc, i, j, k) in self.cells

    def top(self, f, i, j):
        for k in range(self.fc - 1, -1, -1):
            if self.has(f, i, j, k):
                return k
        return -1


def line4(a, b):
    """A 4-connected line of cells from a to b."""
    (x, y), (bx, by) = a, b
    dx, dy = abs(bx - x), abs(by - y)
    sx, sy = (1 if bx > x else -1), (1 if by > y else -1)
    err, pts = dx - dy, [(x, y)]
    while (x, y) != (bx, by):
        if (2 * err > -dy and x != bx) or y == by:
            err -= dy
            x += sx
        else:
            err += dx
            y += sy
        pts.append((x, y))
    return pts


def wander(a, b, s, seed):
    """A line from a to b bent through a hashed midpoint, so no runner is straight."""
    mx = (a[0] + b[0]) // 2 + h32(seed, 1) % 3 - 1
    my = (a[1] + b[1]) // 2 + h32(seed, 2) % 3 - 1
    m = (min(max(mx, 0), s - 1), min(max(my, 0), s - 1))
    return line4(a, m) + line4(m, b)[1:]


def face_paths(f: Face, s: int):
    """The face's runner: from the edge shared with its parent (or its root's side) to a
    hashed node inside the face, then from the node to each child's edge. A tree, not a
    net: no runner is drawn toward a neighbour that is not its parent or child. An edge is
    crossed at a place hashed from the edge, so both faces agree on it."""
    node = (s // 4 + h32(f.id, 11) % (s // 2), s // 4 + h32(f.id, 12) % (s // 2))

    def at_edge(side):
        t = 1 + h32(*f.edge_key(side), 5) % (s - 2)
        return [(t, s - 1), (s - 1, t), (t, 0), (0, t)][side]

    paths = []
    entry = f.parent_side if f.parent_side is not None else f.root_side
    if entry is not None:
        paths.append(wander(at_edge(entry), node, s, h32(f.id, entry)))
    for side in f.child_sides:
        paths.append(wander(node, at_edge(side), s, h32(f.id, side, 9)))
    return node, paths


def draw_runners(cv: Canvas, thick=False, burl=False):
    s = cv.fc
    out = {}
    for f in cv.sc.covered:
        node, paths = face_paths(f, s)
        trunk = thick and (f.dist <= 1 or len(f.child_sides) >= 2)
        col = C["runner_old"] if f.dist <= 3 or trunk else C["runner"]
        for p in paths:
            for n, (i, j) in enumerate(p):
                cv.put(f, i, j, 0, col)
                if trunk and n + 1 < len(p):
                    di, dj = p[n + 1][0] - i, p[n + 1][1] - j
                    cv.put(f, i + abs(dj), j + abs(di), 0, col)
        cv.put(f, node[0], node[1], 0, C["holdfast"])
        if burl:
            cv.put(f, node[0], node[1], 1, col)
        out[f.id] = (node, paths)
    for f in cv.sc.covered:  # join a runner round a convex corner
        if f.parent_side is None:
            continue
        p = f.nb[f.parent_side]
        if p.d == f.d:
            continue
        a = f.cell(s, *out[f.id][1][0][0], 0)
        side = p.nb.index(f)
        t = 1 + h32(*p.edge_key(side), 5) % (s - 2)
        b = p.cell(s, *[(t, s - 1), (s - 1, t), (t, 0), (0, t)][side], 0)
        for m in range(1, 7):
            c = tuple(a[x] if m >> x & 1 else b[x] for x in range(3))
            d1 = sum(abs(c[x] - a[x]) for x in range(3))
            d2 = sum(abs(c[x] - b[x]) for x in range(3))
            if d1 == 1 and d2 == 1 and cv.sc.air(c, s):
                cv.cells[c] = C["runner"]
    return out


def hang(f: Face, i, j, k, a, h, o):
    """Local cell of an accent part: `a` along the face, `h` cubes hanging, `o` cubes out."""
    return (i + a, j - h, k + o) if f.side_face else (i + a, j + o, k + h)


def accent(cv: Canvas, f: Face, i, j):
    """The face's spur, where the simulation has one in bud, flower or fruit: a small
    hanging cluster at a hashed place, never a mark in the middle of the face."""
    if f.spur == "bare":
        return
    k = cv.top(f, i, j) + 1
    put = lambda a, h, o, col: cv.put(f, *hang(f, i, j, k, a, h, o), col)
    hs = h32(f.id, 41)
    if cv.fc == 4:  # quarter-voxel cubes: the smallest shapes that still read
        if f.spur == "flower":
            for da, dh in [(0, 0), (1 if hs & 1 else -1, 1)]:
                put(da, dh, 0, C["bell"])
                put(da, dh, 1, C["bell"])
                put(da, dh + 1, 1, C["leaf_tip"])
                put(da, dh + 1, 0, C["bell"])
        elif f.spur == "fruit":
            for a, h, o in [(0, 0, 0), (1, 0, 0), (0, 1, 0), (0, 0, 1), (1, 1, 0)]:
                put(a, h, o, C["bead"])
            put(1, 1, 1, C["leaf_tip"])
        else:
            put(0, 0, 0, C["runner"])
            put(0, 0, 1, C["bell"])
        return
    if f.spur == "flower":  # a cluster of bells: one large, one or two small
        bells = [(0, 0, True), ((2 if hs & 1 else -3), 1 + (hs >> 1) % 2, False)]
        if hs & 4:
            bells.append(((-3 if hs & 1 else 3), -2, False))
        for da, dh, big in bells:
            put(da, dh, 0, C["runner"])
            if big:
                for a in (0, 1):
                    for h in (1, 2):
                        for o in (0, 1):
                            put(da + a, dh + h, o, C["bell"])
                for a in (-1, 0, 1, 2):
                    put(da + a, dh + 3, 0, C["bell"])
                    put(da + a, dh + 3, 1, C["leaf_tip"] if a in (0, 1) else C["bell"])
            else:
                put(da, dh + 1, 0, C["bell"])
                put(da, dh + 1, 1, C["bell"])
                for a in (0, 1):
                    put(da + a - (hs >> 3 & 1), dh + 2, 0, C["bell"])
                    put(da + a - (hs >> 3 & 1), dh + 2, 1, C["leaf_tip"])
    elif f.spur == "fruit":  # a round bunch of beads, a seed showing in two of them
        put(0, 0, 0, C["runner"])
        beads = [(a, h, o) for a in (0, 1) for h in (1, 2) for o in (0, 1)]
        extra = [(-1, 2, 0), (2, 1, 0), (0, 3, 0), (1, 3, 1), (-1, 1, 1), (2, 2, 1), (0, 0, 1)]
        beads += [extra[(hs + n * 3) % len(extra)] for n in range(3 + hs % 2)]
        for b in beads:
            put(*b, C["bead"])
        put(hs & 1, 1 + (hs >> 1 & 1), 2, C["leaf_tip"])
        put(1 - (hs & 1), 2 - (hs >> 1 & 1), 2, C["bead"])
        if hs & 8:
            put(*extra[(hs + 3) % len(extra)][:2], 2, C["leaf_tip"])
    else:  # a bud
        put(0, 0, 0, C["runner"])
        put(0, 1, 0, C["runner"])
        put(0, 1, 1, C["bell"])


def spur_spot(f: Face, s: int, cells=None):
    """Where a face's spur hangs: a hashed place inside it, or on one of the given cells."""
    if cells:
        inside = [c for c in cells if 1 <= c[0] < s - 1 and 2 <= c[1] < s]
        if inside:
            return inside[h32(f.id, 43) % len(inside)]
    return (1 + h32(f.id, 44) % (s - 2), max(2, s // 2) + h32(f.id, 45) % (s // 2))


def strands(cv: Canvas, f: Face, starts, length, dormant, leaflets):
    """Hanging strands: from each start cell straight down (world down), one cube thick,
    until rock. Leafy: blue cubes with a cyan tip (and side leaflets); dormant: bare cord."""
    fc = cv.fc
    for (i, j, k), n in zip(starts, length):
        c0 = f.cell(fc, i, j, k)
        for m in range(n):
            c = (c0[0], c0[1] - m, c0[2])
            if not cv.sc.air(c, fc):
                break
            hs = h32(*c0, m)
            if dormant:
                cv.cells[c] = C["runner_old"] if m % 3 else C["runner"]
                continue
            cv.cells[c] = C["leaf_tip"] if m == n - 1 else C["leaf"] if (m + hs) % 3 else C["leaf_dark"]
            if leaflets and m % 2 == 1 and m < n - 1:
                side = 1 if (m // 2 + hs) % 2 else -1
                ax = 2 if f.d in ("PX", "NX") else 0
                d = list(c)
                d[ax] += side
                if cv.sc.air(tuple(d), fc):
                    cv.cells.setdefault(tuple(d), C["leaf"] if hs & 2 else C["leaf_dark"])


def open_below(cv: Canvas, f: Face):
    """Whether a side face is the bottom edge of its cover with air under it."""
    g = f.nb[DOWN]
    return f.side_face and not (g is not None and g.covered and g.d == f.d) \
        and cv.sc.air(f.cell(cv.fc, cv.fc // 2, -1, 0), cv.fc)


# ------------------------------------------------------------------ the candidates


def tone(pk, u, v, L, wl):
    """A leaf's colour, from a slow noise in wall coordinates so that neighbouring leaves
    share a tone in clumps wider than a face: the dark base blue (more of it as leafiness
    falls, as `colours::vine` goes dark when thin) or the full blue."""
    return C["leaf_dark"] if vnoise(pk + 17, u, v, wl) < 0.78 - 0.55 * L else C["leaf"]


def build_shingle(sc: Scene, dormant: bool) -> Canvas:
    """1 SHINGLE MAT. Rounded leaf scales, 3 to 5 cubes wide and 3 or 4 tall, in rows 3
    cubes apart with a scale about every 4 cubes along a row; every row starts at its own
    hashed offset and every scale is nudged by a hash (rows 3 apart never line up with the
    8-cube face, so no two faces get the same layout). A scale's top row lies on the rock and the rest stands one
    cube proud, over the top of the scale below. A scale is drawn when a hash is under the
    leafiness at its seed; it belongs to the face its seed is in and overhangs the edges."""
    cv = Canvas(sc, 8)
    run = draw_runners(cv)
    if dormant:
        twigs(cv, run)
    for f in sc.covered:
        if f.L > 0:
            pk, u0, v0 = f.plane(8)
            for gv in range((v0 + 9) // 3, v0 // 3 - 1, -1):
                off = h32(pk, gv, 1) % 4
                for gu in range((u0 - off) // 4 - 1, (u0 + 8 - off) // 4 + 2):
                    u = 4 * gu + off + h32(pk, gu, gv, 2) % 3 - 1
                    v = 3 * gv + h32(pk, gu, gv, 3) % 2
                    i, j = u - u0, v - v0
                    if not (0 <= i < 8 and 0 <= j < 8):
                        continue
                    L = lsm(f, (i + 0.5) / 8, (j + 0.5) / 8)
                    hs = h32(pk, gu, gv, 4)
                    if h01(pk, gu, gv, 5) >= min(0.97, 0.05 + 1.1 * L):
                        continue
                    w = (3 + hs % 2) if L < 0.5 else (4 + hs % 3)
                    rows = 3 + (hs >> 2) % 2
                    col = tone(pk, u, v, L, 9.0)
                    new = col == C["leaf"] and h01(pk, gu, gv, 6) < 0.06 + 0.26 * L
                    for r in range(rows):
                        narrow = r == 0 or r == rows - 1
                        a0, a1 = -(w // 2) + (1 if narrow else 0), w - w // 2 - 1 - (1 if narrow else 0)
                        for a in range(a0, a1 + 1):
                            if r:
                                cv.put(f, i + a, j - r, 0, col, over=False)
                            cv.put(f, i + a, j - r, 1 if r else 0,
                                   C["leaf_tip"] if new and r == rows - 1 else col)
        accent(cv, f, *spur_spot(f, 8))
    return cv


def twigs(cv: Canvas, run):
    """Dormant: short bare twigs off the runners, where leaves were."""
    for f in cv.sc.covered:
        for p in run[f.id][1]:
            for n in range(1, len(p) - 1):
                hs = h32(f.id, p[n][0], p[n][1], 21)
                if hs % 3:
                    continue
                di, dj = p[n + 1][0] - p[n][0], p[n + 1][1] - p[n][1]
                side = 1 if hs & 4 else -1
                for m in range(1, 2 + (hs >> 4) % 2):
                    cv.put(f, p[n][0] - dj * side * m, p[n][1] + di * side * m, 0, C["runner"], over=False)


IVY = [  # ivy leaves: (across, away from the stalk), the stalk under (0, 0)
    [(0, 0), (1, 0), (0, 1), (1, 1)],
    [(-1, 0), (0, 0), (1, 0), (-1, 1), (0, 1), (1, 1), (0, 2)],
    [(-1, 0), (0, 0), (1, 0), (-2, 1), (-1, 1), (0, 1), (1, 1), (2, 1), (-1, 2), (0, 2), (1, 2), (0, 3)],
]


def build_tracery(sc: Scene, dormant: bool) -> Canvas:
    """2 RUNNER AND LEAVES. The runner tree is the picture: wandering stems one cube wide
    (two at a root) with a side twig or two per face, and separate pointed ivy leaves of
    4, 7 or 12 cubes, each one colour, held one cube off the rock on a stalk and set
    alternately left and right every 4 or 5 cubes along the stems, tips hanging away from
    the stem (never upward). No leaf touches another, so rock shows round each."""
    cv = Canvas(sc, 8)
    run = draw_runners(cv, thick=True)
    spots = {}
    taken = set()
    for f in sc.covered:
        pk, u0, v0 = f.plane(8)
        node, paths = run[f.id]
        paths = list(paths)
        for t in range(1 + (0 if f.child_sides else 1)):
            hs = h32(f.id, 32, t)
            target = ([1, 6][hs & 1] + (hs >> 2) % 2 - (hs & 1), [1, 6][hs >> 1 & 1] + (hs >> 3) % 2 - (hs >> 1 & 1))
            tw = line4(node, target)
            for i, j in tw[1:]:
                cv.put(f, i, j, 0, C["runner"], over=False)
            paths.append(tw)
        spots[f.id] = [c for p in paths for c in p]
        for pi, p in enumerate(paths):
            gap = 4 + h32(f.id, pi, 33) % 2
            for n in range(1 + h32(f.id, pi, 34) % 3, len(p), gap):
                i, j = p[n]
                q = p[n + 1] if n + 1 < len(p) else p[n - 1]
                di, dj = abs(q[0] - i), abs(q[1] - j)
                hs = h32(f.id, pi, n, 35)
                side = 1 if (n // gap + hs) % 2 else -1
                away = (dj * side, di * side)
                if f.side_face and away[1] > 0:
                    away = (0, -1)
                across = (abs(away[1]), abs(away[0]))
                reach = 1 + (hs >> 3) % 2
                ai, aj = i + away[0] * (reach + 1), j + away[1] * (reach + 1)
                L = lsm(f, (ai + 0.5) / 8, (aj + 0.5) / 8)
                stalk = [(i + away[0] * m, j + away[1] * m) for m in range(1, reach + 2)]
                if dormant:
                    if hs % 5 < 3:
                        for c in stalk[:-1]:
                            cv.put(f, *c, 0, C["runner"], over=False)
                    continue
                if f.L <= 0 or h01(f.id, pi, n, 36) >= min(1.0, 0.10 + 1.0 * L):
                    continue
                shape = IVY[0] if L < 0.3 else IVY[1 + (hs >> 5) % 2] if L > 0.55 else IVY[(hs >> 5) % 2]
                cells = [(ai + a * across[0] + b * away[0], aj + a * across[1] + b * away[1]) for a, b in shape]
                world = [f.cell(8, c[0], c[1], 1) for c in cells]
                ring = {(w[0] + a, w[1] + b, w[2] + c) for w in world for a in (-1, 0, 1) for b in (-1, 0, 1) for c in (-1, 0, 1)}
                if ring & taken:
                    continue
                taken.update(world)
                for c in stalk:
                    cv.put(f, *c, 0, C["runner"], over=False)
                col = tone(pk, u0 + ai, v0 + aj, L, 7.0)
                if h01(f.id, pi, n, 37) < (0.30 if not f.child_sides else 0.04):
                    col = C["leaf_tip"]  # new growth: the vine's outermost faces
                for c in cells:
                    cv.put(f, *c, 1, col)
    for f in sc.covered:
        accent(cv, f, *spur_spot(f, 8, spots[f.id]))
    return cv


def build_billow(sc: Scene, dormant: bool) -> Canvas:
    """3 BILLOW MAT (quarter-voxel cubes). The leaf layer is a height field: at each
    quarter-voxel cell of a covered face, depth = leafiness there x a two-scale noise read
    in wall coordinates (humps about 1.3 and 0.6 faces across), 0 to 3 cubes. Where the
    cover's lower edge has air under it, and under overhangs, strands hang down."""
    cv = Canvas(sc, 4)
    draw_runners(cv, burl=dormant)
    for f in sc.covered:
        pk, u0, v0 = f.plane(4)
        if f.L > 0:
            def depth_at(i, j):
                u, v = u0 + i, v0 + j
                L = lsm(f, (i + 0.5) / 4, (j + 0.5) / 4)
                n = 0.62 * vnoise(pk, u, v, 5.3) + 0.38 * vnoise(pk + 1, u, v, 2.3)
                d = L * (0.45 + 4.0 * n) + (h01(pk, u, v, 7) - 0.5) * 0.6 * L
                return int(min(3, max(0, round(d)))), L
            for i in range(-1, 5):
                for j in range(-1, 5):
                    inside = 0 <= i < 4 and 0 <= j < 4
                    if not inside:  # one cell of ragged spill, only past the cover's edge
                        if not (0 <= i < 4 or 0 <= j < 4):
                            continue
                        g = f.nb[LEFT if i < 0 else RIGHT if i > 3 else DOWN if j < 0 else UP]
                        if g is not None and g.covered:
                            continue
                    u, v = u0 + i, v0 + j
                    depth, L = depth_at(i, j)
                    if not inside:
                        depth = min(1, depth) if h01(pk, u, v, 8) < 0.5 else 0
                    crest = depth == 3 or (depth == 2 and all(
                        depth_at(i + a, j + b)[0] < 2 for a, b in ((1, 0), (-1, 0), (0, 1), (0, -1))))
                    body = tone(pk, u, v, L + (0.25 if depth >= 2 else -0.25), 2.6)
                    for k in range(depth):
                        tip = k == depth - 1 and crest and h01(pk, u, v, 9) < 0.16
                        cv.put(f, i, j, k, C["leaf_tip"] if tip else body)
        hanging(cv, f, dormant, p_edge=0.55, p_under=0.3, longest=7)
        accent(cv, f, *spur_spot(f, 4))
    return cv


def hanging(cv: Canvas, f: Face, dormant, p_edge, p_under, longest, leaflets=False, cols=None):
    s = cv.fc
    starts, lens = [], []
    scale = 0.55 if dormant else 0.3 + 0.7 * f.L

    def length(*key):
        return 1 + int(h01(*key) ** 1.5 * longest * scale)

    if open_below(cv, f):
        for i in (cols if cols is not None else range(s)):
            if cols is not None or h01(f.id, i, 51) < p_edge:
                starts.append((i, -1, h32(f.id, i, 52) % 2))
                lens.append(length(f.id, i, 53))
    if f.d == "DN":
        for i in range(s):
            for j in range(s):
                if h01(f.id, i, j, 54) < p_under:
                    starts.append((i, j, 0))
                    lens.append(length(f.id, i, j, 55) + 1)
    strands(cv, f, starts, lens, dormant, leaflets)


def build_curtain(sc: Scene, dormant: bool) -> Canvas:
    """4 CURTAIN. No branching runners: cords run straight down every covered face, 3 to 7
    cubes apart (never the same spacing twice running), each jogging sideways every 11
    cubes or so, strung with leaves like beads: a leaf 3 cubes wide and 3 tall (its last
    row 1 or 2 wide, so it points down), then one or two cubes of bare cord, each cord at
    its own hashed phase. Cords hang free below the cover's lower edge and from the
    underside of overhangs."""
    cv = Canvas(sc, 8)
    for f in sc.covered:
        cords = []
        if f.side_face:
            pk, u0, v0 = f.plane(8)
            pos = lambda g, v: 5 * g + h32(pk, g, (v + h32(pk, g, 3) % 11) // 11, 4) % 3
            ragged = 0 if (f.nb[UP] is not None and f.nb[UP].covered and f.nb[UP].d == f.d) else 1
            for g in range(u0 // 5 - 1, (u0 + 8) // 5 + 1):
                ph = h32(pk, g, 5)
                period = 4 + h32(pk, g, 8) % 2
                for j in range(8 - ragged * (ph % 4)):
                    v = v0 + j
                    i = pos(g, v) - u0
                    if not 0 <= i < 8:
                        continue
                    cv.put(f, i, j, 0, C["runner_old"] if (v + ph) % 5 else C["runner"], over=False)
                    cords.append((i, j))
                    prev = pos(g, v - 1) - u0
                    for m in range(min(i, prev) + 1, max(i, prev)):
                        cv.put(f, m, j, 0, C["runner_old"], over=False)
                    bead, row = divmod(v + ph % 64, period)  # row 2 is the leaf's top row
                    hs = h32(pk, g, bead, 6)
                    if row > 2:
                        continue
                    if dormant:
                        if row == 1 and hs % 3 == 0:
                            cv.put(f, i + (1 if hs & 8 else -1), j, 0, C["runner"], over=False)
                        continue
                    vb = bead * period - ph % 64 + 2 - v0  # the leaf's top row, local
                    L = lsm(f, (i + 0.5) / 8, (vb + 0.5) / 8)
                    if f.L <= 0 or h01(pk, g, bead, 7) >= min(1.0, 0.06 + 1.1 * L):
                        continue
                    col = tone(pk, u0 + i, v0 + vb, L, 8.0)
                    small = L < 0.45 and hs & 16
                    if row == 0:  # the point
                        span = (0,) if small or hs & 2 else (0, 1) if hs & 4 else (-1, 0)
                        if h01(pk, g, bead, 9) < 0.06 + 0.16 * L:
                            col = C["leaf_tip"]
                    elif small:
                        span = (0, 1) if hs & 1 else (-1, 0)
                    else:
                        span = (-1, 0, 1)
                    for a in span:
                        cv.put(f, i + a, j, 0, col)
                        cv.put(f, i + a, j, 1, col)
        low = sorted({i for i, j in cords if j == 0})
        hanging(cv, f, dormant, p_edge=1.0, p_under=0.1, longest=9, leaflets=True, cols=low)
        accent(cv, f, *spur_spot(f, 8, cords))
    return cv


def build_plain(sc: Scene, dormant: bool) -> np.ndarray:
    """Today's choice A: the whole air voxel in front of a covered face, in `colours::vine`'s
    colour for its density or its accent, the accent's glint as a stripe down its middle."""
    occ = np.zeros((NX * F, NY * F, NZ * F), np.uint8)
    for f in sc.covered:
        body = C["leaf"] if f.L >= 0.66 else C["leaf_dark"] if f.L >= 0.2 else C["runner_old"]
        glint = None
        if f.spur == "flower":
            body, glint = C["bell"], C["leaf_tip"]
        elif f.spur == "fruit":
            body, glint = C["bead"], C["leaf_tip"]
        elif f.spur == "bud":
            body, glint = C["runner"], C["bell"]
        for i in range(8):
            for j in range(8):
                for k in range(8):
                    c = f.cell(8, i, j, k)
                    if sc.air(c, 8) and occ[c] == 0:
                        occ[c] = glint if glint is not None and i in (3, 4) and f.side_face else body
    return occ


CANDIDATES = [
    ("shingle", "1  SHINGLE MAT", "1/8-voxel cubes", build_shingle),
    ("tracery", "2  RUNNER AND LEAVES", "1/8-voxel cubes", build_tracery),
    ("billow", "3  BILLOW MAT", "1/4-voxel cubes", build_billow),
    ("curtain", "4  CURTAIN", "1/8-voxel cubes", build_curtain),
]

# ------------------------------------------------------------------ the level chain


def chain(cv: Canvas):
    """The fine models' level chain (fine.rs): each level's cover is the mean of its eight
    children's, its colour the one covering most (the lowest index on a tie), and it draws
    the voxels the ball rule sets: those with a finest cube's middle within half their edge
    of their own middle. Returns [(cube size in finest-of-8 cells, colour grid)] from the
    candidate's finest level to the world voxel."""
    fc = cv.fc
    dims = (NX * fc, NY * fc, NZ * fc)
    colour = np.zeros(dims, np.uint8)
    for c, col in cv.cells.items():
        colour[c] = col
    cover = (colour > 0).astype(np.float32)
    pts = np.argwhere(colour > 0)
    levels, level = [], 0
    while True:
        s = 1 << level
        mask = np.zeros(colour.shape, bool)
        q = pts // s
        d2 = (((pts + 0.5) - (q + 0.5) * s) ** 2).sum(axis=1)
        keep = q[d2 <= s * s / 4]
        mask[keep[:, 0], keep[:, 1], keep[:, 2]] = True
        levels.append((F // fc * s, np.where(mask, colour, 0).astype(np.uint8)))
        if fc // s == 1:
            return levels
        x, y, z = (d // 2 for d in colour.shape)
        blocks = lambda a: a.reshape(x, 2, y, 2, z, 2).transpose(0, 2, 4, 1, 3, 5).reshape(x, y, z, 8)
        cb, kb = blocks(cover), blocks(colour)
        weight = np.stack([(cb * (kb == p)).sum(axis=3) for p in range(len(PAL))], axis=3)
        weight[..., 0] = -1
        colour = np.where(cb.sum(axis=3) > 0, weight.argmax(axis=3), 0).astype(np.uint8)
        cover = cb.mean(axis=3)
        level += 1


def counts(grid: np.ndarray):
    """(cubes, drawn faces): a face is drawn where the neighbour is not a cube of the vine."""
    m = np.pad(grid > 0, 1)
    core = m[1:-1, 1:-1, 1:-1]
    faces = 0
    for ax in range(3):
        for sh in (1, -1):
            faces += int((core & ~np.roll(m, sh, axis=ax)[1:-1, 1:-1, 1:-1]).sum())
    return int(core.sum()), faces


# ------------------------------------------------------------------ pictures

EX, EY, EZ = (16, 3), (0, -16), (-8, 6)  # screen step of one finest cell along x, y, z
SS = 2  # drawn at twice the size, then averaged down


def rock_grid():
    occ = np.zeros((NX * F, NY * F, NZ * F), np.uint8)
    sc_rock = np.zeros((NX, NY, NZ), np.uint8)
    for x in range(NX):
        for y in range(NY):
            for z in range(NZ):
                if y == 0:
                    sc_rock[x, y, z] = C["floor"]
                elif y <= 8 and z <= front_of(x, y):
                    sc_rock[x, y, z] = C["rock0"] + h32(x, y, z, 99) % 3
    occ[:] = np.kron(sc_rock, np.ones((F, F, F), np.uint8))
    return occ


def stamp(a, b):
    xs = range(min(0, a[0], b[0], a[0] + b[0]), max(0, a[0], b[0], a[0] + b[0]))
    ys = range(min(0, a[1], b[1], a[1] + b[1]), max(0, a[1], b[1], a[1] + b[1]))
    det = a[0] * b[1] - a[1] * b[0]
    out = []
    for py in ys:
        for px in xs:
            cx, cy = px + 0.5, py + 0.5
            s, t = (cx * b[1] - cy * b[0]) / det, (a[0] * cy - a[1] * cx) / det
            if 0 <= s < 1 and 0 <= t < 1:
                out.append((px, py))
    return np.array(out)


STAMPS = {"front": stamp(EX, EY), "side": stamp(EZ, EY), "top": stamp(EX, EZ)}


def tones():
    out = {}
    for name, k in TONE.items():
        t = np.zeros((len(PAL), 3), np.uint8)
        for i, (_, rgb) in enumerate(PAL):
            c = ((rgb >> 16) & 255, (rgb >> 8) & 255, rgb & 255)
            t[i] = [round(c[a] + (INK[a] - c[a]) * k) for a in range(3)]
        out[name] = t
    return out


TONES = tones()


def render(occ: np.ndarray) -> Image.Image:
    """Orthographic, from the front right and above: every cell's front (+z), side (+x)
    and top (+y) face that has no cell before it, painted back to front."""
    X, Y, Z = occ.shape
    W, H = X * EX[0] - Z * EZ[0], Y * -EY[1] + X * EX[1] + Z * EZ[1]
    ox, oy = -Z * EZ[0], Y * -EY[1]
    img = np.empty((H, W, 3), np.uint8)
    img[:] = BG
    flat = img.reshape(-1, 3)
    full = occ > 0
    jobs = []
    for name, ax in (("front", 2), ("side", 0), ("top", 1)):
        ahead = np.zeros_like(full)
        sl_a = [slice(None)] * 3
        sl_b = [slice(None)] * 3
        sl_a[ax], sl_b[ax] = slice(0, -1), slice(1, None)
        ahead[tuple(sl_a)] = full[tuple(sl_b)]
        p = np.argwhere(full & ~ahead)
        o = p.copy()
        o[:, ax] += 1
        px = ox + o[:, 0] * EX[0] + o[:, 2] * EZ[0]
        py = oy + o[:, 0] * EX[1] + o[:, 1] * EY[1] + o[:, 2] * EZ[1]
        jobs.append((name, p.sum(axis=1), px, py, occ[p[:, 0], p[:, 1], p[:, 2]]))
    for key in range(X + Y + Z):
        for name, keys, px, py, col in jobs:
            sel = np.nonzero(keys == key)[0]
            if not len(sel):
                continue
            st = STAMPS[name]
            ix = (py[sel, None] + st[None, :, 1]) * W + px[sel, None] + st[None, :, 0]
            flat[ix.ravel()] = np.repeat(TONES[name][col[sel]], len(st), axis=0)
    return Image.fromarray(img)


def picture(rock, grid, size):
    occ = rock.copy()
    if grid is not None:
        up = np.kron(grid, np.ones((size,) * 3, np.uint8)) if size > 1 else grid
        occ = np.where(up > 0, up, occ)
    return render(occ)


# ------------------------------------------------------------------ models (.glb)

QUADS = {
    (1, 0, 0): [(1, 0, 0), (1, 1, 0), (1, 1, 1), (1, 0, 1)],
    (-1, 0, 0): [(0, 0, 0), (0, 0, 1), (0, 1, 1), (0, 1, 0)],
    (0, 1, 0): [(0, 1, 0), (0, 1, 1), (1, 1, 1), (1, 1, 0)],
    (0, -1, 0): [(0, 0, 0), (1, 0, 0), (1, 0, 1), (0, 0, 1)],
    (0, 0, 1): [(0, 0, 1), (1, 0, 1), (1, 1, 1), (0, 1, 1)],
    (0, 0, -1): [(0, 0, 0), (0, 1, 0), (1, 1, 0), (1, 0, 0)],
}


def mesh_parts(grid: np.ndarray, cell_m: float, solid: np.ndarray | None = None):
    """Per palette colour: (positions, normals, indices) of the open faces of a cube grid.
    `solid` (same shape) also hides faces, without being drawn: the rock behind a vine."""
    full = np.pad(grid > 0, 1)
    if solid is not None:
        full |= np.pad(solid, 1)
    parts = {}
    for n, corners in QUADS.items():
        ahead = np.roll(full, tuple(-c for c in n), axis=(0, 1, 2))[1:-1, 1:-1, 1:-1]
        p = np.argwhere((grid > 0) & ~ahead)
        cols = grid[p[:, 0], p[:, 1], p[:, 2]]
        for col in np.unique(cols):
            q = p[cols == col]
            pos = (q[:, None, :] + np.array(corners)[None, :, :]).reshape(-1, 3) * cell_m
            nor = np.tile(np.array(n, np.float32), (len(pos), 1))
            parts.setdefault(int(col), []).append((pos.astype(np.float32), nor))
    out = {}
    for col, chunks in parts.items():
        pos = np.concatenate([c[0] for c in chunks])
        nor = np.concatenate([c[1] for c in chunks])
        quad = np.arange(0, len(pos), 4, dtype=np.uint32)[:, None]
        idx = (quad + np.array([0, 1, 2, 0, 2, 3], np.uint32)[None, :]).ravel()
        out[col] = (pos, nor, idx)
    return out


def write_glb(path, objects):
    """objects: [(name, {palette index: (positions, normals, indices)})]. One flat material
    per palette colour (base colour only, fully rough), so Blender's own light shades it."""
    blob = bytearray()
    views, accessors, meshes, nodes, materials, mat_of = [], [], [], [], [], {}

    def add(arr, target, kind, ctype, minmax=False):
        while len(blob) % 4:
            blob.append(0)
        views.append(dict(buffer=0, byteOffset=len(blob), byteLength=arr.nbytes, target=target))
        blob.extend(arr.tobytes())
        acc = dict(bufferView=len(views) - 1, componentType=ctype, count=len(arr), type=kind)
        if minmax:
            acc["min"], acc["max"] = arr.min(axis=0).tolist(), arr.max(axis=0).tolist()
        accessors.append(acc)
        return len(accessors) - 1

    lin = lambda c: (c / 255) ** 2.2
    for name, parts in objects:
        prims = []
        for col, (pos, nor, idx) in sorted(parts.items()):
            if col not in mat_of:
                rgb = PAL[col][1]
                mat_of[col] = len(materials)
                materials.append(dict(name=PAL[col][0], pbrMetallicRoughness=dict(
                    baseColorFactor=[lin(rgb >> 16 & 255), lin(rgb >> 8 & 255), lin(rgb & 255), 1.0],
                    metallicFactor=0.0, roughnessFactor=1.0)))
            prims.append(dict(attributes=dict(POSITION=add(pos, 34962, "VEC3", 5126, True),
                                              NORMAL=add(nor, 34962, "VEC3", 5126)),
                              indices=add(idx, 34963, "SCALAR", 5125), material=mat_of[col]))
        meshes.append(dict(name=name, primitives=prims))
        nodes.append(dict(name=name, mesh=len(meshes) - 1))
    doc = dict(asset=dict(version="2.0", generator="vine_fine_mock.py"), scene=0,
               scenes=[dict(nodes=list(range(len(nodes))))], nodes=nodes, meshes=meshes,
               materials=materials, accessors=accessors, bufferViews=views,
               buffers=[dict(byteLength=len(blob))])
    js = json.dumps(doc).encode()
    js += b" " * (-len(js) % 4)
    blob += b"\0" * (-len(blob) % 4)
    with open(path, "wb") as fh:
        fh.write(struct.pack("<III", 0x46546C67, 2, 28 + len(js) + len(blob)))
        fh.write(struct.pack("<II", len(js), 0x4E4F534A) + js)
        fh.write(struct.pack("<II", len(blob), 0x004E4942) + bytes(blob))


def rock_parts():
    g = np.zeros((NX, NY, NZ), np.uint8)
    for x in range(NX):
        for y in range(NY):
            for z in range(NZ):
                if y == 0:
                    g[x, y, z] = C["floor"]
                elif y <= 8 and z <= front_of(x, y):
                    g[x, y, z] = C["rock0"] + h32(x, y, z, 99) % 3
    return mesh_parts(g, VOXEL_M)


# ------------------------------------------------------------------ the sheet

FONT = "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf"
INKC = (0xE6, 0xDD, 0xF8)
DIM = (0x9A, 0x8F, 0xC0)


def font(size):
    try:
        return ImageFont.truetype(FONT, size)
    except OSError:
        return ImageFont.load_default()


def shrink(im: Image.Image, k: int) -> Image.Image:
    return im.reduce(k) if k > 1 else im


def main():
    out = pathlib.Path(sys.argv[1])
    (out / "panels").mkdir(parents=True, exist_ok=True)
    sc = Scene()
    rock = rock_grid()
    solid = rock > 0
    stats = {"covered_faces": len(sc.covered),
             "mean_leafiness": round(sum(f.L for f in sc.covered) / len(sc.covered), 3),
             "spurs": {p: sum(f.spur == p for f in sc.covered) for p in ("flower", "fruit", "bud")},
             "candidates": {}}

    columns = []  # (title, sub, {panel name: full-size image})
    sc.state()
    grid = build_plain(sc, False)
    plain = {"leafy": picture(rock, grid, 1)}
    sc.state(dormant=True)
    plain["dormant"] = picture(rock, build_plain(sc, True), 1)
    sc.state()
    write_glb(out / "vine-plain-cells.glb", [("rock", rock_parts()), ("vine", mesh_parts(grid, VOXEL_M / F, solid))])
    columns.append(("TODAY (A)  PLAIN CELLS", "one world-voxel cube per covered face",
                    {8: plain["leafy"], 4: plain["leafy"], 2: plain["leafy"], 1: plain["leafy"],
                     "dormant": plain["dormant"]}, 8))

    for key, title, sub, build in CANDIDATES:
        per = {}
        sc.state()
        cv = build(sc, False)
        levels = chain(cv)
        panels = {}
        for size, g in levels:
            panels[F // size] = picture(rock, g, size)
        finest = levels[0][0]
        per["wall"] = [dict(cube=f"1/{F // s}", **dict(zip(("cubes", "faces"), counts(g)))) for s, g in levels]
        write_glb(out / f"vine-{key}.glb",
                  [("rock", rock_parts()), ("vine", mesh_parts(levels[0][1], VOXEL_M / cv.fc,
                                                            solid[::finest, ::finest, ::finest]))])
        sc.state(dormant=True)
        dl = chain(build(sc, True))
        panels["dormant"] = picture(rock, dl[0][1], dl[0][0])
        per["dormant"] = [dict(cube=f"1/{F // s}", **dict(zip(("cubes", "faces"), counts(g)))) for s, g in dl]
        sc.state(full=True)
        fl = chain(build(sc, False))
        per["full"] = [dict(cube=f"1/{F // s}", **dict(zip(("cubes", "faces"), counts(g)))) for s, g in fl]
        sc.state()
        n = len(sc.covered)
        for rows in per.values():
            for r in rows:
                r["cubes_per_face"] = round(r["cubes"] / n, 1)
                r["faces_per_face"] = round(r["faces"] / n, 1)
        stats["candidates"][key] = per
        columns.append((title, sub, panels, F // finest))
        print(key, json.dumps(per["wall"]), flush=True)

    (out / "vine-counts.json").write_text(json.dumps(stats, indent=1))

    # ---- lay the sheet out
    pw, ph = plain["leafy"].size[0] // SS, plain["leafy"].size[1] // SS
    gut, head, cap = 20, 150, 70
    hw, hh = (pw - gut) // 2, ph // 2
    rows = [("CLOSE: the finest level", ph), ("MID: the 1/4-voxel level", hh),
            ("FAR: the 1/2-voxel level, then the world voxel", hh),
            ("DORMANT: leafless in drought (finest level)", ph),
            ("AS THE GAME PICKS A LEVEL: every cube about 2 px on a 1080p screen (levels left to right, then dormant)",
             ph // 4 + 44)]
    W = gut + len(columns) * (pw + gut)
    H = head + sum(cap + h + gut for _, h in rows)
    sheet = Image.new("RGB", (W, H), BG)
    dr = ImageDraw.Draw(sheet)
    dr.rectangle([0, 0, W, head], fill=(0x1A, 0x14, 0x2E))
    f_big, f_sub, f_row, f_cap = font(54), font(30), font(44), font(22)

    def label(x, y, text, f=f_cap, fill=INKC):
        box = dr.textbbox((x, y), text, font=f)
        dr.rectangle([box[0] - 6, box[1] - 4, box[2] + 6, box[3] + 4], fill=(0x0C, 0x08, 0x18))
        dr.text((x, y), text, font=f, fill=fill)

    for ci, (title, sub, panels, finest) in enumerate(columns):
        x0 = gut + ci * (pw + gut)
        dr.text((x0 + pw // 2, 52), title, font=f_big, fill=INKC, anchor="mm")
        dr.text((x0 + pw // 2, 112), sub, font=f_sub, fill=DIM, anchor="mm")
        y = head
        full = {k: shrink(v, SS) for k, v in panels.items()}
        for k, v in full.items():
            v.save(out / "panels" / f"{ci}-{k}.png")

        def level(denominator):
            return panels[min(denominator, finest)]

        for ri, (rtitle, rh) in enumerate(rows):
            if ci == 0:
                dr.text((gut, y + cap // 2), rtitle, font=f_row, fill=INKC, anchor="lm")
            y += cap
            if ri == 0:
                sheet.paste(full[finest], (x0, y))
                label(x0 + 10, y + 10, f"cubes of 1/{finest} voxel" if ci else "one cube = one voxel")
            elif ri == 1:
                sheet.paste(shrink(level(4), SS * 2), (x0, y))
                label(x0 + 10, y + 10, "at its distance" if ci else "the same cells at every level")
                big = shrink(level(4), SS)
                cx, cy = int(pw * 0.30), int(ph * 0.16)
                sheet.paste(big.crop((cx, cy, cx + hw, cy + hh)), (x0 + hw + gut, y))
                label(x0 + hw + gut + 10, y + 10, "the same level, seen close")
            elif ri == 2:
                sheet.paste(shrink(level(2), SS * 2), (x0, y))
                label(x0 + 10, y + 10, "1/2 voxel, drawn 2x its distance")
                sheet.paste(shrink(level(1), SS * 2), (x0 + hw + gut, y))
                label(x0 + hw + gut + 10, y + 10, "world voxel, drawn 4x its distance")
            elif ri == 3:
                sheet.paste(full["dormant"], (x0, y))
            else:
                x = x0
                for d, k in ((8, 4), (4, 8), (2, 16), (1, 32)):
                    im = shrink(level(d), SS * k)
                    sheet.paste(im, (x, y + (rh - im.size[1])))
                    dr.text((x + im.size[0] // 2, y + 12), f"1/{d}" if d > 1 else "1", font=f_cap, fill=DIM, anchor="mm")
                    x += im.size[0] + 22
                im = shrink(panels["dormant"], SS * 4)
                sheet.paste(im, (x0 + pw - im.size[0], y + (rh - im.size[1])))
                dr.text((x0 + pw - im.size[0] // 2, y + 12), "dormant", font=f_cap, fill=DIM, anchor="mm")
            y += rh + gut
    sheet.save(out / "vine-candidates-sheet.png")
    print("sheet", sheet.size)


if __name__ == "__main__":
    main()
