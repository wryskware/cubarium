"""The slat-throat candidate, as PICTURED (owner, 2026-12-04: "i want whats pictured generally
unless i say otherwise"): a stocky blue bird with ordinary layered wings, an orange throat
(one scaled teardrop from under the bill to the middle of the breast; the first build's ball is
kept in throat-ball/), magenta eyes, a pale bill and cyan wing and tail tips. Two poses, perched
and flying.

    python3 build.py            # writes slat-throat-perched.glb, slat-throat-flying.glb, work/*

Voxel: the game's finest animal voxel, 125 mm / 64 = 1.953125 mm (the littershredder's fine
rig, `FineRig::littershredder().per_world`, crates/cubarium-voxel/src/registry.rs).
All lengths below are fine voxels (fv); 64 fv = one game voxel = 12.5 cm. Frame: x forward,
y up, z to the side. Change a number and run again.
"""

import json
import math
import os
import sys

import numpy as np

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import voxkit as K  # noqa: E402

LABEL = "slat-throat"
PER_WORLD = 64
VOXEL_M = K.WORLD_M / PER_WORLD
REPO = "/home/wrysk/wryskware/cubarium"
WORK = os.path.join(HERE, "work")

# Size: every length below is in the first build's fine voxels ("design units"); the grid holds
# SCALE voxels per unit, so the bird is SCALE times bigger at the same 1.953 mm voxel (owner,
# 2026-12-04: "can we make these guys a little bigger?", then "yes rebuild them at that size").
# 1.0 rebuilds the first size (kept in size-1/).
SCALE = 1.2


def Vox(lo, hi, materials):
    """A grid covering design box lo..hi at SCALE voxels a unit; shapes are tested at each
    cell's centre in design units, so every length, radius and thickness scales together."""
    v = K.Vox([math.floor(a * SCALE) for a in lo], [math.ceil(b * SCALE) for b in hi], materials)
    v.X, v.Y, v.Z = v.X / SCALE, v.Y / SCALE, v.Z / SCALE
    return v

# name, sRGB, glows. Body, throat, bill, eye, tongue and tip colours are the look card's.
MATERIALS = [
    ("body_dark", "#2A2A8A", False),   # belly, flanks
    ("body_mid", "#3A3AAA", False),    # between (invented step)
    ("body_light", "#4A4AC8", False),  # crown, back, shoulders
    ("feather", "#231D5C", False),     # flight and tail feathers (sampled from picture 1)
    ("feather_b", "#2E2878", False),   # every second feather, so the layers read (invented)
    ("tip", "#42C5F8", True),          # cyan feather tips
    ("pouch", "#FF9B50", True),        # throat pouch
    ("pouch_mid", "#FFB66C", True),
    ("pouch_hi", "#FFD08A", True),     # its fullest curve
    ("bill", "#E2D6F4", False),
    ("bill_shade", "#BDAEDD", False),  # underside of the bill (invented)
    ("eye", "#FF2AFC", False),
    ("eye_hi", "#FFC4FE", False),      # one glint (invented)
    ("tongue", "#F0B8E0", False),
    ("leg", "#3F3CA6", False),
    ("perch", "#3A1E5E", False),       # a prop, not the animal
    ("pouch_deep", "#A4541E", True),   # rust: the recess under each lifted throat scale (same hue, darker)
]

