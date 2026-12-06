#!/usr/bin/env python3
"""BIRD-MODEL `bellwing`: the game's approved bellwing as a high-detail voxel model at its
corrected size, in two poses, with its .glb files and sheets.

    python3 build_bellwing.py            # models, .glb, both sheets, stats.json
    python3 build_bellwing.py --no-sheets

Plain Python (numpy, Pillow): every part is a simple solid painted into a voxel grid, so a
later round changes a number below and rebuilds. Nothing here opens a window or uses a GPU.

The look is art/gen/artbook/bellwing.png and dossier D14: a hanging plum bell, magenta open
rim and underside, four lilac vanes with cyan leading edges on mauve roots, a fine round
peach siphon ending in a three-dimensional corkscrew. Proportions are measured off that
picture (10.15 picture pixels a model voxel at the built size) unless a line says otherwise.

The voxel is 125 mm / 64 = 1.953125 mm. Axes: x forward (the picture looks at the animal
from +x), y up, z to the animal's right. Part numbers are model voxels in the bell's own
frame: its axis is x = z = 0 and its rim plane y = 0.
"""
from __future__ import annotations

import json
import math
import os
import sys

import numpy as np
from PIL import Image, ImageDraw, ImageFont

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import voxkit as K  # noqa: E402

LABEL = "bellwing"
REPO = "/home/wrysk/wryskware/cubarium"
PICTURE = os.path.join(REPO, "art/gen/artbook/bellwing.png")
PER_WORLD = 64
WORLD_MM = 125.0
VOXEL_MM = WORLD_MM / PER_WORLD
GROUND = (14, 11, 44)  # dark indigo

# ---------------------------------------------------------------- colours (sRGB)
# species-colours-2026-09-24.md, the bellwing row (original colours); the ones marked
# "picture" are eyedropped from the approved picture because the table has no entry.
BELL_CROWN, BELL_MOUTH = "#2E0D3E", "#5E1764"
BELL_BLUSH = "#8F1081"      # picture: the flare turning from plum to the magenta lip
BELL_GROOVE = "#1F062A"     # picture: the dark fold lines down the bell
BELL_DOT = "#AC2CAB"        # picture: the pale spots along the folds
MAGENTA_LO, MAGENTA_HI = "#C0099E", "#E20CAF"
UNDER_RIB = "#7E0668"       # picture: the dark ribs inside the mouth
VANE_LO, VANE_HI = "#A580F2", "#C19BFC"
VANE_VEIN = "#8E78E0"       # picture: the fine veins
EDGE_LO, EDGE_HI = "#5ABCEF", "#95E7FC"
ROOT = "#9C547D"
# the tendril's table colours are #EEB4A7 -> #F1C4B9, "not yet shifted yellower"; the owner
# asked for a little more yellow, so these are the same peach turned about 8 degrees of hue toward yellow
SIPHON_LO, SIPHON_HI = "#EEBAA2", "#F1C9B5"
# the flower is a prop for the pictures only (bloomcrown colours), never exported
FL_STEM, FL_VANE, FL_VANE_LO, FL_POD, FL_TIP = "#5C1EAF", "#FD48D1", "#8B0251", "#FED9F2", "#FEAC42"


def mix(a, b, t):
    c = K.srgb_u8(a) * (1 - t) + K.srgb_u8(b) * t
    return "#%02X%02X%02X" % tuple(int(round(v)) for v in c)


# (feature name, colour, glows). A cell's material is its 1-based index here. Nothing glows
# in the .glb: the leading edges wear the game's `a_glow` slot colours as plain pigment.
PALETTE = [
    ("bell-1-crown", BELL_CROWN, False), ("bell-2", mix(BELL_CROWN, BELL_MOUTH, 1 / 3), False),
    ("bell-3", mix(BELL_CROWN, BELL_MOUTH, 2 / 3), False), ("bell-4-mouth", BELL_MOUTH, False),
    ("bell-blush", BELL_BLUSH, False), ("bell-groove", BELL_GROOVE, False), ("bell-dot", BELL_DOT, False),
    ("rim-lip", MAGENTA_HI, False), ("underside-deep", MAGENTA_LO, False), ("underside-near-rim", MAGENTA_HI, False),
    ("underside-rib", UNDER_RIB, False),
    ("vane-inner", VANE_LO, False), ("vane-outer", VANE_HI, False), ("vane-vein", VANE_VEIN, False),
    ("leading-edge-inner", EDGE_LO, False), ("leading-edge-outer", EDGE_HI, False),
    ("wing-root", ROOT, False),
    ("siphon-stalk", SIPHON_HI, False), ("siphon-corkscrew", SIPHON_LO, False),
    ("flower-stem", FL_STEM, False), ("flower-vane", FL_VANE, False), ("flower-vane-base", FL_VANE_LO, False),
    ("flower-pod", FL_POD, False), ("flower-tip", FL_TIP, False),
]
M = {name: i + 1 for i, (name, _, _) in enumerate(PALETTE)}
PROP = [M[n] for n in M if n.startswith("flower-")]
GROUPS = {"bell (outside)": ("bell-", "rim-lip"), "underside": ("underside-",), "vanes": ("vane-",),
          "leading edges": ("leading-edge-",), "wing roots": ("wing-root",), "siphon": ("siphon-",)}

