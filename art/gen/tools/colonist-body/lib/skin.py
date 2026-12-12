"""Paint a body's skin in every tone (lib/paint.py's regions and rules) and lay it out for the game.

The game draws a colonist in one tone by swapping colours (`cubarium_gpu::fine_tint`: skin.json's rows). So each
skin voxel is put in a colour class, the tuple of its colours in the five tones (each the game's 6-bit palette
bin), and the mesh carries one key colour a class: the class's own colour in the drawn tone where that bin is
free, else the nearest free bin. skin.json lists the keys (`drawn`) and each tone's colour of every class.

Grid coordinates here are the tool's (x forward, y up, z the wearer's left); paint.py's are x forward, y left,
z up, so cells, normals and joints are reordered for it.
"""
import numpy as np

import colour as C
import paint as P

ORDER = [0, 2, 1]   # tool axes -> paint axes


def cavity(occ, idx, r=3):
    """The solid fraction of the (2r+1)^3 box about each cell (SKIN-TONE's skin_studio)."""
    g = np.pad(occ.astype(np.float32), r + 1)
    s = g.cumsum(0).cumsum(1).cumsum(2)
    k = 2 * r + 1
    i = idx + r + 1
    x0, y0, z0 = (i - r - 1).T
    x1, y1, z1 = (i + r).T
    tot = (s[x1, y1, z1] - s[x0, y1, z1] - s[x1, y0, z1] - s[x1, y1, z0] + s[x0, y0, z1] + s[x0, y1, z0]
           + s[x1, y0, z0] - s[x0, y0, z0])
    return tot / k ** 3


def skin_faces(g):
    """Every open face of a skin voxel (material 1 or 2): its cell index and its outward normal (tool axes)."""
    occ = g != 0
    cells, normals = [], []
    for d in range(3):
        for sign in (-1, 1):
            n = np.roll(occ, -sign, axis=d)
            end = [slice(None)] * 3
            end[d] = -1 if sign == 1 else 0
            n[tuple(end)] = False
            idx = np.argwhere(((g == 1) | (g == 2)) & ~n)
            cells.append(idx)
            v = np.zeros((len(idx), 3))
            v[:, d] = sign
            normals.append(v)
    return np.concatenate(cells), np.concatenate(normals)


def srgb8(lab, ratio=1.0):
    """sRGB bytes of CIELAB `lab`, its linear RGB first scaled by `ratio` (a head's drawn shading)."""
    return np.clip(np.round(C.to_srgb(np.clip(C.lab_lin(lab) * ratio, 0, 1)) * 255), 0, 255).astype(int)


def bins(srgb):
    """The game's 6-bit palette bin's middle (fine_skin.rs `palette` at its finest; paint.game_quantise)."""
    return np.minimum(((np.asarray(srgb) >> 2) << 2) + 2, 255)


def open_faces(occ, sel, d, sign):
    """Cells of `sel` whose face toward `sign` along axis `d` is open (no cell of `occ` beyond it)."""
    n = np.roll(occ, -sign, axis=d)
    end = [slice(None)] * 3
    end[d] = -1 if sign == 1 else 0
    n[tuple(end)] = False
    return np.argwhere(sel & ~n)