# --- sizes shared by both poses ---------------------------------------------------------------
HEAD_R = (22.0, 21.0, 22.0)
EYE_AT, EYE_R = (11.0, 5.0, 19.0), (8.0, 7.5, 5.5)
BILL_A, BILL_B, BILL_R = (14.0, -2.0), (27.0, -5.5), (11.0, 4.6)
TONGUE_BALL = 3.4
# The look card's tongue tip, painted on the sculpt past the bill. The rig (skewgaze_rig.py)
# leaves it off and draws its own rigged tongue, `tongue()`, which rests out past the bill's tip
# where the nub was (Wrysk 2026-12-10: "its not supposed to be tucked at rest").
TONGUE_NUB = True
# The rigged tongue at rest, along the bill's axis (from BILL_A towards BILL_B, design units):
# its root this far along (inside the bill), its ball's middle this far along (24: the nub's
# ball; the bill's rounded end reaches about 18 on the axis), and their radii.
TONGUE_ROOT_S, TONGUE_TIP_S = 2.0, 24.0
# The model holds the tongue this much further out than its rest, clear of the bill: the drawn
# model keeps one voxel a place, so a tongue part modelled inside the bill would be the bill's
# and would be missing once the tongue slid out. Every clip draws it back by this much.
TONGUE_BIND_S = 18.0
TONGUE_R, TONGUE_TIP_R = 1.4, 2.4
TIP_WING, TIP_TAIL = 3.0, 5.0     # cyan length before the rounded end
FEATHER_TH = 3.0


def rad(d):
    return math.radians(d)


def bands(v, mask, c, r, dorsal, feature, axes=None, hi=0.55, mid=0.05):
    """Body colour in three steps by how far the surface faces `dorsal`."""
    nd = v.ell_normal_dot(c, r, K.unit(dorsal), axes)
    v.paint(mask, "body_dark", feature)
    v.paint(mask & (nd > mid), "body_mid", feature)
    v.paint(mask & (nd > hi), "body_light", feature)


def feather(v, a, b, n, w0, w1, tip, k, feature):
    """One flat feather from `a` to `b`; the last `tip` fv and the rounded end are cyan."""
    m, s = v.slat(a, b, n, w0, w1, FEATHER_TH)
    L = float(np.linalg.norm(np.subtract(b, a)))
    v.paint(m, "feather_b" if k % 2 else "feather", feature)
    v.paint(m & (s > L - tip), "tip", feature + " cyan tips")


def head(v, c, dorsal):
    c = np.asarray(c, float)
    bands(v, v.ell(c, HEAD_R), c, HEAD_R, dorsal, "head")
    # the pale bill: a blunt cone, turned down a little
    a = c + (BILL_A[0], BILL_A[1], 0)
    b = c + (BILL_B[0], BILL_B[1], 0)
    m = v.cap(a, b, BILL_R[0], BILL_R[1])
    slope = (BILL_B[1] - BILL_A[1]) / (BILL_B[0] - BILL_A[0])
    under = v.Y < (a[1] - 3.0 + slope * (v.X - a[0]))
    v.paint(m, "bill", "bill")
    v.paint(m & under, "bill_shade", "bill")
    # the tongue's tip: a short stalk and a ball
    if TONGUE_NUB:
        v.paint(v.cap(c + (26, -8, 0), c + (34, -10.5, 0), 1.6), "tongue", "tongue")
        v.paint(v.ell(c + (36.5, -11, 0), (TONGUE_BALL,) * 3), "tongue", "tongue")
    for sz in (-1, 1):
        e = c + (EYE_AT[0], EYE_AT[1], sz * EYE_AT[2])
        v.paint(v.ell(e, EYE_R), "eye", "eyes")
        v.paint(v.ell(e + (2.5, 3.0, sz * 4.0), (2.6, 2.6, 2.2)), "eye_hi", "eyes")


def tongue_axis(c):
    """The bill's middle line: its base and unit direction (design units, head centre `c`)."""
    a = np.asarray(c, float) + (BILL_A[0], BILL_A[1], 0.0)
    d = np.array((BILL_B[0] - BILL_A[0], BILL_B[1] - BILL_A[1], 0.0))
    return a, d / np.linalg.norm(d)


def tongue(v, c):
    """The rigged tongue as modelled: a slim stalk along the bill's middle line ending in the
    look card's ball, in the tongue colour, `TONGUE_BIND_S` further out than it rests."""
    a, d = tongue_axis(c)
    a = a + TONGUE_BIND_S * d
    v.paint(v.cap(a + TONGUE_ROOT_S * d, a + (TONGUE_TIP_S - TONGUE_TIP_R) * d, TONGUE_R, 0.85 * TONGUE_R), "tongue", "tongue")
    v.paint(v.ell(a + TONGUE_TIP_S * d, (TONGUE_TIP_R,) * 3), "tongue", "tongue")