# ---------------------------------------------------------------- the animal's numbers
BELL = dict(
    height=54.0,      # crown to rim plane: 10.5 cm (picture: 1.04 of the rim's width)
    rim_r=25.0,       # mean rim radius: 9.8 cm across (the folds take it to 10.4 at the ridges)
    # the outline, crown (0) to rim (1): (share of the height, share of the rim radius)
    profile=((0.0, 0.08), (0.02, 0.21), (0.05, 0.32), (0.10, 0.41), (0.19, 0.47), (0.38, 0.53), (0.48, 0.56),
             (0.57, 0.60), (0.67, 0.63), (0.76, 0.71), (0.85, 0.85), (0.90, 0.935), (0.94, 0.985), (1.0, 1.0)),
    wall=2.0,         # the membrane's thickness, measured across the bell: 3.9 mm
    ceiling=0.40,     # the hollow starts this share of the way down; above it the bell is solid body
    ceiling_span=0.25,
    folds=8,          # pleats round the bell; a ridge at the front, one over each wing root
    fold_mid=0.9, fold_rim=1.6,  # how far a ridge stands out at mid height and at the rim
    lip_wave=1.5,     # the rim's scallops: ridges hang this far below the rim plane, grooves end above
    blush_from=0.86, lip_from=0.94, dot_step=5,
)
ROOTS = dict(at=0.14, out=0.7, knobs=(((0.0, 0.0, 0.0), 3.6), ((1.5, 2.5, 1.5), 2.4), ((-1.5, -2.8, 1.0), 2.6)),
             stalk_r=(2.3, 1.1), stalk_share=0.14)
VANE = dict(
    upper_len=54.0, lower_len=37.0,   # 10.5 and 7.2 cm (picture means 49 and 34, scaled to the span target)
    width=0.17, trail=0.55,           # half-chord ahead and behind the vane's axis, shares of its length
    x_off=3.0,                        # the upper pair sits ahead of the lower (the game's builder)
    edge=2.2, edge_r=1.2,             # the cyan leading edge: width along the chord, half thickness
    vein_step=9.0,
)
SIPHON = dict(
    below_rim=41.0,   # 8.0 cm, the parent's target (the picture's own proportion gives 30 voxels, 5.8 cm)
    radius=1.0,       # 3.9 mm thick: two voxels
    offset=5.5, coil_r=3.9, coil_r_end=0.4, coil_taper_from=0.55, turns=3.25, coil_start_deg=60.0,
    coil_from=12.8,   # the corkscrew starts this far below the rim in the picture's 30.4-voxel siphon
)
FLOWER = dict(pod=(8.0, 12.0, 8.0), blades=9, stem=12.0, sip_depth=2.0)

POSES = {
    # vane angles above level (upper pair, lower pair), their sweep back and their pitch (the
    # leading edge tipped forward); the bell's tip forward; the siphon's swing forward at its
    # mouth, at the corkscrew's top and at its middle
    "hovering": dict(upper_deg=33.0, lower_deg=-32.0, sweep_deg=0.0, pitch_deg=25.0, tip_deg=0.0, swing=(0.0, 0.0, 0.0)),
    "sipping": dict(upper_deg=-23.0, lower_deg=-56.0, sweep_deg=20.0, pitch_deg=25.0, tip_deg=10.0, swing=(14.0, 16.0, 8.0)),
}


# ---------------------------------------------------------------- frames


class Frame:
    """The bell's frame in the world: turned `tip_deg` forward (its crown ahead) about `pivot`."""

    def __init__(self, tip_deg, pivot):
        a = math.radians(tip_deg)
        self.R = np.array([[math.cos(a), math.sin(a), 0.0], [-math.sin(a), math.cos(a), 0.0], [0.0, 0.0, 1.0]])
        self.pivot = np.array(pivot, dtype=np.float64)

    def local(self, P):
        return (P - self.pivot.astype(np.float32)) @ self.R.astype(np.float32) + self.pivot.astype(np.float32)

    def world(self, p):
        return (np.asarray(p, dtype=np.float64) - self.pivot) @ self.R.T + self.pivot

    def box(self, lo, hi):
        lo, hi = np.asarray(lo, dtype=float), np.asarray(hi, dtype=float)
        c = np.array([[(lo, hi)[i][0], (lo, hi)[j][1], (lo, hi)[k][2]] for i in (0, 1) for j in (0, 1) for k in (0, 1)])
        w = self.world(c)
        return w.min(axis=0), w.max(axis=0)


def swing(points, joint, deg):
    """Points hanging from `joint` swung `deg` forward (a point below it moves toward +x)."""
    b = math.radians(deg)
    q = points - joint
    out = q.copy()
    out[:, 0] = q[:, 0] * math.cos(b) - q[:, 1] * math.sin(b)
    out[:, 1] = q[:, 0] * math.sin(b) + q[:, 1] * math.cos(b)
    return out + joint


