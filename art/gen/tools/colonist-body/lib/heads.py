"""Each body's head and hair, joined into its voxels (design/colonist-pieces-plan-2026-12-07.md, section 8: one joined
model a colonist).

The pieces are the ones Wrysk accepted the bodies with (round 4's sheet, `heads/import.py`): the man wears the
short-haired stand-in head, the woman the drawn botanist head and its hair. They sit as the sheet sat them
(BODY-ART round-4 lib/studio4.py `figure`): the botanist head on the woman unmoved (her skeleton shares its neck and
head pivots); the stand-in head and its hair kept at their height (crown at 1.00 m) and moved 2 cells to the man's
right (z -2) onto his head pivot. Every cell of a piece is the head bone's, and every vertex of a piece's cells is
weighted wholly to it (build.write_glb's `whole`).

Where cells meet, hair covers the head and the head covers the body. Head cells take the body's skin classes
(lib/skin.py: the same tones and rules, as the head part: cheek, nose and ear regions), each by its piece's drawn
shading (`ratio`); features (eyes, brows, mouth and lips) and hair keep their own colours in every tone.
"""
from pathlib import Path

import numpy as np

HEADS = Path(__file__).resolve().parents[1] / 'heads'
# Per build: its pieces (under the hair first) and their shift in cells (x forward, y up, z the wearer's left).
PIECES = {
    'man': (('stand-in-head', 'short-hair'), (0, 0, -2)),
    'woman': (('botanist-head', 'botanist-hair'), (0, 0, 0)),
}
# Materials of the joined grid: 0 empty, 1 skin, 2 skin shade, 3 undergarments (sculpt4.finish), 4 a kept colour.
KEPT = 4


def join(build, g, b, lo, head_bone):
    """The body's grids (`g` material, `b` bone, `lo` first cell) grown to hold its pieces and the pieces put in.

    Returns g, b, lo and: `kept` (each cell's index into `kept_colours`, + 1; 0 none), `kept_colours` (hex),
    `head` (cells of a piece's head, the skin painting's head part), `piece` (cells of any piece), `ratio` (linear
    RGB, a head skin cell's drawn shading against the piece's main skin colour; 1 elsewhere), `feature` (the head's
    feature cells) and the shift."""
    names, shift = PIECES[build]
    shift = np.array(shift)
    pieces = []
    for name in names:
        d = np.load(HEADS / f'{name}.npz')
        pieces.append((name, d['label'], np.asarray(d['lo'], int) + shift, list(d['colours']), list(d['role']), d['ratio']))
    lo = np.asarray(lo, int)
    new_lo = np.minimum.reduce([lo] + [p[2] for p in pieces])
    new_hi = np.maximum.reduce([lo + g.shape] + [p[2] + p[1].shape for p in pieces])
    shape = tuple(new_hi - new_lo)

    def grow(a, fill):
        out = np.full(shape + a.shape[3:], fill, a.dtype)
        o = lo - new_lo
        out[o[0]:o[0] + a.shape[0], o[1]:o[1] + a.shape[1], o[2]:o[2] + a.shape[2]] = a
        return out
    g, b = grow(g, 0), grow(b, 255)
    kept = np.zeros(shape, np.int32)
    head = np.zeros(shape, bool)
    piece = np.zeros(shape, bool)
    feature = np.zeros(shape, bool)
    ratio = np.ones(shape + (3,))
    kept_colours = []
    for name, label, plo, colours, role, rat in pieces:
        o = plo - new_lo
        sl = tuple(slice(o[k], o[k] + label.shape[k]) for k in range(3))
        cells = label > 0
        k = label[cells].astype(int) - 1
        r = np.array(role)[k]
        is_hair = name.endswith('hair')
        idx = np.zeros(len(k), np.int32)
        for i, c in enumerate(colours):
            if role[i] in ('feature', 'hair'):
                if c not in kept_colours:
                    kept_colours.append(c)
                idx[k == i] = kept_colours.index(c) + 1
        # Hair covers the head (put in after it); the head covers the body. (Basic slices are views.)
        b[sl][cells] = head_bone
        piece[sl][cells] = True
        g[sl][cells] = np.select([r == 'skin', r == 'shade'], [1, 2], KEPT)
        head[sl][cells] = not is_hair
        feature[sl][cells] = (r == 'feature') & (not is_hair)
        ratio[sl][cells] = rat[k]
        kept[sl][cells] = idx
    return g, b, new_lo, dict(kept=kept, kept_colours=kept_colours, head=head, piece=piece, ratio=ratio, feature=feature,
                              shift=shift.tolist(), pieces=list(names))