def paint(g, b, lo, names, joints, pal, heads, *, key_radius=3):
    """(label grid, colours, skin doc, counts): label 0 empty, 1 the undergarments, 2.. the kept colours (the head's
    features and hair, `heads['kept_colours']`, lib/heads.py), then the skin classes; colours[label - 1] the sRGB
    hex the mesh carries. Head cells (`heads['head']`) are the head part of the rules, their colour scaled by their
    drawn shading (`heads['ratio']`). `key_radius` sets the search in bins for unused
    mesh keys. It has no effect on the tones in the colour table."""
    idx, normal = skin_faces(g)
    cell = (idx + lo)[:, ORDER]
    head = heads['head'][tuple(idx.T)]
    # The face's drawn features facing forward (the rules place the cheeks, nose and ears by the eyes and mouth).
    feat = open_faces(g != 0, heads['feature'], 0, 1)
    f = dict(cell=cell, normal=normal[:, ORDER], bone=np.array(names)[b[tuple(idx.T)]], part=np.where(head, 'head', 'body'),
             cavity=cavity(g != 0, idx), kind=np.where(g[tuple(idx.T)] == 2, 'shade', 'skin'),
             joints={n: np.asarray(j, float)[ORDER] for n, j in zip(names, joints)}, features=(feat + lo)[:, ORDER])
    w = P.regions(f)
    for k in pal['rules'].get('regions', {}):
        w.setdefault(k, np.zeros(len(idx)))
    # One colour a voxel (regions gives every face of a voxel the voxel's weights; the jitter is by cell).
    flat = np.ravel_multi_index(idx.T, g.shape)
    vox, first = np.unique(flat, return_index=True)
    tones = pal['tones']
    ratio = heads['ratio'][tuple(idx[first].T)]
    per_tone = [bins(srgb8(P.paint(f, w, np.asarray(t['lab'], float), pal['rules'])[first], ratio)) for t in tones]
    stack = np.stack(per_tone, 1)                                  # voxels x tones x 3
    classes, cls = np.unique(stack.reshape(len(vox), -1), axis=0, return_inverse=True)
    classes = classes.reshape(len(classes), len(tones), 3)
    drawn = [t['name'] for t in tones].index(pal['drawn'])
    rgb = lambda h: np.array([int(h[i:i + 2], 16) for i in (0, 2, 4)])
    kept = heads['kept_colours']
    # No key shares a game palette bin with a colour every tone keeps (the game would swap it too): the
    # undergarments', the head's features and hair, and the clothes every colonist wears (`pal['clothes']`).
    clothes = pal['clothes']['colours']
    used = {tuple(int(v) for v in bins(rgb(c))) for c in [pal['underwear']] + kept + clothes}
    keys = []
    # Most voxels first, so the common classes keep their drawn colour.
    count = np.bincount(cls.ravel(), minlength=len(classes))
    reach = range(-key_radius, key_radius + 1)
    offsets = sorted(((dx, dy, dz) for dx in reach for dy in reach for dz in reach),
                     key=lambda o: (o[0] ** 2 + o[1] ** 2 + o[2] ** 2, o))
    key_of = {}
    for c in np.argsort(-count, kind='stable'):
        want = classes[c, drawn]
        for o in offsets:
            k = tuple(int(v) for v in np.clip(want + 4 * np.array(o), 2, 254))
            if k not in used:
                break
        else:
            raise AssertionError(f'no free palette bin near class {c}')
        used.add(k)
        key_of[int(c)] = k
    keys = [key_of[c] for c in range(len(classes))]
    label = np.where(g == 3, 1, 0).astype(np.int32)
    label[heads['kept'] > 0] = 1 + heads['kept'][heads['kept'] > 0]
    skin_any = (g == 1) | (g == 2)
    first_class = 2 + len(kept)
    # Voxels inside (no open face) take the commonest class: they are never seen, and the game fills its
    # inside from the nearest surface colour anyway.
    label[skin_any] = first_class + int(np.argmax(count))
    label.ravel()[vox] = first_class + cls.ravel()
    hexes = ['%02x%02x%02x' % k for k in keys]
    colours = [pal['underwear']] + kept + hexes
    doc = dict(format='SKIN1',
               about='Skin tones: each colonist is drawn in one tone, every key colour (drawn) replaced by its class\'s colour in that tone.',
               tones_from='SKIN-TONE option C (art/gen/tools/colonist-body/skin-palette.json)',
               drawn=hexes,
               kept=dict(about='Drawn the same in every tone: the undergarments, the head\'s features (eyes, brows, mouth) and hair, and the clothes.',
                         colours=[pal['underwear']] + kept + clothes),
               tones=[dict(name=t['name'], base=t['hex'], colours=['%02x%02x%02x' % tuple(int(v) for v in classes[c, k]) for c in range(len(classes))])
                      for k, t in enumerate(tones)])
    moved = sum(1 for c in range(len(classes)) if keys[c] != tuple(int(v) for v in classes[c, drawn]))
    counts = dict(skin_voxels_seen=int(len(vox)), head_skin_voxels_seen=int(heads['head'].ravel()[vox].sum()),
                  feature_faces_forward=int(len(feat)), kept_colours=len(kept), classes=int(len(classes)),
                  colours_per_tone=[int(len(np.unique(p, axis=0))) for p in per_tone], keys_moved=moved)
    return label, colours, doc, counts
