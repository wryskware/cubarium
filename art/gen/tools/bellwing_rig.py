#!/usr/bin/env python3
"""BELLWING-LOOK (2026-12-06): the picked bellwing as the engine's FRIG1 rig, with its nectar
pigment as palette rows. Plain Python and numpy; no Blender, no GPU, no window.

    bellwing_rig.py [--out DIR]          (default: assets/fine-rigs/bellwing, the game's folder)

The game loads nothing from art/ (AGENTS.md): by default this installs the rig into its tracked
game folder, `assets/fine-rigs/bellwing` (`FineRig::bellwing()`); the commit that changes the rig
carries it. `--out` elsewhere for a trial.

The model is `bellwing/build_bellwing.py`'s hovering pose, voxel for voxel (1.953 mm, 64 a
world voxel), in the owner's picked colours: `cobalt-cyan` with no pigment, the blush-lip scale
to `mix-cobalt-magenta-lip` for bloomcrown (magenta) pigment, amber row 3 "through pale gold"
for lanternberry pigment, and the mixed diet of `amber_pale_bellwing.py` (`mixed(total,
share)`) between them (design/direction.md, "Bellwing colours", "Picks (Wrysk, 2026-12-04)",
"Amber is the second pigment"). The builders under `bellwing/` are the picked ones, copied
unchanged from the model round (/build/scratch/BIRD/models/bellwing/).

Writes into DIR (`crates/cubarium-gpu/src/frig.rs`):

  rig.json, full.bin   the hovering model's exposed voxel faces, eight bones: the bell, the four
                       vanes (each hinged at its base), the siphon's stalk and its two coil halves
  hover.bin            the hovering pose with a wing beat (`BEAT_S`, `BEAT_DEG` about the
                       hovering vane angles), looped
  feed.bin             the sipping pose (build_bellwing's: bell tipped 10 degrees, vanes dropped
                       and swept, siphon swung forward at its three joints), beating the same way
  perch.bin            BELLWING-PERCH, landing into the folded pose (not looped, `LAND_S`): from the
                       hovering pose the bell sinks until its lip stands on the rig's origin (the
                       surface the body is on), the siphon draws up into the bell and the four vanes
                       fold down along it (`PERCH`); played backwards it is the take-off
  settle.bin           landing with the vanes left spread (the idle option): the bell sinks and the
                       siphon draws up the same way, the vanes go to `idle`'s first frame
  idle.bin             landed, vanes spread and drifting slowly (`IDLE`), looped
  tints.json           the pigment palette rows (`cubarium_gpu::fine_tint`): for every model colour
                       that pigment changes, its colour at each (magenta, amber) step,
                       `(STEPS + 1)^2` rows, row `m * (STEPS + 1) + a` for amounts m/STEPS, a/STEPS

Pigments to colour (the notes' two-number reading): total = min(1, magenta + amber), amber share
= amber / (magenta + amber); `amber_pale_bellwing.mixed(total, share)` gives the body, the vane
film follows the magenta blend at the total (as in every picked sheet).

Each voxel belongs to one bone, except a wing root's stalk, which bends from the bell to its
vane along its length, so a beating vane stays joined to its root knobs.
"""
from __future__ import annotations

import argparse
import json
import math
import pathlib
import sys
import time

import numpy as np

TOOLS = pathlib.Path(__file__).resolve().parent
REPO = TOOLS.parents[2]
sys.dont_write_bytecode = True
sys.path.insert(0, str(TOOLS))
sys.path.insert(0, str(TOOLS / "bellwing"))
import org_rig as O  # noqa: E402
import build_bellwing as B  # noqa: E402
import voxkit as K  # noqa: E402
import recolour_bellwing as R  # noqa: E402
import amber_bellwing as A  # noqa: E402
import amber_pale_bellwing as AP  # noqa: E402