# --- the throat ---------------------------------------------------------------------------------
# One oblong teardrop of orange plumage (owner, 2026-12-04: "one oblong piece", "the tapered point
# end going into the body", "that wedged scales look, although these would be soft more like
# feathers"; the scales after concept picture J, /build/scratch/BIRD/r4/gpt-r7-slat-throat-crochet-1.png,
# and the crochet photo). A round bulb at `c0` (under the bill) narrows along a straight axis to
# a sharp point at `tip`, which lies just under the breast's surface. Its skin is rows of raised
# shingle scales: each row half a scale across from the last, each scale a pointed wedge whose
# free lower edge is lifted off the row beneath. Lengths are design units (x SCALE = voxels).
TAPER = (2.2, 1.3)     # the tail's radius is depth * (1 - (t / L) ** a) ** b: a keeps the bulb full, b > 1 draws the end out to a sharp point
SCALE_PITCH = 6.4      # from one row's free edges to the next, along the piece (7.7 voxels)
SCALE_WIDTH = 9.4      # across one scale (11.3 voxels): wider than long, a shingle
SCALE_LIFT = 2.5       # the free edge's height over the surface beneath it (3 voxels)
LIFT_SMALL = (7.0, 0.5)  # where the piece is thinner than this radius the lift shrinks, to this share at least
LIFT_CURL = 1.6        # the scale's face curls up toward its free edge (1 = a flat ramp)
LIFT_SEAM = (0.5, 3.0)   # the scales lie flat where the piece meets the body: no lift this near the blue, full lift this much further
LIFT_CHIN = 1.0        # and under the bill: no lift above this latitude of the bulb (radians), full one row lower
EDGE_P = 1.35          # the free edge's outline: 1 a straight-sided wedge, 2 a half round
SOFT = (0.72, 0.9)     # a rounded lip: the outermost 0.9 of a scale stands at 72 % and rises to full
RIM = (2.0, 0.7)       # the pale crescent on the lifted edge: this deep at the scale's point, this at its sides
RIM_MID = 0.9          # the middle tone's band behind it
SHADE = (1.5, 0.8)     # rust on the surface this near under an edge that stands this far above it
TIP_TUCK = 0.4         # the last scale's free edge stops this short of the point
LAP, LAP_SEAM, LAP_OUT, LAP_IN = 0.8, 1.6, 5.0, 4.0   # the blue plumage lapping over the piece's edge


def _ellipsoid(X, Y, Z, c, r, axes, dorsal):
    """About the distance outside an ellipsoid (negative inside), and its outward normal dotted
    with `dorsal`, at every cell."""
    axes = axes or [(1.0, 0.0, 0.0), (0.0, 1.0, 0.0), (0.0, 0.0, 1.0)]
    d = (X - c[0], Y - c[1], Z - c[2])
    rho2, g = 0.0, [0.0, 0.0, 0.0]
    for k in range(3):
        a = axes[k]
        q = a[0] * d[0] + a[1] * d[1] + a[2] * d[2]
        rho2 = rho2 + (q / r[k]) ** 2
        for i in range(3):
            g[i] = g[i] + a[i] * q / r[k] ** 2
    rho = np.sqrt(rho2)
    gn = np.sqrt(g[0] ** 2 + g[1] ** 2 + g[2] ** 2) + 1e-9
    dorsal = K.unit(dorsal)
    return (rho - 1.0) * rho / gn, (g[0] * dorsal[0] + g[1] * dorsal[1] + g[2] * dorsal[2]) / gn


