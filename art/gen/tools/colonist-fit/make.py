"""Stage 2: the garments made on the man, lifted, generated onto every test body, hand-fitted on the woman and the
heavy body, stacked, and measured.

  python make.py RUN [BODY ...]
BODY: the bodies to generate onto (TARGETS by default; the man always, as the made-on body). Reads RUN/bodies/<name>.npz (bodies.py). Writes:
  RUN/pieces/{shirt,boots,trousers,coat}.fvx, palette.json, garments.json   the garments as made on the man (the pieces)
  RUN/gen/<body>/<garment>.fvx                                       generated onto each body
  RUN/hand/<body>/<garment>.fvx                                      made directly on the woman and the heavy body
  RUN/dressed/<body>-<gen|hand>.npz                                  the garments stacked on the body (for glb.py;
                                                                     the man's hand-fitted is his made, not written)
  RUN/numbers.json                                                   the counts and times in notes.md
"""
import json, sys, time
from pathlib import Path
HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE / 'lib'))
import numpy as np
import address as A
import body as B
import design as D
import fit as F
import fvx

RUN = Path(sys.argv[1]).resolve()
TARGETS = ['man', 'woman', 'man-092', 'man-108', 'woman-092', 'woman-108', 'heavy']
if sys.argv[2:]:
    assert set(sys.argv[2:]) <= set(TARGETS), f'unknown bodies {set(sys.argv[2:]) - set(TARGETS)}'
    TARGETS = ['man'] + [n for n in TARGETS if n in sys.argv[2:] and n != 'man']
HAND = [n for n in ['man', 'woman', 'heavy'] if n in TARGETS]
# The clothes keep their colours in every skin tone: the body tool keeps skin keys out of their palette bins by its
# list of them, which must be these.
_SKIN = json.loads((HERE.parent / 'colonist-body' / 'skin-palette.json').read_text())
assert sorted(_SKIN['clothes']['colours']) == sorted(D.PALETTE.values()), \
    'colonist-body/skin-palette.json "clothes" is not lib/design.py PALETTE'


def to_fvx(path, body, cells):
    rec = np.zeros(len(cells['idx']), dtype=[('x', '<i2'), ('y', '<i2'), ('z', '<i2'), ('m', 'u1'), ('t', 'u1'), ('b', 'u1')])
    p = cells['idx'] + body.lo
    rec['x'], rec['y'], rec['z'] = p.T
    rec['m'] = cells['mat'] - 1
    rec['t'] = cells['tag']
    rec['b'] = cells['bone']
    return fvx.write(path, rec, D.MATERIALS, body.names, body.parents)


def from_fvx(path, body):
    f = fvx.read(path)
    assert f['names'] == body.names
    c = f['cells']
    idx = np.stack([c['x'], c['y'], c['z']], 1).astype(int) - body.lo
    mat = np.array([D.M[f['materials'][m]] for m in c['m']], np.uint8)
    return dict(idx=idx, mat=mat, tag=c['t'].copy(), bone=c['b'].copy())


def write_set(folder, body, garments):
    folder.mkdir(parents=True, exist_ok=True)
    return {g: to_fvx(folder / f'{g}.fvx', body, garments[g]) for g in D.STACK}


def dressed(path, body, layers, garments):
    mat, owner, bone, free, cut = F.stack(body, layers, garments)
    if path:
        np.savez_compressed(path, mat=mat, owner=owner, bone=bone, free=free)
    return mat, cut