OUT = REPO / "assets/fine-rigs/bellwing"
FPS = O.FPS
UNIT = B.VOXEL_MM / 1000.0     # metres a model voxel (1/64 of a world voxel)
STEPS = 16                     # pigment steps per pigment: rows at 0, 1/16, ..., 1
BEAT_S = 0.4                   # one wing beat (24 frames at 60 fps)
BEAT_DEG = 12.0                # each vane swings this far above and below its pose's angle
# BELLWING-PERCH: the landed poses (options for the owner; `render.fine.bellwing_perch`).
LAND_S = 0.4                   # the landing clips' own length (the app plays them over its fold time)
PERCH = dict(
    # the folded vanes, (upper pair, lower pair): angle above level, sweep back, pitch (90: the
    # blade's face turned out from the bell, lying along it like a sepal)
    deg=(-62.0, -52.0), sweep=(-28.0, 38.0), pitch=(82.0, 82.0),
    siphon_clear=2.0,          # the drawn-up siphon's tip this many voxels above the rim plane
)
IDLE = dict(
    frames=96,                 # one drift (the app plays it over its own period)
    deg=(7.0, 5.0),            # the upper and the lower pair swing this far about the hovering angle
    lower_lag=0.25,            # the lower pair this share of a drift behind the upper
)
T0 = time.monotonic()

BELL, VANE_LABELS, STALK0, SIPHON0 = 0, (1, 2, 3, 4), 10, 5
BONES = ["bell", "vane_upper_r", "vane_lower_r", "vane_upper_l", "vane_lower_l", "siphon", "coil_a", "coil_b"]
PARENT = [-1, 0, 0, 0, 0, 0, 5, 6]


def log(msg):
    print(f"BELLWING-RIG {time.monotonic() - T0:6.1f}s: {msg}", flush=True)


# ---------------------------------------------------------------- the model with its parts

class LGrid(K.Grid):
    """voxkit's grid, also keeping which part painted each cell last (`cur`)."""

    def __init__(self, lo, hi):
        super().__init__(lo, hi)
        self.label = np.full(self.mat.shape, -1, np.int16)
        self.cur = BELL

    def paint(self, lo, hi, fn):
        lo = np.maximum(np.floor(np.array(lo, dtype=float)).astype(np.int64) - 1, self.lo)
        hi = np.minimum(np.ceil(np.array(hi, dtype=float)).astype(np.int64) + 1, self.hi)
        if np.any(hi <= lo):
            return
        ax = [np.arange(lo[a], hi[a], dtype=np.float32) + 0.5 for a in range(3)]
        P = np.stack(np.meshgrid(*ax, indexing="ij"), axis=-1)
        m = fn(P).astype(np.uint8)
        sl = tuple(slice(lo[a] - self.lo[a], hi[a] - self.lo[a]) for a in range(3))
        self.mat[sl][m > 0] = m[m > 0]
        self.label[sl][m > 0] = self.cur


def vane_order():
    """(label, side, upper) of the four vanes, in BONES' order."""
    return [(1, 1, True), (2, 1, False), (3, -1, True), (4, -1, False)]


def vanes(g, fr, pose):
    """build_bellwing.vanes, each vane, its stalk and the knobs painted under their own label."""
    v = B.VANE
    for side in (1, -1):
        for upper in (True, False):
            k = next(lb for lb, s, u in vane_order() if s == side and u == upper)
            A_, u, c, n = B.vane_frame(pose, side, upper)
            L = v["upper_len"] if upper else v["lower_len"]
            w = v["width"] * L
            half = 0.5 * float(np.abs(fr.R @ n).sum())

            def fn(P, A_=A_, u=u, c=c, n=n, L=L, w=w, half=half):
                q = K.local(fr.local(P), A_, np.stack([u, c, n]))
                s, qc, qn = q[..., 0], q[..., 1], q[..., 2]
                tau = s / L
                bulge = np.clip(np.sin(math.pi * np.clip(tau, 0.0, 1.0) ** 1.15), 0.0, 1.0)
                lead = w * bulge ** 0.8
                trail = -v["trail"] * w * bulge
                on = (tau >= 0.0) & (tau <= 1.0) & (qc <= lead) & (qc >= trail)
                out = np.where(tau < 0.4, B.M["vane-inner"], B.M["vane-outer"])
                mid = 0.15 * lead
                rib = (np.abs(qc - mid) < 0.55) & (tau < 0.92)
                branch = (np.mod(s - 1.1 * np.abs(qc - mid), v["vein_step"]) < 1.0) & (tau > 0.12) & (tau < 0.92)
                out = np.where(rib | branch, B.M["vane-vein"], out)
                edge = on & (qc > lead - v["edge"])
                out = np.where(edge, np.where(tau < 0.55, B.M["leading-edge-inner"], B.M["leading-edge-outer"]), out)
                thick = np.where(edge, max(half, v["edge_r"]), half)
                return np.where(on & (np.abs(qn) <= thick), out, 0)

            tip = A_ + L * u
            reach = w + 4
            g.cur = k
            g.paint(*fr.box(np.minimum(A_, tip) - reach, np.maximum(A_, tip) + reach), fn)
            g.cur = STALK0 + k
            B.tube(g, fr, B.root_centre(side), A_ + B.ROOTS["stalk_share"] * L * u, *B.ROOTS["stalk_r"], B.M["wing-root"])
        g.cur = BELL
        for (dx, dy, dz), r in B.ROOTS["knobs"]:
            kn = B.root_centre(side) + np.array([dx, dy, dz * side])
            B.tube(g, fr, kn, kn + 1e-3, r, r, B.M["wing-root"])


