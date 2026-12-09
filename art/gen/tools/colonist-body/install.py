"""Install the two bodies as game rigs (the tool's last step).

  python install.py RUN [DEST]

Each RUN/colonist-body-<build>.glb (make.py) becomes a FRIG1 folder, `DEST/<build>/` (default
assets/fine-rigs/colonist), read by the game as its animals' rigs are (`FineRig::colonist()`): the mesh in
its drawn tone, its rest and walk clips (60 Hz, the walk's feet planted at 1.000 m/s), and skin.json, the
skin tones the game draws each colonist in. A tone change is an edit of skin-palette.json and this step
again (or of the installed skin.json): the mesh keeps its drawn colours, and no code changes.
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


def skin_doc(pal):
    """skin.json: the colours the mesh is painted in (`drawn`, one a slot) and every tone's in their place."""
    drawn = next(t for t in pal['tones'] if t['name'] == pal['drawn'])['colours']
    return dict(format='SKIN1',
                about='Skin tones: each colonist is drawn with one tone in place of the drawn colours, slot by slot.',
                slots=pal['slots'], drawn=drawn,
                tones=[dict(name=t['name'], colours=t['colours']) for t in pal['tones']])


def stage(run, build, pal):
    names, parents, joints, mesh, clips, unit = V.read_rigged_glb(run / f'colonist-body-{build}.glb')
    assert abs(unit - 1 / 256) < 1e-9, f'{build}: voxel {unit} m, not 1/256'
    # The mesh carries exactly the drawn tone's colours and the undergarments' (the game finds the tones by them).
    skin = skin_doc(pal)
    want = {c.lower() for c in skin['drawn'] + [pal['underwear']]}
    got = {'%02x%02x%02x' % tuple(int(v) for v in c[:3]) for c in np.unique(mesh['c'], axis=0)}
    assert got <= want and set(skin['drawn']) <= got, f'{build}: mesh colours {sorted(got)}, palette {sorted(want)}'
    assert set(clips) == {'rest', 'walk'} and clips['walk']['speed_mps'] == 1, f'{build}: clips {list(clips)}'
    out = run / 'frig' / build
    V.write_rig(out, names, parents, joints, mesh, clips, unit, stem=f'colonist-{build}')
    doc, _, motions = V.read_rig(out)
    (out / 'skin.json').write_text(json.dumps(skin, indent=1) + '\n')
    print(build, 'bones', len(doc['bones']), 'vertices', doc['meshes'][0]['vertices'], 'triangles',
          doc['meshes'][0]['triangles'], 'box', doc['box_voxels'], 'clips',
          {c['name']: c['frames'] for c in doc['clips']}, 'colours', sorted(got))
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
