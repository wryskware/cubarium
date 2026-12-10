"""Skin painting as data (SKIN-TONE, option C, Wrysk's pick 2026-12-08; /build/scratch/SKIN-TONE/notes.md): the
tones and the variation rules are skin-palette.json; this module turns a figure's skin voxels into one colour
each. Pure numpy.

Coordinates are world fine cells: x forward, y the figure's left, z up. Every region is a soft weight in [0, 1]
from the figure's own geometry and joints, never painted by hand, so the same rules fit both bodies."""
import json
import numpy as np
from pathlib import Path
import colour as C

def smooth(e0, e1, x):
    t = np.clip((np.asarray(x, float) - e0) / (e1 - e0), 0, 1)
    return t * t * (3 - 2 * t)


def bump(x, mid, half):
    return smooth(0, 1, 1 - np.abs(np.asarray(x, float) - mid) / half)


def hash3(cells, seed):
    c = np.asarray(cells, np.int64)
    h = (c[:, 0] * 73856093) ^ (c[:, 1] * 19349663) ^ (c[:, 2] * 83492791) ^ (seed * 2654435761)
    h = (h ^ (h >> 13)) * 1274126177
    h = h ^ (h >> 16)
    return ((h & 0xFFFFFF) / float(0xFFFFFF)) * 2 - 1   # uniform in [-1, 1]


def regions(f):
    """Soft region weights for one figure. f: dict of arrays over skin voxels (one entry a voxel face):
    cell (N,3), normal (N,3), bone (N,) names, part (N,) 'body'/'head', cavity (N,) solid fraction in a 7^3 box,
    joints {name: (3,) cells}."""
    cell = f['cell'].astype(float) + .5
    n = f['normal']
    bone = f['bone']
    J = f['joints']
    head = f['part'] == 'head'
    body = ~head
    w = {}
    w['face'] = head.astype(float)
    # Head landmarks from the head's own skin voxels around the head pivot.
    if head.any():
        hc = cell[head]
        H = J['head']
        top = hc[:, 2].max()
        front = hc[:, 0].max()
        side = np.abs(hc[:, 1] - H[1]).max()
        dz = cell[:, 2] - H[2]
        dx = front - cell[:, 0]                  # depth behind the face's most forward voxel
        dy = np.abs(cell[:, 1] - H[1])
        span = top - H[2]
        # Landmarks from the face's drawn features (eyes, brows, mouth: f['features'], cells): eye height is the
        # median of the upper features, the mouth the lowest.
        feat = f['features'] + .5
        fz = feat[:, 2]
        eye = np.median(fz[fz > np.percentile(fz, 40)])
        mouth = fz.min() + 1
        mid = (eye + mouth) / 2
        half = (eye - mouth) / 2
        line = head & (dy < 3) & (cell[:, 2] > mouth) & (cell[:, 2] < eye)
        tip = cell[line, 0].max()
        # Nose: the midline's forward voxels between the eyes and the mouth.
        w['nose'] = head * smooth(4, 2, dy) * bump(cell[:, 2], mid + .1 * half, .6 * half) * smooth(3.5, 1, tip - cell[:, 0])
        # Cheeks: forward-facing, off the midline, from below the eyes to the mouth corners.
        w['cheek'] = head * bump(dy, .58 * side, .30 * side) * bump(cell[:, 2], mid, 1.2 * half) \
            * smooth(.05, .5, n[:, 0]) * (cell[:, 0] > H[0])
        # Ears: the outermost voxels at the side of the head, from eye to mouth height, behind the face.
        w['ear'] = head * smooth(side - 4, side - 1.5, dy) * bump(cell[:, 2], mid, 2.2 * half) * smooth(6, 12, dx)
        print('LANDMARKS eye %.1f mouth %.1f nose tip x %.1f side %.1f pivot %s' % (eye, mouth, tip, side, H.round(1)))
        # Lips and chin keep the face's warmth; the forehead gets the face rule only.
    hands = np.char.startswith(bone.astype(str), 'arm.hand')
    w['hand'] = hands.astype(float)
    w['knuckle'] = np.zeros(len(cell))
    w['palm'] = np.zeros(len(cell))
    for s in 'RL':
        sel = bone == 'arm.hand.' + s
        if not sel.any():
            continue
        wrist = J['arm.hand.' + s]
        rel = cell[sel] - wrist
        tipd = np.linalg.norm(rel, axis=1)
        u = rel[np.argmax(tipd)] / tipd.max()
        t = (cell - wrist) @ u / tipd.max()
        # Toward the body's midline, square to the hand: the palm in the rest pose.
        m = np.array([0., -np.sign(wrist[1] - J['pelvis'][1]), 0.])
        m = m - u * (m @ u); m /= np.linalg.norm(m)
        cen = cell[sel].mean(axis=0)
        sm = (cell - cen) @ m
        half = np.abs(sm[sel]).max()
        side = (n @ m)
        palm = smooth(.15, .55, sm / half) * smooth(-.2, .5, side)
        back = smooth(.15, .55, -sm / half) * smooth(-.2, .5, -side)
        w['palm'] = np.maximum(w['palm'], sel * palm)
        w['knuckle'] = np.maximum(w['knuckle'], sel * back * np.maximum(bump(t, .56, .10), .6 * bump(t, .78, .07)))
    w['sole'] = np.zeros(len(cell))
    for s in 'RL':
        sel = bone == 'leg.foot.' + s
        if sel.any():
            low = cell[sel][:, 2].min()
            w['sole'] = np.maximum(w['sole'], sel * np.maximum(smooth(-.3, -.8, n[:, 2]), smooth(low + 2, low + .6, cell[:, 2])))
    # Elbows: the back of the arm about the elbow joint; knees: the front of the leg about the knee joint.
    w['elbow'] = np.zeros(len(cell))
    w['knee'] = np.zeros(len(cell))
    arm = np.char.startswith(bone.astype(str), 'arm.')
    leg = np.char.startswith(bone.astype(str), 'leg.')
    for s in 'RL':
        e = J['arm.lower.' + s]
        d = cell - e
        near = smooth(14, 9, np.hypot(d[:, 0], d[:, 1]))
        w['elbow'] = np.maximum(w['elbow'], body * arm * near * bump(d[:, 2], 0, 7) * smooth(0, -.5, n[:, 0]))
        k = J['leg.lower.' + s]
        d = cell - k
        near = smooth(18, 12, np.hypot(d[:, 0], d[:, 1]))
        w['knee'] = np.maximum(w['knee'], body * leg * near * bump(d[:, 2], 1, 9) * smooth(0, .5, n[:, 0]))
    w['crease'] = smooth(.55, .70, f['cavity'])
    w['shade'] = (f['kind'] == 'shade').astype(float)
    # The game colours a voxel, not a face: every face of a voxel takes the voxel's strongest weight.
    key = np.stack([f['cell'][:, 0], f['cell'][:, 1], f['cell'][:, 2], head], 1)
    _, inv = np.unique(key, axis=0, return_inverse=True)
    inv = inv.ravel()
    for k, v in w.items():
        m = np.zeros(inv.max() + 1)
        np.maximum.at(m, inv, v)
        w[k] = m[inv]
    return w