def siphon(g, pose, fr):
    pts, part = B.siphon_line(pose, fr)
    r0 = B.SIPHON["radius"]
    for i, (p, k) in enumerate(zip(pts, part)):
        r = r0 if i < len(pts) - 12 else r0 - 0.15 * (i - (len(pts) - 12)) / 12

        def fn(P, p=p, r=r, k=k):
            return np.where(np.linalg.norm(P - p.astype(np.float32), axis=-1) <= r, B.M["siphon-stalk"] if k == 0 else B.M["siphon-corkscrew"], 0)

        g.cur = SIPHON0 + int(k)
        g.paint(p - r, p + r, fn)


def build():
    """The hovering model (as build_bellwing.build) with each cell's part: (xyz, mats, labels,
    rim_y, shift), the lowest cell on y = 0 after `shift`."""
    pose = B.POSES["hovering"]
    fr = B.Frame(pose["tip_deg"], (0.0, B.BELL["height"] / 2, 0.0))
    g = LGrid((-76, -104, -76), (76, 104, 76))
    g.cur = BELL
    B.bell(g, fr)
    vanes(g, fr, pose)
    siphon(g, pose, fr)
    xyz, mats = g.cells()
    labels = g.label[g.mat > 0]
    low = int(xyz[:, 1].min())
    ref, ref_mats, _pieces, rim_y = B.build("hovering")
    assert len(ref) == len(xyz) and (ref_mats == mats).all() and (ref == xyz - [0, low, 0]).all(), "not build_bellwing's model"
    assert (labels >= 0).all()
    return xyz - np.array([0, low, 0]), mats, labels, rim_y, np.array([0.0, float(low), 0.0])


# ---------------------------------------------------------------- the colours

def pigment_rows():
    """[(magenta, amber)] for row m * (STEPS + 1) + a."""
    return [(mi / STEPS, ai / STEPS) for mi in range(STEPS + 1) for ai in range(STEPS + 1)]


def palette_of(m, a):
    """The (body, film) of a body carrying magenta m and amber a (the module note's reading)."""
    total = min(1.0, m + a)
    share = a / (m + a) if m + a > 0 else 0.0
    return AP.mixed(total, share)


def colours(xyz, mats, rim_y):
    """Every voxel's sRGB hex in every pigment row: (rows, voxels) of str."""
    vc = R.vane_coords(xyz, mats, rim_y)
    rows = []
    for m, a in pigment_rows():
        body, film = palette_of(m, a)
        rows.append(A.colour(xyz, mats, vc, body, film))
    return np.array(rows, dtype=object)


def classes(hexes):
    """Voxels with the same colour in every row form a class: (class per voxel, each class's
    row colours (classes, rows) as u8 rgb). Every class's no-pigment colour falls in its own
    6-bit bin (the fine pass's palette key, `fine_skin::palette`): a colour sharing a bin with
    another class is moved a step of 4 until it does not, and counted."""
    keys, inv = np.unique(hexes.T.astype(str), axis=0, return_inverse=True)
    inv = inv.ravel()
    rgb = np.array([[[int(h[i:i + 2], 16) for i in (1, 3, 5)] for h in k] for k in keys], np.int64)
    varies = (rgb != rgb[:, :1]).any(axis=(1, 2))
    taken, moved = {}, 0
    for c in range(len(rgb)):
        base = rgb[c, 0].copy()
        tries = 0
        while tuple(base >> 2) in taken:
            ch = tries % 3
            base[ch] = base[ch] + 4 if base[ch] <= 251 else base[ch] - 4
            tries += 1
        if tries:
            moved += 1
            rgb[c, 0] = base
        taken[tuple(base >> 2)] = c
    return inv, rgb.astype(np.uint8), moved, varies