# ---------------------------------------------------------------- parts


def bell_radius(t):
    p = np.array(BELL["profile"])
    return np.interp(t, p[:, 0], p[:, 1] * BELL["rim_r"])


def bell(g, fr):
    b = BELL
    H, n = b["height"], b["folds"]

    def fn(P):
        q = fr.local(P)
        x, y, z = q[..., 0], q[..., 1], q[..., 2]
        rad = np.sqrt(x * x + z * z)
        th = np.arctan2(z, x)
        t = 1.0 - y / H
        wave = np.cos(n * th)
        amp = b["fold_mid"] * np.clip((t - 0.08) / 0.4, 0.0, 1.0) + (b["fold_rim"] - b["fold_mid"]) * np.clip((t - 0.6) / 0.4, 0.0, 1.0) ** 2
        r_out = bell_radius(np.clip(t, 0.0, 1.0)) + amp * wave
        solid = (rad <= r_out) & (y <= H) & (y >= -b["lip_wave"] * wave)

        def hollow(tt, inset):
            r_in = bell_radius(np.clip(tt, 0.0, 1.0)) + amp * wave - b["wall"]
            return rad - inset < r_in * np.sqrt(np.clip((tt - b["ceiling"]) / b["ceiling_span"], 0.0, 1.0))

        cavity = hollow(t, 0.0)
        # the inner skin: one voxel in from the hollow, across the bell or up from it
        inner = ~cavity & (hollow(t, 1.0) | hollow(t + 1.0 / H, 0.0) | hollow(t + 0.8 / H, 0.8))
        step = np.clip(np.floor(t / b["blush_from"] * 4), 0, 3).astype(np.uint8)
        out = (M["bell-1-crown"] + step).astype(np.uint8)
        out = np.where(t > b["blush_from"], M["bell-blush"], out)
        skin = rad > r_out - 1.0
        arc = rad * math.pi / n
        to_ridge = np.abs(np.mod(th * n / math.pi + 1.0, 2.0) - 1.0) * arc
        to_groove = np.abs(np.mod(th * n / math.pi, 2.0) - 1.0) * arc
        out = np.where(skin & (to_groove < 0.55) & (t > 0.06) & (t < b["lip_from"]), M["bell-groove"], out)
        dot = skin & (to_ridge < 0.6) & (np.mod(np.floor(y), b["dot_step"]) == 2) & (t > 0.25) & (t < 0.92)
        out = np.where(dot, M["bell-dot"], out)
        out = np.where(inner, np.where(t > 0.8, M["underside-near-rim"], M["underside-deep"]), out)
        out = np.where(inner & (to_groove < 0.55) & (t < b["lip_from"]), M["underside-rib"], out)
        out = np.where(t > b["lip_from"], M["rim-lip"], out)
        return np.where(solid & ~cavity, out, 0)

    r = b["rim_r"] + b["fold_rim"] + 1
    g.paint(*fr.box((-r, -b["lip_wave"] - 1, -r), (r, H + 1, r)), fn)


def tube(g, fr, a, b, ra, rb, mat):
    """A tapered round limb a-b in the bell's frame."""
    a, b = np.array(a, dtype=float), np.array(b, dtype=float)

    def fn(P):
        dist, t = K.seg_dist(fr.local(P), a, b)
        return np.where(dist <= ra + (rb - ra) * t, mat, 0)

    r = max(ra, rb)
    g.paint(*fr.box(np.minimum(a, b) - r, np.maximum(a, b) + r), fn)


def root_centre(side):
    y = BELL["height"] * (1.0 - ROOTS["at"])
    return np.array([0.0, y, side * (float(bell_radius(ROOTS["at"])) + BELL["fold_mid"] * 0.15 + ROOTS["out"])])


def vane_frame(pose, side, upper):
    """The vane's base point and its span, chord (toward the leading edge) and face axes."""
    d = math.radians(pose["upper_deg"] if upper else pose["lower_deg"])
    sw, ph = math.radians(pose["sweep_deg"]), math.radians(pose["pitch_deg"])
    u = np.array([-math.cos(d) * math.sin(sw), math.sin(d), side * math.cos(d) * math.cos(sw)])
    up = np.array([0.0, 1.0, 0.0])
    c0 = K.unit(up - (up @ u) * u)
    n0 = -side * np.cross(u, c0)          # faces forward when the vane is not swept
    c = c0 * math.cos(ph) + n0 * math.sin(ph)
    n = n0 * math.cos(ph) - c0 * math.sin(ph)
    base = root_centre(side) + np.array([VANE["x_off"] * (1 if upper else -1), 2.0 if upper else -2.5, 1.5 * side])
    return base, u, c, n


