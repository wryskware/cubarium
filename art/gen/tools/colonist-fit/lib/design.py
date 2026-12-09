"""The cartographer's shirt, trousers, coat and boots, made directly on a body the way a person fitting them would: every
edge set in that body's own space (heights from its landmarks, sleeve ends from its elbow joints, the coat's opening
and the skirt's hang in cells), not from the body address. lib/fit.py lifts what this makes on the man and generates it
onto other bodies; made here on the woman and the heavy body, it is the hand-fitted reference to compare with.

Colours and shapes are from art/gen/runs/colonist-look-2026-12-07/r4/cartographer-m-*.png (round 4): a cream knit
shirt, grey-brown trousers with a turned cuff at the ankle, a teal coat to the knee, open at the front, with a cream
stand-up collar, cream front edges, cream hem band and cream sleeve cuffs; and his boots (Wrysk 2026-12-09, card
20261209-jzg24 C): dark plum, a chunky sole with orange caps at toe and heel, a cream vamp with plum lace bars and a
plum toe, a cream band round the ankle, a strap with an orange buckle at the front, an orange-brown top, worn under
the trouser cuffs. Left out (later packages): the scarf, straps, pouches, gloves, goggles and held things, and the
coat's shoulder patches.

How the boots meet the ground: the sole is one row of cells under the foot (y = -1), sunk into the ground. The rig and
its clips are the bare body's (the colonist-body tool's install checks it), so the walk's feet stay planted where they
were and the colonist stands at the same height; only the sole's bottom row, 3.9 mm, is under the ground's top, and
it shows when a foot lifts.

A garment is a dict of cell arrays over the body's grid: idx (grid indices), mat (MATERIALS index + 1), tag (lib/fvx.py
SHELL or FREE + part), bone (the skin voxel's bone for a shell cell, the part's bone for a free one). Shell cells are
grown cells (lib/address.py Layers) within the garment's thickness; free parts are drawn row by row.
"""
import numpy as np
from scipy import ndimage
from scipy.spatial import ConvexHull

import address as A
import fvx

MATERIALS = ['shirt-knit', 'trousers', 'trousers-cuff', 'coat', 'coat-trim',
             'boot', 'boot-sole', 'boot-orange', 'boot-cream', 'boot-strap', 'boot-top']
PALETTE = {'shirt-knit': 'e3bb93', 'trousers': '5f4740', 'trousers-cuff': '76584d', 'coat': '2b6f70',
           'coat-trim': 'f2d0a6',
           'boot': '4a2c3e', 'boot-sole': '3a2230', 'boot-orange': 'd9692e', 'boot-cream': 'ebc596',
           'boot-strap': '553d45', 'boot-top': '9a4524'}
M = {n: i + 1 for i, n in enumerate(MATERIALS)}
# Stacking order (choice 6 A: each garment measured from the skin, the outer one wins).
# The boots go on under the trousers, so the trousers' cuff (5 layers) stands over the boots' top (3).
STACK = ['shirt', 'boots', 'trousers', 'coat']
# Thicknesses in layers (one layer one fine voxel, 3.9 mm).
SHIRT, TROUSERS, CUFF, COAT, COAT_CUFF, SKIRT, COLLAR = 2, 3, 5, 4, 6, 4, 4
# The boots: 4 layers round the foot (y under BOOT_FOOT_TOP), 3 up the ankle, to 3 rows above the trousers' hem.
BOOT_FOOT, BOOT_SHAFT, BOOT_FOOT_TOP = 4, 3, 9
# The free parts: garment, part number, bone, anchor (at the back of the body), girth (where a part that wraps the
# body measures it: the hips at the hip joints, the neck along its bone), what it scales along its bone by, and whether
# what it covers (shells on those bones are cut where they would stand out through it: the skirt over the hips and
# legs, not the sleeves hanging beside it; not the collar, which stands up beside the coat's shoulders).
FREE_PARTS = [
    dict(garment='coat', part=0, name='skirt', bone='pelvis', anchor='skirt-top', wraps=True, girth='hips',
         along='thigh', covers=('pelvis', 'spine', 'leg.')),
    dict(garment='coat', part=1, name='collar', bone='neck', anchor='neck-base', wraps=True, girth='neck', along=None,
         covers=()),
]