# ---------------------------------------------------------------- the clips

def rot_z(deg):
    a = math.radians(deg)
    return np.array([[math.cos(a), -math.sin(a), 0.0], [math.sin(a), math.cos(a), 0.0], [0.0, 0.0, 1.0]])


def affine(Rm, pivot):
    """x -> pivot + R (x - pivot), as (3, 4)."""
    out = np.zeros((3, 4))
    out[:, :3] = Rm
    out[:, 3] = pivot - Rm @ pivot
    return out


def compose(a, b):
    """a after b."""
    out = np.zeros((3, 4))
    out[:, :3] = a[:, :3] @ b[:, :3]
    out[:, 3] = a[:, :3] @ b[:, 3] + a[:, 3]
    return out


IDENT = affine(np.eye(3), np.zeros(3))


def pose_maps(pose):
    """Each bone's map from the hovering rest (builder frame) to `pose`: bell, the four vanes,
    the siphon's three pieces (build_bellwing's own construction of the pose)."""
    rest = B.POSES["hovering"]
    H = B.BELL["height"]
    pivot = np.array([0.0, H / 2, 0.0])
    fr = B.Frame(pose["tip_deg"], pivot)
    bell = affine(fr.R, pivot)            # Frame.world: (p - pivot) R^T + pivot for a row p
    maps = [bell]
    for _lb, side, upper in vane_order():
        A0, u0, c0, n0 = B.vane_frame(rest, side, upper)
        A1, u1, c1, n1 = B.vane_frame(pose, side, upper)
        assert np.allclose(A0, A1)
        F0, F1 = np.stack([u0, c0, n0]), np.stack([u1, c1, n1])
        maps.append(compose(bell, affine(F1.T @ F0, A0)))
    s = B.SIPHON
    f = s["below_rim"] / 30.4
    mouth = np.array([0.0, H * (1.0 - B.BELL["ceiling"]), 0.0])
    d0, d1 = s["coil_from"] * f, s["below_rim"] - 1.5
    th0 = math.radians(s["coil_start_deg"])

    def helix(tau):
        th = th0 + 2 * math.pi * s["turns"] * tau
        k = np.clip((tau - s["coil_taper_from"]) / (1.0 - s["coil_taper_from"]), 0.0, 1.0)
        rho = s["coil_r"] + (s["coil_r_end"] - s["coil_r"]) * k
        return np.array([rho * math.sin(th), -(d0 + (d1 - d0) * tau), -(s["offset"] + rho * math.cos(th))])

    j1, j2 = helix(0.0), helix(0.5)
    a, b, c = pose["swing"]
    shift = affine(np.eye(3), np.zeros(3))
    shift[:, 3] = fr.world(mouth) - mouth
    top = compose(shift, affine(rot_z(a), mouth))
    maps.append(top)
    maps.append(compose(top, affine(rot_z(b), j1)))
    maps.append(compose(maps[-1], affine(rot_z(c), j2)))
    return maps


def beat_pose(base, phase):
    p = dict(B.POSES[base])
    d = BEAT_DEG * math.sin(2 * math.pi * phase)
    p["upper_deg"] += d
    p["lower_deg"] += d
    return p


def clip(base, shift):
    """(frames, bones, 3, 4) rig-frame maps (voxels) of `base`'s pose beating, one beat."""
    n = int(round(BEAT_S * FPS))
    out = np.zeros((n, len(BONES), 3, 4))
    to_b = affine(np.eye(3), np.zeros(3))
    to_b[:, 3] = shift
    from_b = affine(np.eye(3), np.zeros(3))
    from_b[:, 3] = -shift
    for fi in range(n):
        for k, M in enumerate(pose_maps(beat_pose(base, fi / n))):
            out[fi, k] = compose(from_b, compose(M, to_b))
    return out


def ease(w):
    return w * w * (3.0 - 2.0 * w)