def vanes(g, fr, pose):
    v = VANE
    for side in (1, -1):
        for upper in (True, False):
            A, u, c, n = vane_frame(pose, side, upper)
            L = v["upper_len"] if upper else v["lower_len"]
            w = v["width"] * L
            # the thinnest slab of cells that still joins face to face: 1 to 2 voxels through
            half = 0.5 * float(np.abs(fr.R @ n).sum())

            def fn(P, A=A, u=u, c=c, n=n, L=L, w=w, half=half):
                q = K.local(fr.local(P), A, np.stack([u, c, n]))
                s, qc, qn = q[..., 0], q[..., 1], q[..., 2]
                tau = s / L
                bulge = np.clip(np.sin(math.pi * np.clip(tau, 0.0, 1.0) ** 1.15), 0.0, 1.0)
                lead = w * bulge ** 0.8
                trail = -v["trail"] * w * bulge
                on = (tau >= 0.0) & (tau <= 1.0) & (qc <= lead) & (qc >= trail)
                out = np.where(tau < 0.4, M["vane-inner"], M["vane-outer"])
                mid = 0.15 * lead
                rib = (np.abs(qc - mid) < 0.55) & (tau < 0.92)
                branch = (np.mod(s - 1.1 * np.abs(qc - mid), v["vein_step"]) < 1.0) & (tau > 0.12) & (tau < 0.92)
                out = np.where(rib | branch, M["vane-vein"], out)
                edge = on & (qc > lead - v["edge"])
                out = np.where(edge, np.where(tau < 0.55, M["leading-edge-inner"], M["leading-edge-outer"]), out)
                thick = np.where(edge, max(half, v["edge_r"]), half)
                return np.where(on & (np.abs(qn) <= thick), out, 0)

            tip = A + L * u
            reach = w + 4
            g.paint(*fr.box(np.minimum(A, tip) - reach, np.maximum(A, tip) + reach), fn)
            tube(g, fr, root_centre(side), A + ROOTS["stalk_share"] * L * u, *ROOTS["stalk_r"], M["wing-root"])
        for (dx, dy, dz), r in ROOTS["knobs"]:
            k = root_centre(side) + np.array([dx, dy, dz * side])
            tube(g, fr, k, k + 1e-3, r, r, M["wing-root"])


def siphon_line(pose, fr):
    """The siphon's centre line in the world, every 0.35 voxels, and each point's part
    (0 the stalk, 1 the corkscrew's upper half, 2 its lower half)."""
    s = SIPHON
    f = s["below_rim"] / 30.4
    mouth = np.array([0.0, BELL["height"] * (1.0 - BELL["ceiling"]), 0.0])
    d0, d1 = s["coil_from"] * f, s["below_rim"] - 1.5
    th0 = math.radians(s["coil_start_deg"])

    def helix(tau):
        th = th0 + 2 * math.pi * s["turns"] * tau
        k = np.clip((tau - s["coil_taper_from"]) / (1.0 - s["coil_taper_from"]), 0.0, 1.0)
        rho = s["coil_r"] + (s["coil_r_end"] - s["coil_r"]) * k
        return np.stack([rho * np.sin(th), -(d0 + (d1 - d0) * tau), -(s["offset"] + rho * np.cos(th))], axis=-1)

    # the stalk: straight down out of the mouth, then the picture's sideways sweep to the coil
    ctrl = [(0, mouth[1] + 1.6, 0), (0, 22, 0), (0, 10, 0), (0, 2, -0.6), (0.3, -0.5 * f, -2.2), (0.8, -3.0 * f, -4.7),
            (1.5, -5.4 * f, -7.4), (2.3, -7.9 * f, -9.2), (3.0, -10.3 * f, -9.2)]
    ctrl = np.array(ctrl + [tuple(helix(np.array(0.0))), tuple(helix(np.array(0.03)))], dtype=float)
    stalk = []
    for i in range(len(ctrl) - 2):       # Catmull-Rom through the control points
        p0, p1, p2, p3 = ctrl[max(i - 1, 0)], ctrl[i], ctrl[i + 1], ctrl[i + 2]
        for k in np.linspace(0, 1, 40, endpoint=False):
            stalk.append(0.5 * ((2 * p1) + (-p0 + p2) * k + (2 * p0 - 5 * p1 + 4 * p2 - p3) * k * k + (-p0 + 3 * p1 - 3 * p2 + p3) * k ** 3))
    taus = np.linspace(0, 1, 1200)
    coil = helix(taus)
    pts = np.concatenate([np.array(stalk), coil, coil[-1:] + np.array([[0.0, -0.5, 0.0]])])
    part = np.concatenate([np.zeros(len(stalk), int), np.where(taus < 0.5, 1, 2), [2]])
    j1, j2 = coil[0], helix(np.array(0.5))
    a, b, c = pose["swing"]
    low = part == 2
    pts[low] = swing(pts[low], j2, c)
    j2 = swing(j2[None], j1, b)[0]
    pts[part >= 1] = swing(pts[part >= 1], j1, b)
    pts = swing(pts, mouth, a) + (fr.world(mouth) - mouth)   # the mouth rides the tipped bell
    keep, last = [0], pts[0]
    for i in range(1, len(pts)):
        if np.linalg.norm(pts[i] - last) >= 0.35 or i == len(pts) - 1:
            keep.append(i)
            last = pts[i]
    return pts[keep], part[keep]