def girth(body, fr, spec):
    """A wrapping part's girth on `body` (lib/address.py girth): the hips (pelvis and thighs within 3 rows of the
    hip joints) or the neck (between its joint and the head's)."""
    k = _ix(body, spec['bone'])
    if spec['girth'] == 'hips':
        y = np.mean([body.J[_ix(body, f'leg.upper.{s}')][1] for s in 'RL'])
        return A.girth(body, fr, k, [k] + [_ix(body, n) for n in _sides('leg.upper.*')], y - 3, y + 3)
    y0, y1 = body.J[_ix(body, 'neck')][1], body.J[_ix(body, 'head')][1]
    return A.girth(body, fr, k, [k], y0, y1)


def _ix(body, n):
    return body.names.index(n)


def _sides(name):
    return [name.replace('*', s) for s in 'RL']


def landmarks(body):
    """The heights and joints a tailor would measure on this body (cells)."""
    lm = dict(body.landmarks)
    J = body.J
    lm['skirt_top'] = lm['hip'] + 2           # the coat's shell ends here and its skirt hangs from here
    lm['hem'] = lm['knee'] + 3                # the coat to the knee
    lm['shirt_hem'] = lm['hip'] + .35 * (lm['waist'] - lm['hip'])   # tucked in under the trousers
    lm['trouser_top'] = lm['waist'] - 4
    lm['ankle_hem'] = 21 * body.scale         # trousers to the ankle: 8 cm above the ground
    lm['xc'] = float(J[_ix(body, 'chest')][0])
    return lm


def _along(p, body, joint, child):
    o = body.J[_ix(body, joint)]
    v = body.J[_ix(body, child)] - o
    L = np.linalg.norm(v)
    return (p - o) @ (v / L), L


def shells(body, layers):
    """The shell parts of the three garments on this body: name -> (rows of `layers`, material per row)."""
    lm = landmarks(body)
    P = body.centres(layers.idx)
    x, y, z = P.T
    names = np.array(body.names + ['?'] * (256 - len(body.names)))
    bn = names[layers.bone]
    L = layers.layer
    xc = lm['xc']
    # The trunk by its bones, with the thighs' tops where they come up into the hips.
    trunk = np.isin(bn, ['pelvis', 'spine', 'chest']) | (np.isin(bn, _sides('leg.upper.*')) & (y >= lm['crotch'] + 8))
    out = {}

    # Shirt: trunk from the tucked hem to a crew neck, sleeves to 6 cells above the elbow.
    neckline = lm['neck'] - 1 - 5 * np.clip((x - xc) / 9, 0, 1)
    sleeve = np.zeros(len(P), bool)
    for s in 'RL':
        a, Lu = _along(P, body, f'arm.upper.{s}', f'arm.lower.{s}')
        sleeve |= (bn == f'arm.upper.{s}') & (a <= Lu - 6)
    m = ((trunk & (y >= lm['shirt_hem']) & (y < neckline)) | sleeve) & (L <= SHIRT)
    out['shirt'] = (np.flatnonzero(m), np.full(m.sum(), M['shirt-knit'], np.uint8))

    # Trousers: from 4 cells under the waist to the ankle, a turned cuff 7 cells deep and 5 layers thick.
    legs = np.isin(bn, ['pelvis', 'spine'] + _sides('leg.upper.*') + _sides('leg.lower.*'))
    cuff = y < lm['ankle_hem'] + 7
    m = legs & (y < lm['trouser_top']) & (y >= lm['ankle_hem']) & (L <= np.where(cuff, CUFF, TROUSERS))
    out['trousers'] = (np.flatnonzero(m), np.where(cuff[m], M['trousers-cuff'], M['trousers']).astype(np.uint8))

    # Coat: trunk from the skirt's top to the neck, open at the front; sleeves to 9 cells below the elbow, the last
    # 7 a cream cuff 6 layers thick; the opening's edges a cream band 3 cells wide.
    w = np.interp(y, [lm['skirt_top'], lm['waist'], (lm['waist'] + lm['shoulder']) / 2, lm['neck']], [11, 10, 9, 6])
    front = x - xc > 0
    opening = front & (np.abs(z) < w)
    edge = front & (np.abs(z) < w + 3)
    body_part = trunk & (y >= lm['skirt_top'] - 2) & (y < lm['neck'] - 1) & ~opening
    arm = np.zeros(len(P), bool)
    acuff = np.zeros(len(P), bool)
    for s in 'RL':
        arm |= bn == f'arm.upper.{s}'
        a, _ = _along(P, body, f'arm.lower.{s}', f'arm.hand.{s}')
        low = (bn == f'arm.lower.{s}') & (a <= 9)
        arm |= low
        acuff |= low & (a > 2)
    m = (body_part | arm) & (L <= np.where(acuff, COAT_CUFF, COAT))
    trim = (edge & body_part) | acuff
    out['coat'] = (np.flatnonzero(m), np.where(trim[m], M['coat-trim'], M['coat']).astype(np.uint8))
    out['boots'] = boots(body, layers, lm, P, bn)
    return out