def throat(v, c0, tip, depth, half_width, ahead, out, skins):
    """The scaled teardrop. `depth` is the bulb's radius in the bird's middle plane,
    `half_width` its radius to the side and `ahead` its length from `c0` away from the point
    (the hidden end under the bill); `out` points away from the body; `skins` are the
    ellipsoids (centre, radii, axes, dorsal) whose blue plumage laps over the piece's edge.
    Only empty cells are painted, so nothing already built changes."""
    c0, tip = np.asarray(c0, float), np.asarray(tip, float)
    A = tip - c0
    L = float(np.linalg.norm(A))
    A = A / L
    out = np.asarray(out, float)
    N = K.unit(out - (out @ A) * A)
    kz = depth / half_width
    reach = max(depth, half_width) + SCALE_LIFT + LAP_OUT + 2.0
    lo, hi = np.minimum(c0, tip) - reach, np.maximum(c0, tip) + reach
    sl = []
    for a, ax in enumerate((v.X.ravel(), v.Y.ravel(), v.Z.ravel())):
        idx = np.nonzero((ax >= lo[a]) & (ax <= hi[a]))[0]
        sl.append(slice(int(idx[0]), int(idx[-1]) + 1))
    sl = tuple(sl)
    X, Y, Z = v.X[sl[0]], v.Y[:, sl[1]], v.Z[:, :, sl[2]]

    # the piece's own frame: t along the axis from the bulb's centre, n outward, z to the side
    t = (X - c0[0]) * A[0] + (Y - c0[1]) * A[1]
    n = (X - c0[0]) * N[0] + (Y - c0[1]) * N[1]
    zz = Z - c0[2]
    rr = np.sqrt(n ** 2 + (kz * zz) ** 2) + 1e-6
    phi = np.arctan2(kz * zz, n)                       # around the axis, 0 at the front
    side2 = n ** 2 + kz ** 4 * zz ** 2
    tau = np.clip(t / L, 0.0, 1.0)
    ta, tb = TAPER
    Rt = depth * (1.0 - tau ** ta) ** tb               # the tail's radius
    dR = -depth * tb * (1.0 - tau ** ta) ** (tb - 1.0) * ta * tau ** (ta - 1.0) / L
    d_tail = (rr - Rt) / np.sqrt(dR ** 2 + side2 / rr ** 2)
    d_tail = np.where(t > L, np.sqrt((t - L) ** 2 + n ** 2 + zz ** 2), d_tail)
    tc = t * depth / ahead                             # the bulb's upper half: a (squashed) ball
    ln = np.sqrt(tc ** 2 + rr ** 2)
    d_cap = (ln - depth) * ln / np.sqrt((tc * depth / ahead) ** 2 + side2)
    base = np.where(t < 0, d_cap, d_tail)              # distance outside the smooth teardrop

    # where on the skin: m along it (0 at the bulb's widest ring, growing toward the point) and
    # w around it from the front's middle line, both real lengths
    ts = np.linspace(0.0, L, 513)
    dRs = -depth * tb * (1.0 - (ts / L) ** ta) ** (tb - 1.0) * ta * (ts / L) ** (ta - 1.0) / L
    ds = np.sqrt(1.0 + dRs ** 2)
    Ms = np.concatenate([[0.0], np.cumsum(0.5 * (ds[1:] + ds[:-1]) * (ts[1] - ts[0]))])
    lat = np.arctan2(-tc, rr)                          # up the bulb from its widest ring
    m = np.where(t < 0, -0.5 * (depth + ahead) * lat, np.interp(t, ts, Ms))
    ring = np.where(t < 0, depth * rr / ln, Rt)
    ph = np.linspace(0.0, math.pi, 721)
    dw = np.sqrt((np.cos(ph) / kz) ** 2 + np.sin(ph) ** 2)
    Ws = np.concatenate([[0.0], np.cumsum(0.5 * (dw[1:] + dw[:-1]) * (ph[1] - ph[0]))])
    w = ring * np.sign(phi) * np.interp(np.abs(phi), ph, Ws)

    shape = np.broadcast(base, w).shape
    dist, nd = None, None                              # the nearest of the body and head: how far outside it
    for c, r, axes, dorsal in skins:
        d1, n1 = _ellipsoid(X, Y, Z, c, r, axes, dorsal)
        d1, n1 = np.broadcast_to(d1, shape), np.broadcast_to(n1, shape)
        if dist is None:
            dist, nd = d1, n1
        else:
            nd = np.where(d1 < dist, n1, nd)
            dist = np.minimum(d1, dist)
    lift = SCALE_LIFT * np.clip(ring / LIFT_SMALL[0], LIFT_SMALL[1], 1.0)
    lift = lift * np.clip((dist - LIFT_SEAM[0]) / LIFT_SEAM[1], 0.0, 1.0)
    lift = lift * np.where(t < 0, np.clip((LIFT_CHIN - lat) * 0.5 * (depth + ahead) / SCALE_PITCH, 0.0, 1.0), 1.0)
    top = np.zeros(shape, np.float32)                  # the scales' surface over the smooth teardrop
    rim = np.full(shape, 99.0, np.float32)             # how far up its scale a cell is from the free edge
    mid = np.zeros(shape, np.float32)                  # 1 on its scale's middle line, 0 at its sides
    rows = []
    j = 0
    while True:
        mj = Ms[-1] - TIP_TUCK - j * SCALE_PITCH       # this row's free edges; the last row is one scale on the point
        if mj < -0.5 * (depth + ahead) * math.pi / 2 - SCALE_PITCH:
            break
        col = w / SCALE_WIDTH - 0.5 * (j % 2)
        u = np.clip(np.abs(col - np.round(col)) * 2.0, 0.0, 1.0)     # 0 the scale's middle, 1 its side
        vv = (mj - m) / SCALE_PITCH                    # rows up the scale from its lowest point
        edge = 1.0 - (1.0 - u ** EDGE_P) ** (1.0 / EDGE_P)           # the free edge's outline
        e = (vv - edge) * SCALE_PITCH                  # inside the outline by this much
        soft = SOFT[0] + (1.0 - SOFT[0]) * np.clip(np.minimum(e, (1.0 - u) * SCALE_WIDTH / 2) / SOFT[1], 0.0, 1.0)
        hj = np.where(e >= 0, lift * np.clip(1.0 - vv / 2.0, 0.0, 1.0) ** LIFT_CURL * soft, 0.0)
        win = hj > top
        rim = np.where(win, e, rim)
        mid = np.where(win, 1.0 - u ** 2, mid)
        top = np.where(win, hj, top)
        rows.append((e, lift * np.clip(1.0 - edge / 2.0, 0.0, 1.0) ** LIFT_CURL))
        j += 1
    shade = np.zeros(shape, bool)                      # just under a lifted edge
    for e, edge_top in rows:
        shade |= (e < 0) & (e >= -SHADE[0]) & (edge_top - top >= SHADE[1])

    # the blue plumage: a thin layer over the body and head near the piece, thickest at its edge
    over = np.where(base <= 0, LAP + LAP_SEAM * np.clip(1.0 + base / LAP_IN, 0.0, 1.0) ** 2,
                    (LAP + LAP_SEAM) * np.clip(1.0 - base / LAP_OUT, 0.0, 1.0) ** 2)
    empty = v.g[sl] == 0
    lap = empty & (dist <= over)
    solid = empty & (base <= top) & ~lap

    def paint(mask, material, feature):
        full = np.zeros(v.g.shape, bool)
        full[sl] = mask
        v.paint(full, material, feature)

    under = top - base                                 # how far under the scales' surface
    skin = under <= 0.95
    paint(solid, "pouch", "throat pouch")
    crescent = RIM[1] + (RIM[0] - RIM[1]) * mid
    lifted = top >= 0.8                                # scales lying flat at the seam get no pale edge
    paint(solid & skin & lifted & (rim <= crescent + RIM_MID), "pouch_mid", "throat pouch")
    paint(solid & skin & lifted & (rim <= crescent), "pouch_hi", "throat pouch")
    paint(solid & ((skin & shade) | (~skin & (base > 0.15))), "pouch_deep", "throat pouch")
    paint(lap, "body_dark", "throat edge plumage")
    paint(lap & (nd > 0.05), "body_mid", "throat edge plumage")
    paint(lap & (nd > 0.55), "body_light", "throat edge plumage")
    return {"length": L, "rows_all": j}


