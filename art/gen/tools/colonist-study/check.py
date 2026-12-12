"""Check the workshop grids and exported GLBs without launching the game."""
import json
from pathlib import Path
import struct
import sys

import numpy as np
from scipy import ndimage as ndi
from scipy.spatial.transform import Rotation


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
            series = values(sampler['output'])
            assert np.isfinite(series).all()
            assert np.allclose(series[0],series[-1]), path
        if clip['name']=='walk':
            check_stance(doc, clip, values)


def check_stance(doc, clip, values):
    """Reconstruct the exported tracks. A planted foot cancels the 1 m/s cruise."""
    data = {}
    for channel in clip['channels']:
        sampler = clip['samplers'][channel['sampler']]
        times = values(sampler['input']).ravel()
        target = channel['target']
        data[target['node'], target['path']] = values(sampler['output'])
    assert np.isclose(times[-1], .6) and (np.diff(times)>0).all()
    world = {}
    nodes = doc['nodes']
    parents = {child:i for i,node in enumerate(nodes) for child in node.get('children',[])}
    for i in doc['skins'][0]['joints']:
        node = nodes[i]
        matrices = np.tile(np.eye(4), (len(times),1,1))
        matrices[:,:3,3] = data.get((i,'translation'),node['translation'])
        q = data.get((i,'rotation'), node.get('rotation', [0,0,0,1]))
        assert np.allclose(np.linalg.norm(q,axis=-1),1)
        matrices[:,:3,:3] = Rotation.from_quat(q).as_matrix()
        world[i] = world[parents[i]] @ matrices if i in parents else matrices
        if node['name'] in ('leg.foot.R','leg.foot.L'):
            offset = .5 if node['name'].endswith('L') else 0
            phase = (times[:-1]/times[-1]+offset)%1
            planted = phase < .54-1/(len(times)-1)
            velocity = np.diff(world[i][:,:3,3],axis=0)/np.diff(times)[:,None]
            assert np.allclose(velocity[planted], [-1,0,0], atol=4e-5), node['name']


if __name__ == '__main__':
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
                assert rise == 0
                if '--glb' in sys.argv:
                    check_glb(path.with_suffix('.glb'), data['names'])
