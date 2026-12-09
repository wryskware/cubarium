"""Lifting garments off the body they were made on and generating them onto another body
(design/colonist-pieces-plan-2026-12-07.md, section 2), stacking them (choice 6 A) and measuring the result.

Lift: grow the made-on body's skin 12 layers (lib/address.py Layers); every grown cell becomes a row of the table,
keyed by its skin voxel's bone, its layer and its own place along and round that bone, valued by what each garment
has there (a material, or nothing). Generate: grow the new body's skin the same way; every candidate cell asks the
table's nearest row with its bone and layer (the nearest column that reaches that layer) and takes its value. A step
along a bone is measured in the made-on bone's length and a step round it in that bone's typical skin radius, so both
are about one cell on the made-on body. Free parts are moved, not looked up: each is carried in its bone's frame from
the made-on skeleton to the new one, scaled across by the new girth over the old where it wraps (a part that wraps the
body) and along by the thigh's length (the skirt), then moved so its anchor sits on the new body's skin there.
"""
import numpy as np
from scipy import ndimage
from scipy.spatial import cKDTree

import address as A
import design as D

FAR = 6.0     # a candidate whose nearest row is further than this (cells) takes nothing


class Table:
    def __init__(self, body, layers, garments):
        """`garments`: design.garment_cells on `body` (idx in its grid)."""
        self.body = body
        self.scales = A.bone_scales(body, layers.fr)
        self.fr = layers.fr
        self.names = list(body.names)
        self.value = {}
        self.free = {}
        self.dropped = {}
        for g, c in garments.items():
            shell = c['tag'] == 0
            rows = layers.rows_of(c['idx'][shell])
            self.dropped[g] = int((rows < 0).sum())    # shell cells outside the 12 layers (none expected)
            v = np.zeros(len(layers.idx), np.uint8)
            v[rows[rows >= 0]] = c['mat'][shell][rows >= 0]
            self.value[g] = v
            for spec in D.FREE_PARTS:
                if spec['garment'] != g:
                    continue
                m = c['tag'] == 0x20 + spec['part']
                self.free[spec['name']] = (c['idx'][m], c['mat'][m], int(c['bone'][m][0]) if m.any() else None)
        self.anchor = D.anchors(body, layers.fr)
        self.girth = {s['name']: D.girth(body, layers.fr, s) for s in D.FREE_PARTS}
        self.trees = {}
        key = self._key(layers.bone, layers.t, layers.theta)
        order = np.lexsort((layers.layer, layers.bone))
        b, l = layers.bone[order], layers.layer[order]
        cut = np.flatnonzero((np.diff(b.astype(int)) != 0) | (np.diff(l) != 0)) + 1
        for grp in np.split(order, cut):
            k, L = int(layers.bone[grp[0]]), int(layers.layer[grp[0]])
            if k in self.fr:
                self.trees[(k, L)] = (cKDTree(key[grp]), grp)
        self.skin_tree = self._skin_trees(body)

    def _key(self, bone, t, th):
        Lk = np.array([self.scales.get(int(k), (1, 1))[0] for k in range(256)])
        Rk = np.array([self.scales.get(int(k), (1, 1))[1] for k in range(256)])
        return np.stack([t * Lk[bone], Rk[bone] * np.cos(th), Rk[bone] * np.sin(th)], 1)

    def _skin_trees(self, body):
        sk = np.argwhere(A.skin(body.occ))
        bones = body.bone[tuple(sk.T)]
        t, th = A.address(body.centres(sk), bones, self.fr)
        key = self._key(bones, t, th)
        out = {}
        for k in np.unique(bones):
            if int(k) in self.fr:
                m = np.flatnonzero(bones == k)
                out[int(k)] = (cKDTree(key[m]), sk[m])
        return out

    def lookup(self, layers):
        """For each grown cell of another body (its Layers, addressed on its own skeleton): the table row that
        answers it (-1 none)."""
        key = self._key(layers.bone, layers.t, layers.theta)
        ans = np.full(len(layers.idx), -1, np.int64)
        order = np.lexsort((layers.layer, layers.bone))
        b, l = layers.bone[order], layers.layer[order]
        cut = np.flatnonzero((np.diff(b.astype(int)) != 0) | (np.diff(l) != 0)) + 1
        for grp in np.split(order, cut):
            k, L = int(layers.bone[grp[0]]), int(layers.layer[grp[0]])
            if (k, L) not in self.trees:
                continue
            tree, rows = self.trees[(k, L)]
            d, i = tree.query(key[grp])
            ok = d <= FAR
            ans[grp[ok]] = rows[i[ok]]
        return ans

    def skin_spot(self, body, fr, k, t, th):
        """The skin voxel (grid index) of `body` nearest address (k, t, th)."""
        sk = np.argwhere(A.skin(body.occ))
        m = body.bone[tuple(sk.T)] == k
        sk = sk[m]
        tt, tth = A.address(body.centres(sk), np.full(len(sk), k), fr)
        key = self._key(np.full(len(sk), k), tt, tth)
        want = self._key(np.array([k]), np.array([t]), np.array([th]))[0]
        return sk[np.argmin(np.linalg.norm(key - want, axis=1))]


