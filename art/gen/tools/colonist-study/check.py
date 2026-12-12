"""Check the workshop grids and exported GLBs without launching the game."""
import json
from pathlib import Path
import struct
import sys

import numpy as np
from scipy import ndimage as ndi


def check_glb(path, names):
    raw = path.read_bytes()
    magic, version, size, length, tag = struct.unpack_from('<4sIII4s', raw)
    assert (magic, version, size, tag) == (b'glTF', 2, len(raw), b'JSON')
    doc = json.loads(raw[20:20+length])
    assert [a['name'] for a in doc['animations']] == ['rest', 'walk']
    assert [doc['nodes'][i]['name'] for i in doc['skins'][0]['joints']] == list(names)

    def values(index):
        acc = doc['accessors'][index]
        view = doc['bufferViews'][acc['bufferView']]
        dtype = {5126: '<f4', 5121: 'u1', 5125: '<u4'}[acc['componentType']]
        start = 28 + length + view['byteOffset']
        return np.frombuffer(raw[start:start+view['byteLength']], dtype).reshape(acc['count'], -1)

    for prim in doc['meshes'][0]['primitives']:
        attr = prim['attributes']
        assert values(prim['indices']).max() < len(values(attr['POSITION']))
        assert values(attr['JOINTS_0']).max() < len(names)
        assert np.allclose(values(attr['WEIGHTS_0']).sum(axis=1), 1)
    for clip in doc['animations']:
        for sampler in clip['samplers']:
            assert np.isfinite(values(sampler['output'])).all()


out = Path(sys.argv[1])
for ratio in 'ABC':
    paths = [out / f'{ratio}-{model}.npz' for model in ('man-crop', 'woman-bun')]
    for path, other in zip(paths, reversed(paths)):
        with np.load(path) as data, np.load(other) as donor:
            bare = data['base'] > 0
            swapped = donor['hair'] > 0
            assert not (bare & swapped).any()
            assert ndi.label(bare | swapped)[1] == 1
            assert (bare | swapped)[:, [0, -1], :].any(axis=(0, 2)).all()
            assert np.array_equal(bare, bare[:, :, ::-1])
            # Topmost occupied row outward from the base of the neck to the deltoid.
            start = -data['lo'][2] + 11
            end = -data['lo'][2] + round(data['joints'][11, 2]) + 6
            shoulder = bare[:, :round(data['joints'][3, 1])+3, start:end].any(axis=0)
            heights = shoulder.shape[0] - 1 - shoulder[::-1].argmax(axis=0)
            rise = (heights - np.minimum.accumulate(heights)).max()
            print(path.stem, 'shoulder rise', rise, 'cells', heights.tolist())
            assert rise <= 1
            if '--glb' in sys.argv:
                check_glb(path.with_suffix('.glb'), data['names'])