def boots(body, layers, lm, P, bn):
    """The boots, a shell over each foot and the ankle up under the trousers' cuff. Heights in rows over the ground
    (the body's scale): the sole rows 0 to 2 and the one row under the foot, orange at the toe's last 5 cells and the
    heel's first 4; above it plum, the vamp in front of the ankle cream with two plum lace bars and a plum toe; a cream
    band at rows 10 and 11, the strap at rows 13 to 16 with an orange buckle 5 cells wide at the front, and the
    orange-brown top from row 18 (hidden under the cuff above row 21)."""
    x, y, z = P.T
    L = layers.layer
    g = lm['ground']
    h = (y - .5 - g) / body.scale                    # the cell's row over the ground (0 the row on it)
    mat = np.zeros(len(P), np.uint8)
    keep = np.zeros(len(P), bool)
    for s in 'RL':
        foot, shin = bn == f'leg.foot.{s}', bn == f'leg.lower.{s}'
        fc = body.centres(np.argwhere(body.bone == _ix(body, f'leg.foot.{s}')))
        toe, heel = fc[:, 0].max(), fc[:, 0].min()
        ank = body.centres(np.argwhere(body.bone == _ix(body, f'leg.lower.{s}')))
        ank = ank[ank[:, 1] < lm['ankle_hem']]
        front, zc = ank[:, 0].max(), ank[:, 2].mean()
        on = (foot | (shin & (y < lm['ankle_hem'] + 3))) & (h >= -1) & \
             (L <= np.where(h < BOOT_FOOT_TOP, BOOT_FOOT, BOOT_SHAFT))
        keep |= on
        rel = (x - heel) / body.scale                # cells from the heel
        tip = (toe - x) / body.scale                 # cells from the toe
        m = np.full(len(P), M['boot'], np.uint8)
        vamp = (x > front + 1) & (h >= 3)
        m[vamp] = M['boot-cream']
        lace = vamp & np.isin(np.floor((x - front) / body.scale).astype(int), [6, 7, 11, 12])
        m[lace | (vamp & (tip < 4))] = M['boot']
        m[(h >= 10) & (h < 12)] = M['boot-cream']
        strap = (h >= 13) & (h < 17)
        m[strap] = M['boot-strap']
        m[strap & (x > front) & (np.abs(z - zc) <= 2.5 * body.scale)] = M['boot-orange']
        m[h >= 18] = M['boot-top']
        sole = h < 3
        m[sole] = np.where(((tip < 5) | (rel < 4))[sole], M['boot-orange'], M['boot-sole'])
        mat[on] = m[on]
    return np.flatnonzero(keep), mat[keep]