def generate(table, body, layers):
    """Every garment on `body`: name -> dict(idx, mat, tag, bone, layer, root) like design.garment_cells, plus the
    free parts' transforms."""
    ans = table.lookup(layers)
    out = {}
    info = {}
    for g in D.STACK:
        v = np.where(ans >= 0, table.value[g][np.maximum(ans, 0)], 0)
        rows = np.flatnonzero(v)
        parts = dict(idx=[layers.idx[rows]], mat=[v[rows]], tag=[np.zeros(len(rows), np.uint8)],
                     bone=[layers.bone[rows]])
        for spec in D.FREE_PARTS:
            if spec['garment'] != g:
                continue
            idx, mat, k, tf = free_part(table, body, layers.fr, spec)
            parts['idx'].append(idx); parts['mat'].append(mat)
            parts['tag'].append(np.full(len(idx), 0x20 + spec['part'], np.uint8))
            parts['bone'].append(np.full(len(idx), k, np.uint8))
            info[spec['name']] = tf
        out[g] = {k: np.concatenate(v) for k, v in parts.items()}
    return out, info


def free_part(table, body, fr, spec):
    """A free part moved onto `body` (grid indices of its cells there, materials, bone, and what was done)."""
    src = table.body
    idx, mat, k = table.free[spec['name']]
    o, u, f, s, L = table.fr[k]
    o2, u2, f2, s2, L2 = fr[k]
    _, t_a, th_a = table.anchor[spec['name']]
    if spec['wraps']:
        g0 = table.girth[spec['name']]
        g1 = D.girth(body, fr, spec)
        sf, ss = g1[0] / g0[0], g1[1] / g0[1]
    else:
        sf = ss = 1.0
    h = 1.0
    if spec['along'] == 'thigh':
        seg = lambda b, s_: np.mean([np.linalg.norm(b.J[b.names.index(f'leg.lower.{q}')] - b.J[b.names.index(f'leg.upper.{q}')])
                                     for q in 'RL'])
        h = seg(body, None) / seg(src, None)
    T = lambda p: o2 + np.outer((p - o) @ u * h, u2) + np.outer((p - o) @ f * sf, f2) + np.outer((p - o) @ s * ss, s2)
    a0 = src.centres(table.skin_spot(src, table.fr, k, t_a, th_a)[None])[0]
    a1 = body.centres(table.skin_spot(body, fr, k, t_a, th_a)[None])[0]
    delta = a1 - T(a0[None])[0]
    if src is body:
        delta = np.zeros(3)
    pts = src.centres(idx)
    q = T(pts) + delta
    lo = np.floor(q.min(0)).astype(int) - 2
    hi = np.ceil(q.max(0)).astype(int) + 2
    grid = np.stack(np.meshgrid(*[np.arange(a, b) + .5 for a, b in zip(lo, hi)], indexing='ij'), -1).reshape(-1, 3)
    r = grid - delta - o2
    p = o + np.outer(r @ u2 / h, u) + np.outer(r @ f2 / sf, f) + np.outer(r @ s2 / ss, s)
    cell = np.floor(p).astype(int) - src.lo
    part = np.zeros(src.occ.shape, np.uint8)
    part[tuple(idx.T)] = mat
    inside = np.all((cell >= 0) & (cell < src.occ.shape), axis=1)
    m = np.zeros(len(grid), np.uint8)
    m[inside] = part[tuple(cell[inside].T)]
    sel = m > 0
    tgt = np.floor(grid[sel]).astype(int) - body.lo
    ok = np.all((tgt >= 0) & (tgt < body.occ.shape), axis=1)
    tgt, mm = tgt[ok], m[sel][ok]
    keep = ~body.occ[tuple(tgt.T)]
    return tgt[keep], mm[keep], k, dict(across=(round(sf, 3), round(ss, 3)), along=round(h, 3),
                                        anchor_shift=np.round(delta, 2).tolist(), lost_outside=int((~ok).sum()))