# --- perched -----------------------------------------------------------------------------------
# Upright on a perch whose top is y = 0 under the feet; the throat a scaled teardrop from under
# the bill to the middle of the breast; the wings folded against the sides; the tail hanging
# behind the perch.

def perched(with_perch=True):
    v = Vox((-48, -44, -50), (62, 102, 50), MATERIALS)
    px, pr = 2.0, 5.0                      # the perch: a round stick along z
    if with_perch:
        v.paint(v.cap((px, -pr, -46), (px, -pr, 46), pr), "perch", "perch")
    # legs and four-toed grasping feet
    for sz in (-1, 1):
        z0 = sz * 10.0
        v.paint(v.cap((-2, 16, z0), (px, 1.5, z0), 3.4, 2.6), "leg", "legs and feet")
        ring = pr + 1.4

        def at(deg, z):
            return (px + ring * math.cos(rad(deg)), -pr + ring * math.sin(rad(deg)), z)
        for dz in (-4.6, 0.0, 4.6):        # three toes over the front
            pts = [at(90, z0), at(50, z0 + dz), at(10, z0 + dz), at(-28, z0 + dz)]
            for p, q in zip(pts, pts[1:]):
                v.paint(v.cap(p, q, 1.8), "leg", "legs and feet")
        pts = [at(90, z0), at(132, z0), at(172, z0), at(205, z0)]   # one behind
        for p, q in zip(pts, pts[1:]):
            v.paint(v.cap(p, q, 1.8), "leg", "legs and feet")
    # tail: three feathers side by side, down behind the perch
    for k, (zr, zt, back) in enumerate(((-4.0, -9.0, 0.0), (4.0, 9.0, 0.0), (0.0, 0.0, -1.5))):
        feather(v, (-15 + back, 10, zr), (-22.5 + back, -29, zt), (1, 0, 0), 7.0, 10.0, TIP_TAIL, k, "tail")
    # the deep chest, leaning forward 22 degrees at the top
    lean = rad(22)
    axes = [(math.sin(lean), math.cos(lean), 0.0), (math.cos(lean), -math.sin(lean), 0.0), (0.0, 0.0, 1.0)]
    bc, br = (-3.0, 36.0, 0.0), (33.0, 24.0, 25.0)
    bands(v, v.ell(bc, br, axes), bc, br, (-0.6, 0.8, 0.0), "body", axes)
    # folded wings: six flight feathers a side lying over each other, tips stepping down the flank
    lengths = [26, 33, 40, 47, 53, 58]
    for sz in (-1, 1):
        for k in reversed(range(len(lengths))):   # the longest underneath, each shorter one over it
            L = lengths[k]
            a = rad(4 + 7 * k)             # from straight down, toward the back
            out = 0.5 * (len(lengths) - 1 - k)
            root = (2.0, 60.0, sz * (25.0 + out))
            tip = (2.0 - L * math.sin(a), 60.0 - L * math.cos(a), sz * (26.0 - 6.0 * L / 58 + out))
            feather(v, root, tip, (0, 0, 1), 5.0, 7.5, TIP_WING, k, "wings")
        # the blue coverts over the feathers' roots, and the shoulder
        t = rad(22)
        cax = [(-math.sin(t), -math.cos(t), 0.0), (math.cos(t), -math.sin(t), 0.0), (0.0, 0.0, 1.0)]
        v.paint(v.ell((-1.5, 52.0, sz * 25.0), (12.0, 10.0, 5.5), cax), "body_mid", "wing coverts")
        v.paint(v.ell((1.0, 59.0, sz * 23.0), (9.0, 8.0, 6.5)), "body_light", "wing coverts")
    hc = (9.0, 76.0, 0.0)
    throat(v, (23.0, 52.5, 0.0), (15.5, 21.5, 0.0), 15.5, 14.0, 15.5, (1.0, 0.0, 0.0),
           [(bc, br, axes, (-0.6, 0.8, 0.0)), (hc, HEAD_R, None, (-0.25, 1.0, 0.0))])
    head(v, hc, (-0.25, 1.0, 0.0))
    return v