def vane_pose(deg, sweep, pitch):
    return dict(upper_deg=deg, lower_deg=deg, sweep_deg=sweep, pitch_deg=pitch)


def landed_maps(w, fold, drift, drop, squash):
    """BELLWING-PERCH: each bone's map (builder frame) from the hovering rest to a landed pose,
    `w` of the way there (0 hovering, 1 landed): the bell `drop` voxels lower (its lip on the
    rig's origin), the siphon squashed toward its mouth to `squash` of its hang (drawn up into
    the bell, never through the surface), and the vanes `fold` of the way to `PERCH`'s folded
    angles (0: left spread) with `drift` = (upper, lower) degrees added to their angle."""
    rest = B.POSES["hovering"]
    down = affine(np.eye(3), np.zeros(3))
    down[1, 3] = -drop * w
    maps = [down]
    for _lb, side, upper in vane_order():
        k = 0 if upper else 1
        d0 = rest["upper_deg"] if upper else rest["lower_deg"]
        f = fold * w
        d = d0 + (PERCH["deg"][k] - d0) * f + drift[k] * w
        sw = rest["sweep_deg"] + (PERCH["sweep"][k] - rest["sweep_deg"]) * f
        ph = rest["pitch_deg"] + (PERCH["pitch"][k] - rest["pitch_deg"]) * f
        A0, u0, c0, n0 = B.vane_frame(rest, side, upper)
        A1, u1, c1, n1 = B.vane_frame(vane_pose(d, sw, ph), side, upper)
        F0, F1 = np.stack([u0, c0, n0]), np.stack([u1, c1, n1])
        maps.append(compose(down, affine(F1.T @ F0, A0)))
    mouth = np.array([0.0, B.BELL["height"] * (1.0 - B.BELL["ceiling"]), 0.0])
    s = 1.0 + (squash - 1.0) * w
    maps += [compose(down, affine(np.diag([1.0, s, 1.0]), mouth))] * 3
    return maps


def idle_drift(phase):
    a, b = IDLE["deg"]
    return (a * math.sin(2 * math.pi * phase), b * math.sin(2 * math.pi * (phase - IDLE["lower_lag"])))


def to_rig(maps, shift):
    to_b = affine(np.eye(3), np.zeros(3))
    to_b[:, 3] = shift
    from_b = affine(np.eye(3), np.zeros(3))
    from_b[:, 3] = -shift
    return np.array([compose(from_b, compose(M, to_b)) for M in maps])


def landed_clips(shift, drop, squash):
    """(perch, settle, idle): (frames, bones, 3, 4) rig-frame maps."""
    n = int(round(LAND_S * FPS)) + 1
    perch = np.array([to_rig(landed_maps(ease(i / (n - 1)), 1.0, (0.0, 0.0), drop, squash), shift) for i in range(n)])
    first = idle_drift(0.0)
    settle = np.array([to_rig(landed_maps(ease(i / (n - 1)), 0.0, first, drop, squash), shift) for i in range(n)])
    idle = np.array([to_rig(landed_maps(1.0, 0.0, idle_drift(i / IDLE["frames"]), drop, squash), shift) for i in range(IDLE["frames"])])
    return perch, settle, idle


def landed_numbers(xyz, labels, shift):
    """(drop, squash): how far the bell sinks for its lowest voxel to stand on the rig's origin
    (voxels), and the siphon's squash for its tip to end `siphon_clear` above the rim plane."""
    drop = float(xyz[labels == BELL][:, 1].min())
    mouth_y = B.BELL["height"] * (1.0 - B.BELL["ceiling"])
    tip_y = float(xyz[labels >= SIPHON0][labels[labels >= SIPHON0] < STALK0][:, 1].min()) + shift[1]
    return drop, (mouth_y - PERCH["siphon_clear"]) / (mouth_y - tip_y)