def stack(body, layers, garments):
    """The garments worn together (choice 6 A): shells in STACK order, a cell two garments claim going to the outer
    one; inside an outer garment's cover nothing of an inner one stands further out than the outer does (it is cut);
    then the free parts over everything. Returns mat (u1 grid), owner (garment number + 1), bone (u1 grid), free (bool
    grid), and the cut count."""
    shape = body.occ.shape
    mat = np.zeros(shape, np.uint8)
    owner = np.zeros(shape, np.uint8)
    bone = np.full(shape, 255, np.uint8)
    free = np.zeros(shape, bool)
    layer = np.zeros(shape, np.int16)
    root_of = np.full(shape + (3,), -1, np.int32)
    rows_all = {}
    for gi, g in enumerate(D.STACK):
        c = garments[g]
        sh = c['tag'] == 0
        rows = layers.rows_of(c['idx'][sh])
        rows_all[g] = rows[rows >= 0]
    cut = 0
    # Cover of each garment: per skin voxel, the outermost layer it has there.
    flat = lambda r: np.ravel_multi_index(layers.root[r].T, shape)
    cover = {}
    for g in D.STACK:
        r = rows_all[g]
        cv = {}
        f_ = flat(r)
        top = np.zeros(int(np.prod(shape)), np.int16)
        np.maximum.at(top, f_, layers.layer[r])
        cover[g] = top
    for gi, g in enumerate(D.STACK):
        r = rows_all[g]
        f_ = flat(r)
        keep = np.ones(len(r), bool)
        for outer in D.STACK[gi + 1:]:
            ol = cover[outer][f_]
            keep &= ~((ol > 0) & (layers.layer[r] > ol))
        cut += int((~keep).sum())
        r = r[keep]
        t = tuple(layers.idx[r].T)
        c = garments[g]
        sh = c['tag'] == 0
        rows = layers.rows_of(c['idx'][sh])
        m_of_row = np.zeros(len(layers.idx), np.uint8)
        m_of_row[rows[rows >= 0]] = c['mat'][sh][rows >= 0]
        mat[t] = m_of_row[r]
        owner[t] = gi + 1
        bone[t] = layers.bone[r]
    for gi, g in enumerate(D.STACK):
        c = garments[g]
        fr_ = c['tag'] != 0
        t = tuple(c['idx'][fr_].T)
        mat[t] = c['mat'][fr_]
        owner[t] = gi + 1
        bone[t] = c['bone'][fr_]
        free[t] = True
    # A covering free part (the skirt): round its bone's axis, row by row, no shell cell on a bone it covers stands
    # further out than the part's inside does (128 directions a row), so nothing shows through it.
    fr = A.frames(body.J, body.names)
    shell_cells = (owner > 0) & ~free
    for gi, g in enumerate(D.STACK):
        c = garments[g]
        for spec in D.FREE_PARTS:
            if spec['garment'] != g or not spec['covers']:
                continue
            m = c['tag'] == 0x20 + spec['part']
            if not m.any():
                continue
            k = int(c['bone'][m][0])
            o, u, f, s, L = fr[k]
            def polar(idx):
                r = body.centres(idx) - o
                th = np.arctan2(r @ s, r @ f)
                b = (np.floor((th + np.pi) / (2 * np.pi) * 128).astype(int)) % 128
                return idx[:, 1] * 128 + b, np.hypot(r @ s, r @ f)
            key, rad = polar(c['idx'][m])
            inner = {}
            order = np.argsort(rad)[::-1]
            lut = dict(zip(key[order], rad[order]))     # the smallest radius wins (written last)
            names = np.array(body.names + ['?'] * (256 - len(body.names)))
            under = np.array([n.startswith(spec['covers']) for n in names])
            sc = np.argwhere(shell_cells & under[bone])
            sk, sr = polar(sc)
            lim = np.array([lut.get(q, np.inf) for q in sk])
            out_ = sr >= lim - .5
            t = tuple(sc[out_].T)
            mat[t] = 0; owner[t] = 0; bone[t] = 255
            cut += int(out_.sum())
    mat[body.occ] = 0
    owner[body.occ] = 0
    return mat, owner, bone, free, cut


def cell_set(body, c):
    return set(map(tuple, (c['idx'] + body.lo).tolist()))


def holes(table, body, fr, dressed_occ, garments_cover_rows, layers_src):
    """Skin showing through a garment that covers that spot: skin voxels of `body` with an open face in the dressed
    model whose address answers to a spot the garment covers on the made-on body, at least 2 skin voxels inside its
    cover's edge (so a hem that moved a cell or two is not a hole). Per garment."""
    src = table.body
    sk = np.argwhere(A.skin(body.occ))
    bones = body.bone[tuple(sk.T)]
    t, th = A.address(body.centres(sk), bones, fr)
    key = table._key(bones, t, th)
    open_ = np.zeros(len(sk), bool)
    for ax in range(3):
        for sgn in (-1, 1):
            n = sk.copy(); n[:, ax] += sgn
            open_ |= ~dressed_occ[tuple(n.T)]
    out = {}
    for g, rows in garments_cover_rows.items():
        covered = np.zeros(src.occ.shape, bool)
        covered[tuple(layers_src.root[rows].T)] = True
        skin_src = A.skin(src.occ)
        # inside: covered, and every skin voxel within 2 cells covered too
        uncovered_skin = skin_src & ~covered
        near_edge = ndimage.binary_dilation(uncovered_skin, iterations=2)
        inner = covered & ~near_edge
        n = 0
        for k, (tree, cells) in table.skin_tree.items():
            m = np.flatnonzero((bones == k) & open_)
            if not len(m):
                continue
            d, i = tree.query(key[m])
            hit = inner[tuple(cells[i].T)] & (d <= FAR)
            n += int(hit.sum())
        out[g] = n
    return out