def siphon(g, pose, fr):
    pts, part = siphon_line(pose, fr)
    r0 = SIPHON["radius"]
    for i, (p, k) in enumerate(zip(pts, part)):
        r = r0 if i < len(pts) - 12 else r0 - 0.15 * (i - (len(pts) - 12)) / 12

        def fn(P, p=p, r=r):
            return np.where(np.linalg.norm(P - p.astype(np.float32), axis=-1) <= r, M["siphon-stalk"] if k == 0 else M["siphon-corkscrew"], 0)

        g.paint(p - r, p + r, fn)
    return pts[-1]


def flower(g, tip):
    """A bloomcrown head under the siphon's tip: a pale pod with its orange tip, a ring of hot
    pink blades, a stub of stem. A prop for the pictures; not in the .glb, not to scale."""
    f = FLOWER
    rx, ry, rz = f["pod"]
    C = np.asarray(tip) - np.array([0.0, ry - f["sip_depth"], 0.0])

    def pod(P):
        q = (P - C.astype(np.float32)) / np.array([rx, ry, rz], dtype=np.float32)
        return np.where((q ** 2).sum(axis=-1) <= 1.0, np.where(q[..., 1] > 0.62, M["flower-tip"], M["flower-pod"]), 0)

    def stem(P):
        q = P - C.astype(np.float32)
        return np.where((q[..., 0] ** 2 + q[..., 2] ** 2 <= 25.0) & (q[..., 1] < 0) & (q[..., 1] > -ry - f["stem"]), M["flower-stem"], 0)

    ident = Frame(0.0, (0, 0, 0))
    g.paint(C - (6, ry + f["stem"], 6), C + (6, 0, 6), stem)
    for i in range(f["blades"]):
        a = 2 * math.pi * (i + 0.5) / f["blades"]
        d = np.array([math.cos(a), 0.0, math.sin(a)])
        reach, rise = (21.0, 15.0) if i % 2 else (27.0, 9.0)
        base, knee, end = C + d * 5.0 - (0, ry - 1.0, 0), C + d * (rx + 4.5) - (0, 2.0, 0), C + d * reach + (0, rise, 0)
        tube(g, ident, base, knee, 3.0, 3.2, M["flower-vane-base"])
        tube(g, ident, knee, end, 3.2, 2.2, M["flower-vane"])
    g.paint(C - (rx, ry, rz), C + (rx, ry, rz), pod)


def build(name, with_prop=False):
    """The pose's cells with the lowest animal cell on y = 0: (xyz, materials, pieces, the
    rim plane's height after that shift)."""
    pose = POSES[name]
    fr = Frame(pose["tip_deg"], (0.0, BELL["height"] / 2, 0.0))
    g = K.Grid((-76, -104, -76), (76, 104, 76))
    bell(g, fr)
    vanes(g, fr, pose)
    tip = siphon(g, pose, fr)
    pieces = K.components(g.mat)
    if with_prop:
        flower(g, tip)
    xyz, mats = g.cells()
    low = xyz[~np.isin(mats, PROP)][:, 1].min()
    return xyz - np.array([0, low, 0]), mats, pieces, -int(low)


# ---------------------------------------------------------------- the game's coarser levels


def rounded_span(lo, hi):
    n = max(1, math.floor(hi - lo + 0.5))
    start = math.floor(0.5 * (lo + hi) - 0.5 * n + 0.5)
    return start, start + n