def main():
    numbers = dict(bodies={}, garments={}, exact={}, times={}, sizes={}, free_parts={}, cut={})
    bodies = {n: B.load(RUN / 'bodies' / f'{n}.npz') for n in TARGETS}
    man = bodies['man']

    # Made on the man.
    lay = A.Layers(man)
    made = D.garment_cells(man, lay, D.shells(man, lay), D.free_parts(man))
    sizes = write_set(RUN / 'pieces', man, made)
    fvx.write_palette(RUN / 'pieces' / 'palette.json', D.PALETTE)
    numbers['sizes']['pieces'] = sizes
    doc = dict(about='FIT-LOOK garments, made on the man (colonist-body round 4); lib/fvx.py says the format',
               made_on='man', stack=D.STACK, layers=A.LAYERS, materials=D.MATERIALS, palette=D.PALETTE,
               free_parts=[dict(s, anchor_address=None) for s in D.FREE_PARTS])
    anchors = D.anchors(man, lay.fr)
    for s in doc['free_parts']:
        k, t, th = anchors[s['name']]
        s['anchor_address'] = dict(bone=man.names[k], t=round(t, 4), theta=round(th, 4))
    (RUN / 'pieces' / 'garments.json').write_text(json.dumps(doc, indent=1) + '\n')
    print('made on the man', {g: len(c['idx']) for g, c in made.items()}, 'bytes', sizes, flush=True)

    # Lift, from the piece files.
    t0 = time.perf_counter()
    lay_m = A.Layers(man)
    pieces = {g: from_fvx(RUN / 'pieces' / f'{g}.fvx', man) for g in D.STACK}
    table = F.Table(man, lay_m, pieces)
    numbers['times']['lift_s'] = round(time.perf_counter() - t0, 2)
    numbers['lift'] = dict(rows=int(len(lay_m.idx)), trees=len(table.trees), shell_cells_outside_layers=table.dropped)
    print('lift', numbers['times']['lift_s'], 's', numbers['lift'], flush=True)

    (RUN / 'dressed').mkdir(parents=True, exist_ok=True)
    cover_rows = {g: lay_m.rows_of(pieces[g]['idx'][pieces[g]['tag'] == 0]) for g in D.STACK}
    for name in TARGETS:
        b = bodies[name]
        t0 = time.perf_counter()
        lay_b = lay_m if b is man else A.Layers(b)
        t1 = time.perf_counter()
        gen, info = F.generate(table, b, lay_b)
        gen = D.on_ground(b, gen)
        t2 = time.perf_counter()
        numbers['times'][name] = dict(grow_s=round(t1 - t0, 2), generate_s=round(t2 - t1, 2), total_s=round(t2 - t0, 2))
        numbers['free_parts'][name] = info
        numbers['sizes'][name] = write_set(RUN / 'gen' / name, b, gen)
        gmat, cut = dressed(RUN / 'dressed' / f'{name}-gen.npz', b, lay_b, gen)
        numbers['cut'][name + '-gen'] = cut
        entry = numbers['bodies'][name] = {}
        # Holes: alone (the body and that garment) and worn (everything).
        worn_occ = b.occ | (gmat > 0)
        entry['holes_worn_gen'] = F.holes(table, b, lay_b.fr, worn_occ, cover_rows, lay_m)
        alone = {}
        for g in D.STACK:
            occ = b.occ.copy(); occ[tuple(gen[g]['idx'].T)] = True
            alone[g] = F.holes(table, b, lay_b.fr, occ, {g: cover_rows[g]}, lay_m)[g]
        entry['holes_alone_gen'] = alone
        entry['cells_gen'] = {g: int(len(gen[g]['idx'])) for g in D.STACK}
        if name in HAND:
            hand = made if b is man else D.garment_cells(b, lay_b, D.shells(b, lay_b), D.free_parts(b))
            if b is not man:
                numbers['sizes'][name + '-hand'] = write_set(RUN / 'hand' / name, b, hand)
            hmat, cut = dressed(None if b is man else RUN / 'dressed' / f'{name}-hand.npz', b, lay_b, hand)
            numbers['cut'][name + '-hand'] = cut
            entry['holes_worn_hand'] = F.holes(table, b, lay_b.fr, b.occ | (hmat > 0), cover_rows, lay_m)
            cmp = {}
            for g in D.STACK:
                gs, hs = F.cell_set(b, gen[g]), F.cell_set(b, hand[g])
                cmp[g] = dict(both=len(gs & hs), gen_only=len(gs - hs), hand_only=len(hs - gs))
                # The shell and the free parts apart.
                for part, sel in (('shell', 0), ('free', 1)):
                    gm = (gen[g]['tag'] != 0) == bool(sel); hm = (hand[g]['tag'] != 0) == bool(sel)
                    gs2 = set(map(tuple, (gen[g]['idx'][gm] + b.lo).tolist()))
                    hs2 = set(map(tuple, (hand[g]['idx'][hm] + b.lo).tolist()))
                    cmp[g][part] = dict(both=len(gs2 & hs2), gen_only=len(gs2 - hs2), hand_only=len(hs2 - gs2))
            entry['gen_vs_hand'] = cmp
            entry['worn_gen_vs_hand'] = dict(both=int(((gmat > 0) & (hmat > 0)).sum()),
                                             gen_only=int(((gmat > 0) & (hmat == 0)).sum()),
                                             hand_only=int(((gmat == 0) & (hmat > 0)).sum()),
                                             same_colour=int(((gmat > 0) & (gmat == hmat)).sum()))
            if b is man:
                ex = {}
                for g in D.STACK:
                    a = np.zeros(b.occ.shape, np.uint8); a[tuple(made[g]['idx'].T)] = made[g]['mat']
                    c = np.zeros(b.occ.shape, np.uint8); c[tuple(gen[g]['idx'].T)] = gen[g]['mat']
                    ex[g] = dict(cells_made=int((a > 0).sum()), cells_generated=int((c > 0).sum()),
                                 differ=int((a != c).sum()))
                ex['worn'] = dict(differ=int((gmat != hmat).sum()), cells=int((hmat > 0).sum()))
                numbers['exact'] = ex
                print('exact on the man', ex, flush=True)
        print(name, json.dumps(numbers['times'][name]), json.dumps(entry), json.dumps(info), flush=True)
    (RUN / 'numbers.json').write_text(json.dumps(numbers, indent=1) + '\n')


if __name__ == '__main__':
    main()