def landed_faults(xyz, labels, shift, maps, name):
    """What a landed pose puts where it must not be (voxel middles, each by its own bone): vane
    voxels inside the bell's own cells or another vane's, siphon voxels outside the bell's
    hollow, anything under the surface. A vane's first voxels (within 6 of its base, where it
    meets its root knobs in the hovering model too) are not counted against the bell."""
    P = xyz + 0.5
    own = np.where(labels >= STALK0, BELL, labels)
    Q = np.zeros_like(P)
    for k in range(len(BONES)):
        m = own == k
        Q[m] = P[m] @ maps[k][:, :3].T + maps[k][:, 3]
    cell = np.floor(Q).astype(np.int64)
    bell = {tuple(c) for c in cell[own == BELL]}
    under = int((Q[:, 1] < -0.5).sum())
    hit = 0
    seen = {}
    cross = 0
    for lb, side, upper in vane_order():
        A_, _u, _c, _n = B.vane_frame(B.POSES["hovering"], side, upper)
        base = A_ - shift
        m = labels == lb
        far = np.linalg.norm(P[m] - base, axis=1) > 6.0
        for c, f in zip(map(tuple, cell[m]), far):
            if f and c in bell:
                hit += 1
            if seen.get(c, lb) != lb:
                cross += 1
            seen[c] = lb
    sip = (labels >= SIPHON0) & (labels < STALK0)
    out = sum(1 for c in map(tuple, cell[sip]) if c in bell)
    return {"pose": name, "vane voxels in the bell": hit, "vane voxels in another vane": cross, "siphon voxels in the bell wall": out, "voxels under the surface": under}


# ---------------------------------------------------------------- the mesh

def weights(xyz, labels, shift):
    """(voxels, bones) weights: a voxel's own bone, a stalk bending bell -> vane along it."""
    W = np.zeros((len(xyz), len(BONES)))
    own = np.where(labels >= STALK0, BELL, labels)
    W[np.arange(len(xyz)), own] = 1.0
    rest = B.POSES["hovering"]
    for lb, side, upper in vane_order():
        sel = labels == STALK0 + lb
        if not sel.any():
            continue
        A_, u, _c, _n = B.vane_frame(rest, side, upper)
        L = B.VANE["upper_len"] if upper else B.VANE["lower_len"]
        a, b = B.root_centre(side), A_ + B.ROOTS["stalk_share"] * L * u
        P = xyz[sel] + 0.5 + shift
        t = np.clip(((P - a) @ (b - a)) / float((b - a) @ (b - a)), 0.0, 1.0)
        wv = t * t * (3 - 2 * t)
        W[sel] = 0.0
        W[sel, BELL] = 1 - wv
        W[sel, lb] = wv
    return W


