"""Check B's part mounts, saved-body swaps and moving GLBs. No game install."""
import argparse
from dataclasses import replace
from itertools import product
from pathlib import Path

import numpy as np
from scipy import ndimage as ndi

import check
import field
import models
from cast import CAST
import portraits as p
import study
import wear


def head_shapes(head):
    """Each geometric combination once. Colours and expressions share the same occupancy."""
    looks = list(p.EXAMPLES.values())
    hair = {name: head.hair(name)>0 for name in models.CHOICES['style']}
    bands = {}
    for cut, piece in hair.items():
        full = np.zeros((76,256,128), 'B')
        full[head.box] = piece
        band = field.headband(head.scale, full)
        assert not band[[0,-1]].any() and not band[:,:184].any(), cut
        bands[cut] = band[head.box]>0
    beards = {name: head.beard(name)>0 for name in ('none','trim','full')}
    glasses = {state: head.frames(state)>0 for state in (False, True)}
    for label, part in [*hair.items(), *beards.items(), *glasses.items()]:
        assert not (part[[0,-1]].any() or part[:,:, [0,-1]].any() or part[:,0,:].any()), label
    reliefs = [(False,'button'), (True,'button'), (True,'bridge')]
    for jaw, (carved, nose) in product(('square','oval','broad'), reliefs):
        look = replace(looks[0], jaw=jaw, carved=carved, nose=nose)
        skull = head.skull(look)>0
        assert ndi.label(skull)[1] == 1
        # At the crown and above the nape, the caps cover all three skull widths.
        if carved and nose == 'button':
            back = skull & ((head.y>33) | ((head.x<-8)&(head.y>13)))
            for cut, piece in hair.items():
                filled = skull | piece
                if cut != 'bare':
                    assert not (back & ndi.binary_dilation(~filled)).any(), (jaw, cut, 'exposed scalp')
                assert ndi.label(filled | bands[cut])[1] == 1, (jaw, cut, 'floating goggles')
        for cut, beard, specs in product(hair, beards, glasses):
            parts = skull | hair[cut] | beards[beard] | glasses[specs]
            assert ndi.label(parts)[1] == 1, (jaw, carved, nose, cut, beard, specs)
            assert parts[:,-1].any() == (cut != 'bare')
            yield parts


def joins(build, folder, head, body):
    frame = 'B'
    ink, bones, joints = body
    start = -study.LO[2] + 11
    end = -study.LO[2] + round(joints[11, 2]) + 6
    shoulder = (ink[:,:round(joints[3,1])+3,start:end]>0).any(axis=0)
    heights = shoulder.shape[0]-1-shoulder[::-1].argmax(axis=0)
    assert (np.diff(heights)<=0).all(), heights
    assert np.array_equal(ink, ink[:,:,::-1])
    assert ndi.label(ink>0)[1]==1
    if folder:
        src = folder / 'base' / f'{frame}-{build}.npz'
        recovered, name, look, saved = models.source(src)
        carved = look.carved
        assert name==build and recovered==frame
        for original, export in zip(body, saved):
            assert np.array_equal(original, export)
        with np.load(src) as data:
            exact = models.make(frame, build, look, saved)
            for key in exact:
                assert np.array_equal(data[key],exact[key]), (src, key)
            check.check_glb(src.with_suffix('.glb'), data['names'])
            if look.carved:
                assert models.recipe(src.with_suffix('.glb')) == (build, look, False, False)
            kit = folder / 'kit' / f'{frame}-{build}.glb'
            if kit.is_file():
                check.check_glb(kit, data['names'])
                if look.carved:
                    assert models.recipe(kit)[:3] == (build, look, True)
        body = saved
    for label, look in p.EXAMPLES.items():
        person = models.make(frame, build, look, body)
        if folder and (folder/'samples').is_dir() and CAST.get(label)==build:
            sample = folder/'samples'/label.lower()
            _, fitted, saved_look, _ = models.source(sample.with_suffix('.npz'))
            assert fitted==build and saved_look==replace(look, carved=carved), label
            if carved:
                assert models.recipe(sample.with_suffix('.glb')) == (build, look, False, False), label
        assert np.array_equal(ink, person['template'])
        assert np.array_equal(bones, person['template_bones'])
        assert np.array_equal(joints, person['joints'])
        parts = [person[k] for k in ('base','face','hair','beard','glasses')]
        assert sum((g>0).astype('B') for g in parts).max()==1
        assert np.array_equal(person['bone'][person['bone']!=4],bones[person['bone']!=4])
        eyes = person['face'][head.box] == 6
        for side in (slice(0,41), slice(41,None)):
            assert eyes[:,:,side].any()
        print(build, label, 'eye glint cells', np.count_nonzero(person['face']==7))
    print(build,'continuous shoulders, hand attachments and preset swaps OK')


def compare_viewer(recipe_path, cells):
    """A browser export of the material grid must match the actual model assembly."""
    build, look, field, goggles = models.recipe(recipe_path)
    person = models.make('B',build,look)
    expected = wear.dressed(person,'B',build,goggles)[0] if field else p.combined(person)
    actual = np.fromfile(cells, dtype='B').reshape(expected.shape)
    mismatch = np.count_nonzero(expected != actual)
    assert mismatch == 0, (build, look, mismatch)
    print('Viewer matches the exporter for', expected.size, 'cells', build, look)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('out', type=Path, nargs='?')
    parser.add_argument('--viewer', type=Path, nargs=2, metavar=('JSON','GRID'))
    args = parser.parse_args()
    if args.viewer:
        compare_viewer(*args.viewer)
    out = args.out
    head = p.Head(study.HEAD_SCALES['B'])
    bodies = {}
    for build in ('man','woman'):
        body = study.sculpt_body(build=='woman', 'B')
        joins(build, out, head, body)
        bodies[build] = body[0][head.box]>0
    count = 0
    for shape in head_shapes(head):
        for neck in bodies.values():
            assert (shape & neck).any()
            count += 1
    assert count == 2*3*3*len(models.CHOICES['style'])*3*2
    print(count, 'head and neck combinations, including no hair, painted, both noses, all jaw, beard and frame fits')