def on_ground(body, garments):
    """The garments without any cell under the boots' sole row (one row under the ground): a generated sole follows the
    made-on body's address and may reach a row or two lower on another foot, deeper into the ground than the sole."""
    lowest = int(np.floor(body.landmarks['ground'])) - 1 - body.lo[1]
    out = {}
    for g, c in garments.items():
        keep = c['idx'][:, 1] >= lowest
        out[g] = {k: v[keep] for k, v in c.items()}
    return out


def _hull_fill(mask):
    """A 2-D mask's convex hull, filled (cell corners)."""
    pts = np.argwhere(mask)
    if len(pts) < 3:
        return mask.copy()
    corners = (pts[:, None, :] + np.array([[0, 0], [0, 1], [1, 0], [1, 1]])[None]).reshape(-1, 2)
    h = ConvexHull(corners)
    g = np.stack(np.meshgrid(*[np.arange(n) + .5 for n in mask.shape], indexing='ij'), -1)
    return np.all(g @ h.equations[:, :2].T + h.equations[:, 2] <= 1e-9, axis=-1)


def skirt(body, lm=None):
    """The coat's skirt, a free part on the pelvis: from 4 rows above the shell's bottom to the knee, hanging from the
    hips' outline (the union of everything below the hips seen from above), a ring 4 cells thick whose inside stands
    1 cell off it at the top and flares to 3.5 cells off at the sides and 7 at the front and back at the hem, so a stride
    clears it. Open at the front (the opening 11 cells each side of centre at the top, 17 at the hem); its front
    edges and its last 5 rows cream, and two cream seams down the back."""
    lm = lm or landmarks(body)
    lo = body.lo
    bones = [_ix(body, n) for n in ['pelvis'] + _sides('leg.upper.*') + _sides('leg.lower.*')]
    legmask = np.isin(body.bone, bones)
    top, hem = lm['skirt_top'] + 4, lm['hem']
    iy1 = int(np.ceil(top - lo[1]))
    iy0 = int(np.floor(hem - lo[1]))
    shadow = np.zeros((body.occ.shape[0], body.occ.shape[2]), bool)
    for iy in range(iy1 + 8, iy1, -1):          # the hips above the skirt's top shape its top too
        shadow |= legmask[:, iy, :]
    xs = np.arange(body.occ.shape[0]) + lo[0] + .5
    zs = np.arange(body.occ.shape[2]) + lo[2] + .5
    X, Z = np.meshgrid(xs, zs, indexing='ij')
    xc = lm['xc']
    cells, mats = [], []
    for iy in range(iy1, iy0 - 1, -1):
        y = iy + lo[1] + .5
        shadow |= legmask[:, iy, :]
        hull = _hull_fill(shadow)
        f = np.clip((top - y) / (top - hem), 0, 1)
        off_x, off_z = 1 + 6 * f, 1 + 2.5 * f
        d = ndimage.distance_transform_edt(~hull, sampling=(off_z / off_x, 1.0)) if f > 0 else \
            ndimage.distance_transform_edt(~hull)
        filled = d <= off_z
        ring = ~filled & (ndimage.distance_transform_edt(~filled) <= SKIRT)
        ws = 11 + 6 * f
        dx = X - xc
        ring &= ~((dx > 0) & (np.abs(Z) < ws))
        trim = ((dx > 0) & (np.abs(Z) < ws + 3)) | (y < hem + 5)
        zc = 4 + 9 * f
        trim |= (dx < -4) & (np.abs(np.abs(Z) - zc) < 1)
        ix, iz = np.nonzero(ring)
        cells.append(np.stack([ix, np.full(len(ix), iy), iz], 1))
        mats.append(np.where(trim[ix, iz], M['coat-trim'], M['coat']))
    return np.concatenate(cells), np.concatenate(mats).astype(np.uint8)