def mesh(xyz, cls, W):
    """The exposed faces of the voxels, coloured by class, a corner's weights the mean of the
    voxels touching it (O.faces, O.top4)."""
    lo = xyz.min(0) - 1
    dims = xyz.max(0) - lo + 2
    filled = np.zeros(dims, bool)
    colour = np.zeros(dims, np.int64)
    ids = np.full(dims, -1, np.int64)
    g = xyz - lo
    filled[tuple(g.T)] = True
    colour[tuple(g.T)] = cls
    ids[tuple(g.T)] = np.arange(len(xyz))
    off = (-lo).astype(float)
    quad, nrm, col = O.faces(filled, colour, off)
    F = len(quad)
    corner = np.rint(quad.reshape(-1, 3)).astype(np.int64)
    direction = np.repeat((np.abs(nrm) @ [0, 2, 4] + (nrm.sum(1) < 0)).astype(np.int64), 4)
    key = np.c_[corner, direction, np.repeat(col, 4)]
    uniq, inv = np.unique(key, axis=0, return_inverse=True)
    inv = inv.ravel()
    cu, cinv = np.unique(uniq[:, :3], axis=0, return_inverse=True)
    acc = np.zeros((len(cu), W.shape[1]))
    for dx in (-1, 0):
        for dy in (-1, 0):
            for dz in (-1, 0):
                q = cu + [dx, dy, dz] - lo
                c = ids[tuple(q.T)]
                m = c >= 0
                acc[m] += W[c[m]]
    j, w = O.top4(acc)
    quads = inv.reshape(F, 4)
    tris = np.concatenate([quads[:, [0, 1, 2]], quads[:, [0, 2, 3]]])
    dirs = np.array([[1, 0, 0], [-1, 0, 0], [0, 1, 0], [0, -1, 0], [0, 0, 1], [0, 0, -1]], float)
    return {"p": uniq[:, :3].astype(float), "n": dirs[uniq[:, 3]], "c": uniq[:, 4], "j": j[cinv.ravel()], "w": w[cinv.ravel()],
            "t": tris.astype(np.uint32), "faces": F}


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--out", type=pathlib.Path, default=OUT)
    a = ap.parse_args()
    out = a.out.resolve()
    xyz, mats, labels, rim_y, shift = build()
    log(f"hovering model: {len(xyz)} voxels, parts {np.bincount(np.where(labels >= STALK0, 9, labels)).tolist()}")
    hexes = colours(xyz, mats, rim_y)
    cls, rgb, moved, varies = classes(hexes)
    tinted = [c for c in range(len(rgb)) if varies[c]]
    log(f"{len(rgb)} colours, {len(tinted)} change with pigment, {moved} moved a step to keep their own palette bin")
    W = weights(xyz, labels, shift)
    m = mesh(xyz, cls, W)
    log(f"mesh: {m['faces']} faces, {len(m['p'])} vertices")
    H = B.BELL["height"]
    mouth = np.array([0.0, H * (1.0 - B.BELL["ceiling"]), 0.0]) - shift
    bones = [("bell", -1, np.array([0.0, H / 2, 0.0]) - shift, np.array([0.0, H, 0.0]) - shift)]
    for _lb, side, upper in vane_order():
        A_, u, _c, _n = B.vane_frame(B.POSES["hovering"], side, upper)
        L = B.VANE["upper_len"] if upper else B.VANE["lower_len"]
        bones.append((BONES[len(bones)], 0, A_ - shift, A_ + L * u - shift))
    bones += [("siphon", 0, mouth, mouth - [0, 20, 0]), ("coil_a", 5, mouth - [0, 20, 0], mouth - [0, 30, 0]),
              ("coil_b", 6, mouth - [0, 30, 0], mouth - [0, 40, 0])]
    clips = [("hover", True, None, clip("hovering", shift), {"beat_s": BEAT_S, "beat_deg": BEAT_DEG}),
             ("feed", True, None, clip("sipping", shift), {"beat_s": BEAT_S, "beat_deg": BEAT_DEG, "pose": "build_bellwing sipping"})]
    drop, squash = landed_numbers(xyz, labels, shift)
    perch, settle, idle = landed_clips(shift, drop, squash)
    log(f"landed: the bell sinks {drop:.0f} voxels ({drop * UNIT * 1000:.0f} mm), the siphon squashed to {squash:.2f} of its hang")
    for name, frames in (("perch", perch), ("settle", settle), ("idle", idle)):
        worst = {}
        for M in frames:
            for key, v in landed_faults(xyz, labels, shift, M, name).items():
                if key != "pose":
                    worst[key] = max(worst.get(key, 0), v)
        last = landed_faults(xyz, labels, shift, frames[-1], name)
        log(f"{name}: worst over its frames {worst}; its last frame {last}")
    landed = {"drop_m": drop * UNIT, "siphon_squash": squash}
    clips += [("perch", False, None, perch, {"pose": "folded", **landed, "fold": PERCH}),
              ("settle", False, None, settle, {"pose": "spread", **landed}),
              ("idle", True, None, idle, {"pose": "spread, drifting", **landed, "drift": IDLE})]
    length_m = float(xyz[:, 0].max() - xyz[:, 0].min() + 1) * UNIT
    doc = O.write_frig(out, "bellwing", UNIT, length_m, bones, [("full", m, rgb[:, 0])], clips,
                       {"per_world": B.PER_WORLD, "levels": 7, "organism": "bellwing", "palette": "cobalt-cyan (no pigment)"})
    tints = {"format": "TINT1", "pigments": ["magenta", "amber"], "steps": STEPS,
             "reading": "total = min(1, magenta + amber), amber share = amber / (magenta + amber); amber_pale_bellwing.mixed",
             "colours": {"%02X%02X%02X" % tuple(rgb[c, 0]): ["%02X%02X%02X" % tuple(v) for v in rgb[c]] for c in tinted}}
    (out / "tints.json").write_text(json.dumps(tints) + "\n")
    log(f"wrote {out}: {len(doc['bones'])} bones, clips {[c['name'] for c in doc['clips']]}, {len(tinted)} tinted colours x {(STEPS + 1) ** 2} rows")


if __name__ == "__main__":
    main()
