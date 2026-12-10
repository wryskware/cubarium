"""Install the two bodies, dressed, as game rigs (the tool's last step; rebuild.sh runs it).

  python install.py RUN [DEST]

RUN is rebuild.sh's run folder: RUN/bodies holds make.py's bare bodies (colonist-body-<build>.glb) and their skin
(skin-<build>.json), RUN/glb the colonist-fit tool's dressed bodies (<build>-gen.glb: the body wearing the
cartographer's shirt, trousers, coat and boots, generated onto it from the pieces made on the man). Each dressed GLB becomes
a FRIG1 folder, `DEST/<build>/` (default assets/fine-rigs/colonist), read by the game as its animals' rigs are
(`FineRig::colonist()`): the mesh in its skin's key colours and the colours every tone keeps (the clothes, the head's
features and hair), its rest and walk clips (60 Hz, the walk's feet planted at 1.000 m/s), and skin.json, each tone's
colour of every key the mesh shows: the game draws each colonist in one tone. A tone change is an edit of
skin-palette.json and the tool again: data, no code.
"""
import json
import shutil
import sys
from pathlib import Path

import numpy as np

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))  # art/gen/tools: veilhound_rig's glTF reader and FRIG1 writer
import org_rig  # noqa: E402
import veilhound_rig as V  # noqa: E402

BUILDS = ('man', 'woman')


def same(a, b):
    """Two clip tables (dicts, lists, arrays, numbers) alike to float precision."""
    if isinstance(a, dict):
        return isinstance(b, dict) and a.keys() == b.keys() and all(same(a[k], b[k]) for k in a)
    if isinstance(a, (list, tuple)) and not (a and isinstance(a[0], (int, float))):
        return isinstance(b, (list, tuple)) and len(a) == len(b) and all(same(x, y) for x, y in zip(a, b))
    if isinstance(a, str) or a is None:
        return a == b
    a, b = np.asarray(a), np.asarray(b)
    return a.shape == b.shape and np.allclose(a, b, atol=1e-6)


def stage(run, build, pal):
    names, parents, joints, mesh, clips, unit = V.read_rigged_glb(run / 'glb' / f'{build}-gen.glb')
    assert abs(unit - 1 / 256) < 1e-9, f'{build}: voxel {unit} m, not 1/256'
    # The dressed body moves exactly as the bare one make.py wrote and verified (its skeleton, rest and walk).
    bn, bp, bj, _, bclips, _ = V.read_rigged_glb(run / 'bodies' / f'colonist-body-{build}.glb')
    assert names == bn and np.array_equal(parents, bp) and np.allclose(joints, bj, atol=1e-6), f'{build}: skeleton'
    assert same(clips, bclips), f'{build}: the dressed clips are not the bare body\'s'
    assert set(clips) == {'rest', 'walk'} and clips['walk']['speed_mps'] == 1, f'{build}: clips {list(clips)}'
    # The mesh carries skin keys and the colours every tone keeps, nothing else; every garment colour shows. skin.json
    # lists the keys the mesh shows (some skin is wholly under the clothes) and the kept colours it shows.
    skin = json.loads((run / 'bodies' / f'skin-{build}.json').read_text())
    got = {'%02x%02x%02x' % tuple(int(v) for v in c[:3]) for c in np.unique(mesh['c'], axis=0)}
    keys, kept = [c.lower() for c in skin['drawn']], [c.lower() for c in skin['kept']['colours']]
    clothes = pal['clothes']['colours']
    assert got <= set(keys) | set(kept), f'{build}: mesh colours {sorted(got - set(keys) - set(kept))} neither key nor kept'
    assert set(clothes) <= got, f'{build}: garment colours {sorted(set(clothes) - got)} do not show'
    show = [i for i, k in enumerate(keys) if k in got]
    skin['drawn'] = [keys[i] for i in show]
    skin['kept']['colours'] = [c for c in kept if c in got]
    for t in skin['tones']:
        t['colours'] = [t['colours'][i] for i in show]
    out = run / 'frig' / build
    V.write_rig(out, names, parents, joints, mesh, clips, unit, stem=f'colonist-{build}')
    doc, _, motions = V.read_rig(out)
    (out / 'skin.json').write_text(json.dumps(skin, indent=1) + '\n')
    print(build, 'bones', len(doc['bones']), 'vertices', doc['meshes'][0]['vertices'], 'triangles',
          doc['meshes'][0]['triangles'], 'box', doc['box_voxels'], 'clips',
          {c['name']: c['frames'] for c in doc['clips']}, 'colours', len(got), 'skin keys shown', len(show), 'of',
          len(keys), 'kept shown', len(skin['kept']['colours']), 'tones', len(skin['tones']))
    return out


def main():
    run = Path(sys.argv[1]).resolve()
    dest = Path(sys.argv[2]).resolve() if len(sys.argv) > 2 else HERE.parents[3] / 'assets/fine-rigs/colonist'
    pal = json.loads((HERE / 'skin-palette.json').read_text())
    for build in BUILDS:
        out = stage(run, build, pal)
        org_rig.install_frig(out, dest / build)
        shutil.copy2(out / 'skin.json', dest / build / 'skin.json')


if __name__ == '__main__':
    main()