def collar(body, lm=None):
    """The coat's stand-up collar, a free part on the neck: a cream ring 4 cells thick round the neck, from 5 rows
    under the neck's base to 13 above it, standing 4 cells off the neck at its base and 6 at its top edge, open at
    the front in a V (4 cells each side of centre at the base, 8 at the top)."""
    lm = lm or landmarks(body)
    lo = body.lo
    nk = np.argwhere(body.bone == _ix(body, 'neck'))
    c = nk + lo + .5
    band = (c[:, 1] > lm['neck'] + 2) & (c[:, 1] < lm['neck'] + 7)
    cx, cz = (c[band, 0].max() + c[band, 0].min()) / 2, (c[band, 2].max() + c[band, 2].min()) / 2
    rx, rz = np.ptp(c[band, 0]) / 2 + .5, np.ptp(c[band, 2]) / 2 + .5
    y0, y1 = lm['neck'] - 5, lm['neck'] + 13
    xs = np.arange(body.occ.shape[0]) + lo[0] + .5
    zs = np.arange(body.occ.shape[2]) + lo[2] + .5
    X, Z = np.meshgrid(xs, zs, indexing='ij')
    cells = []
    for iy in range(int(np.floor(y0 - lo[1])), int(np.ceil(y1 - lo[1]))):
        y = iy + lo[1] + .5
        f = np.clip((y - y0) / (y1 - y0), 0, 1)
        ax, az = rx + 4 + 2 * f, rz + 4 + 2 * f
        r_in = ((X - cx) / ax) ** 2 + ((Z - cz) / az) ** 2
        r_out = ((X - cx) / (ax + COLLAR)) ** 2 + ((Z - cz) / (az + COLLAR)) ** 2
        ring = (r_in > 1) & (r_out <= 1) & ~((X - cx > 0) & (np.abs(Z - cz) < 4 + 4 * f))
        ix, iz = np.nonzero(ring)
        cells.append(np.stack([ix, np.full(len(ix), iy), iz], 1))
    idx = np.concatenate(cells)
    return idx, np.full(len(idx), M['coat-trim'], np.uint8)


def free_parts(body):
    """name -> (idx, mat, bone index) of each free part, without the cells inside the body."""
    lm = landmarks(body)
    out = {}
    for spec, (idx, mat) in zip(FREE_PARTS, (skirt(body, lm), collar(body, lm))):
        keep = ~body.occ[tuple(idx.T)]
        out[spec['name']] = (idx[keep], mat[keep], _ix(body, spec['bone']))
    return out


def anchors(body, fr):
    """Each free part's anchor address (bone, t, theta) on this body: the back of the body at the part's top."""
    lm = landmarks(body)
    out = {}
    for spec in FREE_PARTS:
        k = _ix(body, spec['bone'])
        o, u, f, s, L = fr[k]
        y = lm['skirt_top'] + 2 if spec['anchor'] == 'skirt-top' else lm['neck'] + 1
        out[spec['name']] = (k, float((y - o[1]) / L / u[1]), float(np.pi))
    return out


def garment_cells(body, layers, shell_parts, free):
    """Per garment: dict of idx, mat, tag, bone (cells outside the body)."""
    out = {}
    for g in STACK:
        rows, mat = shell_parts[g]
        idx = [layers.idx[rows]]; mats = [mat]
        tags = [np.full(len(rows), fvx.SHELL, np.uint8)]; bones = [layers.bone[rows]]
        for spec in FREE_PARTS:
            if spec['garment'] != g or spec['name'] not in free:
                continue
            fi, fm, fb = free[spec['name']]
            idx.append(fi); mats.append(fm)
            tags.append(np.full(len(fi), fvx.FREE + spec['part'], np.uint8)); bones.append(np.full(len(fi), fb, np.uint8))
        out[g] = dict(idx=np.concatenate(idx), mat=np.concatenate(mats), tag=np.concatenate(tags),
                      bone=np.concatenate(bones))
    return out