def chain(xyz, mats, levels):
    """The model at each coarser level as `crates/cubarium-gpu/src/fine.rs` makes them: a
    voxel's colour is the one covering most of it (`Grid::downsample`, smallest index on a
    tie), and a voxel is drawn when a finest voxel's middle lies within half its edge of its
    own middle (`Grid::ball`) and it is inside the body's box rounded to whole voxels of that
    level (`Grid::within`, the size-true rule). Returns [(cells, materials)], finest first."""
    out = [(xyz, mats)]
    cx, cc, cv = xyz.copy(), mats.astype(np.int64), np.ones(len(xyz))
    lo_f, hi_f = xyz.min(axis=0), xyz.max(axis=0) + 1
    for level in range(1, levels + 1):
        par = np.floor_divide(cx, 2)
        pmin = par.min(axis=0)
        dims = par.max(axis=0) - pmin + 1
        lin = ((par[:, 0] - pmin[0]) * dims[1] + (par[:, 1] - pmin[1])) * dims[2] + (par[:, 2] - pmin[2])
        uk, inv = np.unique(lin * 256 + cc, return_inverse=True)
        w = np.bincount(inv, weights=cv)
        ulin, ucol = uk // 256, uk % 256
        order = np.lexsort((ucol, -w, ulin))
        ulin, ucol, w = ulin[order], ucol[order], w[order]
        first = np.ones(len(ulin), dtype=bool)
        first[1:] = ulin[1:] != ulin[:-1]
        cv = np.bincount(np.cumsum(first) - 1, weights=w) / 8.0
        cc, sel = ucol[first], ulin[first]
        cx = np.stack([sel // (dims[1] * dims[2]), (sel // dims[2]) % dims[1], sel % dims[2]], axis=1) + pmin
        s = 1 << level
        q = np.floor_divide(xyz, s)
        d2 = (((xyz + 0.5) - (q + 0.5) * s) ** 2).sum(axis=1)
        ball = {tuple(c) for c in np.unique(q[d2 <= s * s / 4.0], axis=0).tolist()}
        span = [rounded_span(lo_f[a] / s, hi_f[a] / s) for a in range(3)]
        drawn = np.array([tuple(c) in ball and all(span[a][0] <= c[a] < span[a][1] for a in range(3)) for c in cx.tolist()])
        out.append((cx[drawn], cc[drawn].astype(np.uint8)))
    return out


def on_lattice(xyz):
    """The hovering model set on the world's lattice: its axis in the middle of a world voxel
    front to back and on a voxel boundary side to side, its lowest cell on one."""
    return xyz + np.array([PER_WORLD // 2, 0, 0])


def group_counts(mats):
    return {g: int(sum((mats == i).sum() for n, i in M.items() if n.startswith(pre))) for g, pre in GROUPS.items()}


# ---------------------------------------------------------------- pictures

FONT = "/usr/share/fonts/noto/NotoSans-Bold.ttf"
RGB = np.array([K.srgb_u8(h) for _, h, _ in PALETTE])
VIEWS = (("as the picture: front, from 24° below", 0.0, -24.0), ("three-quarter", 40.0, 25.0), ("side", 90.0, 0.0),
         ("straight above (front at the bottom)", 0.0, 90.0))


def font(size):
    return ImageFont.truetype(FONT, size)


def picture(xyz, mats, az, el, px, ss, size, cell=1.0, rgb=None, centre=None):
    """One view over the ground colour, anti-aliased by rendering `ss` times larger."""
    rgb = RGB[mats - 1] if rgb is None else rgb
    centre = (xyz.min(axis=0) + xyz.max(axis=0) + 1) / 2 * cell if centre is None else centre
    img, cov = K.render(xyz, rgb, K.camera(az, el), px * ss, (size[0] * ss, size[1] * ss), centre, cell=cell)
    img, cov = K.reduce(img, cov, ss)
    return Image.fromarray(K.over(img, cov, GROUND))


def sheet(models, dims_text):
    px, ss = 5, 2
    pw, ph = 720, 760
    head, lab, left = 150, 54, 230
    W, H = left + (len(VIEWS) + 1) * pw, head + lab + 2 * ph + 70
    im = Image.new("RGB", (W, H), GROUND)
    d = ImageDraw.Draw(im)
    d.rectangle([0, 0, W, head], fill=(30, 24, 92))
    d.text((28, 12), f"{LABEL}  ·  the approved look as a high-detail voxel model, at the corrected size", font=font(50), fill=(235, 238, 255))
    d.text((28, 84), f"model voxel {VOXEL_MM:.3f} mm (125 mm / {PER_WORLD})   ·   {dims_text}", font=font(32), fill=(150, 200, 255))
    names = [v[0] for v in VIEWS] + ["the approved picture"]
    for i, vname in enumerate(names):
        d.text((left + i * pw + pw // 2, head + lab // 2), vname, font=font(32), fill=(200, 205, 255), anchor="mm")
    for j, pose in enumerate(("hovering", "sipping")):
        xyz, mats = models[pose]
        y0 = head + lab + j * ph
        d.text((20, y0 + ph // 2), pose, font=font(40), fill=(235, 238, 255), anchor="lm")
        for i, (_, az, el) in enumerate(VIEWS):
            im.paste(picture(xyz, mats, az, el, px, ss, (pw, ph)), (left + i * pw, y0))
    ref = Image.open(PICTURE).convert("RGBA")
    ref.thumbnail((pw - 40, ph - 40), Image.LANCZOS)
    im.paste(ref, (left + len(VIEWS) * pw + (pw - ref.width) // 2, head + lab + (ph - ref.height) // 2), ref)
    d = ImageDraw.Draw(im)
    d.multiline_text((left + len(VIEWS) * pw + pw // 2, head + lab + ph + ph // 2),
                     "art/gen/artbook/bellwing.png\n(the look this model follows;\nnot to the sheet's scale)\n\nthe flower under the sipping pose\nis a prop for these pictures:\nit is not in the .glb",
                     font=font(28), fill=(150, 200, 255), anchor="mm", align="center")
    bar = int(PER_WORLD * px)
    bx, by = left + 20, H - 44
    d.rectangle([bx, by, bx + bar, by + 12], fill=(255, 255, 255))
    d.text((bx + bar + 18, by + 6), "one game voxel, 12.5 cm (64 model voxels)", font=font(28), fill=(235, 238, 255), anchor="lm")
    im.save(os.path.join(HERE, f"{LABEL}-sheet.png"))


def bellwing_today():
    """Today's bellwing: the game's only model of it is the 125 mm one (12 cells), in its coat."""
    coat = {"a_main": (BELL_MOUTH, BELL_CROWN), "a_membrane": (VANE_LO, VANE_HI), "a_glow": (EDGE_LO, EDGE_HI),
            "a_limb": (ROOT, ROOT), "a_tendril": ("#EEB4A7", "#F1C4B9"), "magenta": (MAGENTA_LO, MAGENTA_HI)}
    xyz, names = K.read_cvm(os.path.join(REPO, "assets/voxel-models/125/bellwing.cvm"))
    top = max(1, xyz[:, 1].max() - xyz[:, 1].min())
    rgb = []
    for (x, y, z), nm in zip(xyz, names):
        lo, hi = coat.get(nm, coat["a_main"])
        t = round((y - xyz[:, 1].min()) / top * 3) / 3  # the renderer's four height bands
        rgb.append(K.srgb_u8(lo) * (1 - t) + K.srgb_u8(hi) * t)
    return xyz, np.array(rgb)


def game_size(models, levels):
    """Both poses at the size they have on screen, beside today's 125 mm model and the new
    size as 125 mm cells; then the hovering model at every coarser level. The app's locked
    view opens at about 5 px a game voxel on a 1080-row picture
    (crates/cubarium/src/sink/gpu/free_cam.rs, LOCKED_TORUS_SHARE), so 10 px at 4K, looking
    down 30 degrees (hosted.rs elevation_deg)."""
    tile_vox = 5.0                      # each tile, game voxels across
    hi_px = 2.5                         # px a model voxel in the big render: 160 px a game voxel
    hi = int(tile_vox * PER_WORLD * hi_px)
    angles = (("above", 0.0, 90.0), ("30°, front", 0.0, 30.0), ("30°, side", 90.0, 30.0))
    cols = []
    for pose in ("hovering", "sipping"):
        xyz, mats = models[pose]
        for vname, az, el in angles:
            centre = (xyz.min(axis=0) + xyz.max(axis=0) + 1) / 2
            cols.append((f"new, {pose}\n{vname}", K.render(xyz, RGB[mats - 1], K.camera(az, el), hi_px, (hi, hi), centre)))
    cx, cm = levels[-1]
    for vname, az, el in angles[:2]:
        centre = (cx.min(axis=0) + cx.max(axis=0) + 1) / 2 * PER_WORLD
        cols.append((f"new size as 125 mm\ncells ({len(cx)}), {vname}",
                     K.render(cx, RGB[cm - 1], K.camera(az, el), hi_px, (hi, hi), centre, cell=PER_WORLD)))
    try:
        bx, brgb = bellwing_today()
        for vname, az, el in angles[:2]:
            centre = (bx.min(axis=0) + bx.max(axis=0) + 1) / 2 * PER_WORLD
            cols.append((f"today's 125 mm model\n({len(bx)} cells), {vname}",
                         K.render(bx, brgb, K.camera(az, el), hi_px, (hi, hi), centre, cell=PER_WORLD)))
        today = "today's model is assets/voxel-models/125/bellwing.cvm"
    except Exception as e:  # say so on the sheet rather than fail
        today = f"today's model could not be loaded: {e}"
    blocks = (("1080-row picture: 5 px a game voxel", 32), ("4K picture: 10 px a game voxel", 16))
    big = 8
    head, lab = 130, 84
    tile8 = [hi // k * big for _, k in blocks]
    step = max(tile8) + 12
    W = 40 + len(cols) * step + 40
    block_h = [lab + 44 + hi // k + 20 + hi // k * big + 40 for _, k in blocks]
    # the level strip: the hovering model at each level, front three-quarter and from above
    lv_px, lv_vox = 3.0, 3.0
    lv = int(lv_vox * PER_WORLD * lv_px)
    lv_step = (W - 80) // len(levels)
    strip_h = 60 + 70 + 2 * lv + 30
    H = head + sum(block_h) + strip_h + 20
    im = Image.new("RGB", (W, H), GROUND)
    d = ImageDraw.Draw(im)
    d.rectangle([0, 0, W, head], fill=(30, 24, 92))
    d.text((28, 10), f"{LABEL}  ·  at game size, beside today's model and as 125 mm cells", font=font(46), fill=(235, 238, 255))
    d.text((28, 74), f"each pair: true size above, the same pixels 8x (nearest) below; every tile is 5 game voxels (62.5 cm) across; {today}",
           font=font(22), fill=(150, 200, 255))
    y = head
    for (title, k), t8, bh in zip(blocks, tile8, block_h):
        d.text((40, y + 14), title, font=font(34), fill=(235, 238, 255))
        t1 = hi // k
        for i, (name, (img, cov)) in enumerate(cols):
            x = 40 + i * step
            mid = x + (step - 12) // 2
            d.multiline_text((mid, y + 44 + lab // 2 + 8), name, font=font(22), fill=(200, 205, 255), anchor="mm", align="center")
            small = Image.fromarray(K.over(*K.reduce(img, cov, k), GROUND))
            im.paste(small, (mid - t1 // 2, y + lab + 44))
            im.paste(small.resize((t8, t8), Image.NEAREST), (mid - t8 // 2, y + lab + 44 + t1 + 20))
        y += bh
    d.text((40, y + 10), "the hovering model at each level of the game's chain (ball rule, size-true box, the colour covering most of a voxel): "
           "do the thin vanes and the bell wall survive?", font=font(30), fill=(235, 238, 255))
    centre = np.array([PER_WORLD / 2, (levels[0][0][:, 1].max() + 1) / 2, 0.0])
    for i, (cx, cm) in enumerate(levels):
        s = 1 << i
        x = 40 + i * lv_step
        mid = x + lv_step // 2
        d.multiline_text((mid, y + 60 + 32), f"{VOXEL_MM * s:.4g} mm voxels ({PER_WORLD // s} a game voxel)\n{len(cx)} voxels",
                         font=font(22), fill=(200, 205, 255), anchor="mm", align="center")
        for j, (az, el) in enumerate(((35.0, 22.0), (0.0, 90.0))):
            tile = picture(cx, cm, az, el, lv_px, 2, (lv, lv), cell=float(s), centre=centre)
            im.paste(tile, (mid - lv // 2, y + 130 + j * lv))
    im.save(os.path.join(HERE, f"{LABEL}-game-size.png"))


def measures(xyz, mats, rim_y):
    def ext(prefixes):
        sel = np.isin(mats, [i for n, i in M.items() if n.startswith(prefixes)])
        return (xyz[sel].max(axis=0) - xyz[sel].min(axis=0) + 1), xyz[sel].min(axis=0)

    bell_e, _ = ext(("bell-", "rim-lip", "underside-"))
    vane_e, _ = ext(("vane-", "leading-edge-"))
    _, sip_lo = ext(("siphon-",))
    cm = VOXEL_MM / 10
    return {
        "bell_across_voxels_front_side": [int(bell_e[2]), int(bell_e[0])], "bell_across_cm": [round(bell_e[2] * cm, 1), round(bell_e[0] * cm, 1)],
        "bell_height_voxels": int(bell_e[1]), "bell_height_cm": round(bell_e[1] * cm, 1),
        "vane_span_tip_to_tip_voxels": int(vane_e[2]), "vane_span_cm": round(vane_e[2] * cm, 1),
        "siphon_below_rim_plane_voxels": int(rim_y - sip_lo[1]), "siphon_below_rim_plane_cm": round((rim_y - sip_lo[1]) * cm, 1),
    }


def main():
    models, stats = {}, {"voxel_mm": VOXEL_MM, "per_world": PER_WORLD, "poses": {}}
    plain = {}
    for pose in POSES:
        xyz, mats, pieces, rim_y = build(pose)
        ext = xyz.max(axis=0) - xyz.min(axis=0) + 1
        quads, size = K.write_glb(os.path.join(HERE, f"{LABEL}-{pose}.glb"), xyz, mats, PALETTE, VOXEL_MM / 1000, f"{LABEL}-{pose}")
        counts = {name: int((mats == i).sum()) for name, i in M.items() if (mats == i).any()}
        stats["poses"][pose] = {
            "voxels": int(len(xyz)), "pieces_6_connected": pieces,
            "size_voxels_front_to_back_height_side_to_side": [int(v) for v in ext],
            "size_cm": [round(float(v) * VOXEL_MM / 10, 1) for v in ext],
            "size_game_voxels": [round(float(v) / PER_WORLD, 2) for v in ext],
            "glb_rectangles": quads, "glb_bytes": size, "feature_voxels": counts,
        }
        if pose == "hovering":
            stats["poses"][pose]["measures"] = measures(xyz, mats, rim_y)
        print(pose, json.dumps(stats["poses"][pose]))
        plain[pose] = (xyz, mats)
        models[pose] = build(pose, with_prop=(pose == "sipping"))[:2] if "--no-sheets" not in sys.argv else (xyz, mats)
    hx, hm = plain["hovering"]
    levels = chain(on_lattice(hx), hm, 6)
    stats["levels_hovering"] = []
    for i, (cx, cm) in enumerate(levels):
        e = cx.max(axis=0) - cx.min(axis=0) + 1
        row = {"voxel_mm": VOXEL_MM * (1 << i), "per_world": PER_WORLD >> i, "voxels": int(len(cx)),
               "size_voxels": [int(v) for v in e], "by_part": group_counts(cm)}
        stats["levels_hovering"].append(row)
        print("level", json.dumps(row))
    with open(os.path.join(HERE, "stats.json"), "w") as fh:
        json.dump(stats, fh, indent=1)
    if "--no-sheets" in sys.argv:
        return
    m = stats["poses"]["hovering"]["measures"]
    h = stats["poses"]["hovering"]
    dims = (f"bell {m['bell_across_cm'][0]} cm across, {m['bell_height_cm']} cm tall   ·   vanes {m['vane_span_cm']} cm tip to tip"
            f"   ·   siphon {m['siphon_below_rim_plane_cm']} cm below the rim   ·   whole animal {h['size_cm'][2]} x {h['size_cm'][1]} cm"
            f" ({h['size_voxels_front_to_back_height_side_to_side'][2]} x {h['size_voxels_front_to_back_height_side_to_side'][1]} voxels)")
    sheet(models, dims)
    game_size(plain, levels)


if __name__ == "__main__":
    main()