# --- flying ------------------------------------------------------------------------------------
# Level, wings spread flat. Span 3 game voxels (192 fv), length about 2 (bill to tail tips).

def flying():
    v = Vox((-66, -28, -102), (78, 32, 102), MATERIALS)
    # tail: three feathers, the middle one on top
    for k, (deg, zr, up) in enumerate(((-12, -4.0, 0.0), (12, 4.0, 0.0), (0, 0.0, 1.0))):
        root = (-30.0, 2.0 + up, zr)
        tip = (-30.0 - 24 * math.cos(rad(deg)), 2.0 + up, zr + 24 * math.sin(rad(deg)))
        feather(v, root, tip, (0, 1, 0), 7.0, 11.0, TIP_TAIL, k, "tail")
    # tucked feet
    for sz in (-1, 1):
        v.paint(v.cap((-8, -14, sz * 8.0), (-19, -17.5, sz * 8.0), 3.0, 2.4), "leg", "legs and feet")
        v.paint(v.ell((-21, -18, sz * 8.0), (3.6, 3.0, 4.2)), "leg", "legs and feet")
    bc, br = (-6.0, 0.0, 0.0), (32.0, 19.0, 22.0)
    bands(v, v.ell(bc, br), bc, br, (0, 1, 0), "body")
    v.paint(v.ell((-31.0, 2.5, 0.0), (10.0, 5.0, 9.0)), "body_mid", "body")   # rump over the tail's roots
    # wings: seven flight feathers a side, each lying over the one in front, a scalloped cyan edge; two rows of blue coverts on top
    lengths = [66, 72, 72, 68, 60, 50, 39]
    for sz in (-1, 1):
        root = np.array((4.0, 6.0, sz * 18.0))
        for k, L in enumerate(lengths):
            t = rad(12 * k)                # from straight out to the side, toward the back
            d = np.array((-math.sin(t), 0.0, sz * math.cos(t)))
            lift = np.array((0.0, float(k % 2), 0.0))
            feather(v, root + lift, root + lift + L * d, (0, 1, 0), 8.0, 15.5, TIP_WING, k, "wings")
        for share, w1, lift, mat in ((0.5, 15.0, 1.6, "body_mid"), (0.28, 13.0, 2.8, "body_light")):
            for k, L in enumerate(lengths):
                t = rad(12 * k)
                d = np.array((-math.sin(t), 0.0, sz * math.cos(t)))
                up = np.array((0.0, lift, 0.0))
                m, _ = v.slat(root + up, root + up + share * L * d, (0, 1, 0), 8.0, w1, FEATHER_TH)
                v.paint(m, mat, "wing coverts")
        v.paint(v.ell((4.0, 6.5, sz * 20.0), (14.0, 6.5, 10.0)), "body_light", "wing coverts")
    # the throat: the same teardrop along the underside of the neck and breast, its point toward
    # the tail; wide and flatter in flight, so it shows past the neck from above
    hc = (26.0, 4.0, 0.0)
    # (its depth is set so the scales' lowest edge is where the ball's was: the model's height is unchanged)
    throat(v, (17.0, -8.5, 0.0), (-13.0, -18.4, 0.0), 9.0, 25.0, 14.0, (0.0, -1.0, 0.0),
           [(bc, br, None, (0, 1, 0)), (hc, HEAD_R, None, (0, 1, 0))])
    head(v, hc, (0, 1, 0))
    # the anchor: the lowest voxel's underside is y = 0
    lo, _ = v.bounds()
    v.lo[1] -= lo[1]
    return v