def paint(f, w, tone, rules):
    """CIELAB per voxel: the tone, plus each region's (dL, da, db) times its weight, plus value jitter."""
    lab = np.tile(np.asarray(tone, float), (len(f['cell']), 1))
    if not rules:
        lab += w['shade'][:, None] * np.array([-3., .5, 0.])
        return lab
    L0 = tone[0]
    for name, delta in rules.get('regions', {}).items():
        d = np.array(delta[:3], float)
        if len(delta) > 3:     # extra lightening for darker tones (palms and soles carry little melanin)
            d[0] += delta[3] * max(0., 66 - L0)
        lab += w[name][:, None] * d
    j = rules.get('jitter', {})
    cells = f['cell']
    lab[:, 0] += j.get('L', 0) * hash3(cells, 1)
    blot = (hash3(cells // 5, 2) + hash3((cells + 2) // 5, 3)) / 2
    lab[:, 0] += j.get('blotch_L', 0) * blot
    lab[:, 1] += j.get('blotch_a', 0) * (hash3(cells // 6, 4) + hash3((cells + 3) // 6, 5)) / 2
    sat = rules.get('chroma', 1.0)
    lab[:, 1:] *= sat
    return lab


def game_quantise(srgb8):
    """The game's palette step (fine_skin.rs `palette`): sRGB at the most bits (<= 6) a channel whose distinct
    colours fit 4096, each voxel taking its bin's middle."""
    for bits in range(6, 0, -1):
        k = srgb8.astype(int) >> (8 - bits)
        uniq = np.unique(k[:, 0] << 16 | k[:, 1] << 8 | k[:, 2])
        if len(uniq) <= 4096:
            mid = np.minimum((k << (8 - bits)) + ((1 << (8 - bits)) >> 1), 255)
            return mid, bits, len(uniq)
    raise AssertionError


def to_linear(lab, quantise=True):
    s = np.clip(np.round(C.to_srgb(C.lab_lin(lab)) * 255), 0, 255)
    info = None
    if quantise:
        s, bits, count = game_quantise(s)
        info = (bits, count)
    return C.to_lin(s / 255.0), info