# --- the committed bellwing (125 mm, 12 cells), for the game-size comparison --------------------
BELLWING_COAT = [("a_main", "#5E1764", False), ("a_membrane", "#A580F2", False), ("a_glow", "#5ABCEF", False),
                 ("a_limb", "#9C547D", False), ("a_tendril", "#EEB4A7", False), ("magenta", "#C0099E", False)]


def bellwing():
    cells = K.cvm_cells(os.path.join(REPO, "assets/voxel-models/125/bellwing.cvm"))
    pts = [(k[3], k[4], k[5], v[0]) for k, v in cells.items() if k[:3] == (0, 0, "full")]
    lo = np.array([min(p[a] for p in pts) for a in range(3)])
    hi = np.array([max(p[a] for p in pts) for a in range(3)]) + 1
    g = np.zeros(hi - lo, np.uint8)
    names = [m[0] for m in BELLWING_COAT]
    for x, y, z, mat in pts:
        g[x - lo[0], y - lo[1], z - lo[2]] = names.index(mat) + 1
    return g, lo, len(pts)


def report(v, skip=()):
    lo, hi = v.bounds(skip)
    size = [hi[a] - lo[a] for a in range(3)]
    return {"lo": lo, "hi": hi, "size_fv_xyz": size, "size_cm_xyz": [round(s * VOXEL_M * 100, 1) for s in size],
            "voxels": int((v.g > 0).sum()), "features": v.feature_counts(), "materials": v.material_counts(),
            "pieces": v.loose()}


def main():
    os.makedirs(WORK, exist_ok=True)
    stats = {"voxel_m": VOXEL_M, "per_world": PER_WORLD, "scale": SCALE}
    sw, sp, sh = SCALE_WIDTH * SCALE, SCALE_PITCH * SCALE, SCALE_LIFT * SCALE
    stats["throat"] = {"scale_width_fv": sw, "row_pitch_fv": sp, "lift_fv": sh,
                       "line": f"Scales {sw:.0f} voxels across in rows {sp:.0f} voxels apart, "
                               f"free edges lifted {sh:.0f} voxels ({sh * VOXEL_M * 1000:.0f} mm)."}
    models = {"perched": perched(True), "flying": flying(), "perched-bare": perched(False)}
    for pose, v in models.items():
        deliver = pose != "perched-bare"
        path = os.path.join(HERE if deliver else WORK, f"{LABEL}-{pose}.glb")
        info = K.write_glb(path, v.g, v.lo, VOXEL_M, MATERIALS, f"{LABEL}-{pose}")
        stats[pose] = report(v, skip=("perch",)) | {"glb": info}
        print(pose, json.dumps(stats[pose]), flush=True)
        if pose != "perched":
            for edge in (16, 32):       # the chain's levels of 31.25 mm and 62.5 mm
                g, lo = K.level(v.g, v.lo, edge)
                K.write_glb(os.path.join(WORK, f"{LABEL}-{pose}-level{edge}.glb"), g, lo, edge * VOXEL_M,
                            MATERIALS, f"{LABEL}-{pose}-level{edge}")
                stats[pose][f"level{edge}_voxels"] = int((g > 0).sum())
    try:
        g, lo, n = bellwing()
        K.write_glb(os.path.join(WORK, "bellwing-125.glb"), g, lo, K.WORLD_M, BELLWING_COAT, "bellwing-125")
        stats["bellwing"] = {"cells": n, "size_cells_xyz": list(g.shape)}
    except Exception as e:  # the comparison is optional
        stats["bellwing"] = {"error": repr(e)}
    print("bellwing", stats["bellwing"])
    with open(os.path.join(WORK, "stats.json"), "w") as fh:
        json.dump(stats, fh, indent=1)


if __name__ == "__main__":
    main()
