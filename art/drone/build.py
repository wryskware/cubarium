"""Write the skinned GLB, then compile that GLB into the run's FRIG1 folder."""
import json
import sys
from pathlib import Path

import numpy as np
from scipy.spatial import cKDTree

from model import BONES, COLOURS, EMITTERS, FRAME, JOINTS, NAMES, PARENTS, PEARL, PITCH, motion, sculpt

HERE = Path(__file__).resolve().parent
sys.path.insert(0,str(HERE.parent / 'gen/tools'))
import veilhound_rig as rig_io


def json_file(path, value):
    path.write_text(json.dumps(value,indent=2,allow_nan=False)+'\n')


def materials():
    out = []
    for name in NAMES:
        doc = {'name':name, 'pbrMetallicRoughness':{
            'metallicFactor': .12 if name == 'socket' else .03,
            'roughnessFactor': .09 if name == 'screen' else .24}}
        if name in EMITTERS:
            rgb = np.array(list(bytes.fromhex(COLOURS[name])))/255
            doc['emissiveFactor'] = np.where(rgb<=.04045, rgb/12.92, ((rgb+.055)/1.055)**2.4).tolist()
        out.append(doc)
    return out


def bake_leds(mesh):
    """For nearest-triangle voxelisation print the removable LED film onto its
    matching glass triangles. Deleting the eye primitive from the GLB leaves glass."""
    glass = np.flatnonzero(mesh['material']==NAMES.index('screen'))
    eyes = np.flatnonzero(mesh['material']==NAMES.index('eye'))
    if not len(eyes):
        return
    eye_verts = np.unique(mesh['t'][eyes])
    mesh['p'][eye_verts] -= mesh['n'][eye_verts]*(.18*PITCH)
    centre = mesh['p'][mesh['t']].mean(axis=1)
    dist, patch = cKDTree(centre[glass]).query(centre[eyes])
    assert max(dist) < 1e-4*PITCH and len(np.unique(patch)) == len(eyes)
    keep = np.ones(len(centre),bool)
    keep[glass[patch]] = False
    mesh['t'],mesh['material'] = mesh['t'][keep],mesh['material'][keep]


def lift_leds(mesh):
    """The blank screen (DRONE-THIRD): the LED film lifted off, the glass left whole. The game
    draws the face onto the glass from an image of its own."""
    keep = mesh['material'] != NAMES.index('eye')
    mesh['t'],mesh['material'] = mesh['t'][keep],mesh['material'][keep]


def extents(mesh, matrices):
    # Linear blend skinning, including mixed weights at both kinds of joint.
    p = mesh['p']
    skinned = np.zeros_like(p)
    for k in range(4):
        active = mesh['w'][:,k] > 0
        if active.any():
            m = matrices[mesh['j'][active,k]]
            skinned[active] += (np.einsum('nij,nj->ni',m[:,:3,:3],p[active])+m[:,:3,3])*(mesh['w'][active,k,None]/255)
    return (np.ptp(skinned,axis=0)/PITCH).tolist()


def main(run, blank=False):
    run.mkdir(parents=True,exist_ok=True)
    mesh = sculpt()
    mesh['materials'] = materials()
    glb = run/'drone.glb'
    rig_io.write_rigged_glb(glb, BONES, PARENTS, JOINTS @ FRAME.T * PITCH, mesh, motion(), PITCH)
    # Give the shared writer's skeleton its asset name.
    raw = rig_io.GlbData.read(glb)
    raw.doc['skins'][0]['name'] = 'drone'
    # Clip metadata is also in each animation's standard extras block.
    raw.doc['nodes'][0]['extras'].pop('veilhound_clips',None)
    raw.doc['asset']['generator'] = 'Cubarium drone workshop'
    raw.blob = bytearray(raw.blob)
    raw.write(glb)
    names,parents,joints,mesh,clips,unit = rig_io.read_rigged_glb(glb)
    assert names == BONES and parents.tolist() == PARENTS and unit == PITCH
    assert list(clips)==['rest','arms_out','wave'] and all(c['loop'] for c in clips.values())
    lift_leds(mesh) if blank else bake_leds(mesh)
    out = run/'rig'
    doc = rig_io.write_rig(out,names,parents,joints,mesh,clips,unit,stem='drone')
    # Keep the baked six-bit glass colour in the default row. In the blank
    # row both keys get exactly the same non-emitting surface colour.
    glass_bin = bytes((v & 252) | 2 for v in bytes.fromhex(COLOURS['screen'])).hex()
    skin = dict(format='SKIN1', drawn=[COLOURS['eye'], COLOURS['screen']], tones=[
        dict(name='blue eyes',colours=[COLOURS['eye'],glass_bin]),
        dict(name='blank glass',colours=[COLOURS['screen']]*2)],
        kept=dict(colours=sorted({COLOURS[k] for k in NAMES if k not in ('eye','screen')} | set(PEARL))),
        materials={k:dict(srgb=v,emissive=k in EMITTERS) for k,v in COLOURS.items()})
    if blank:
        # One glass colour, no eye pixels: the tint rows have nothing to switch.
        skin = dict(format='SKIN1', blank_screen=True, materials=skin['materials'])
    # Every interpolated pearl colour survives FRIG1 as a still, non-emitting
    # hull shade. The named glass, emitters and trim never share its palette bins.
    skin['materials']['porcelain']['shades'] = PEARL
    json_file(out/'skin.json',skin)
    _, _, loaded = rig_io.read_rig(out)
    for name,c in clips.items():
        assert np.array_equal(loaded[name],c['matrices'])
    body = mesh['p'][np.unique(mesh['t'][mesh['material']==NAMES.index('screen')])]
    assert np.mean(body[:,0])>0, 'screen must face +x in the rig frame'
    shell = mesh['p'][np.all(mesh['j']==0,axis=1)]
    size = np.ptp(shell,axis=0)/PITCH
    assert np.allclose(size,[64,52,59],atol=.04), size
    ext = {name:extents(mesh,c['matrices'][0]) for name,c in clips.items()}
    # Every possible turn stays in a sphere of this diameter about the body.
    # A blended vertex is in the convex hull of its individual bone positions.
    reach = max(np.linalg.norm(p) + np.linalg.norm(mesh['p']-p,axis=1).max() for p in joints)
    measurements = dict(axes=['length','height','width'], voxel_m=PITCH, hull_cells=size.tolist(),
                        hull_metres=(size*PITCH).tolist(), mesh_cells=ext, rest_box=doc['box_voxels'],
                        pose_bound_cells=float(2*reach/PITCH+2), clips={k:len(c['matrices']) for k,c in clips.items()})
    json_file(run/'dimensions.json',measurements)
    print(json.dumps(measurements))


if __name__ == '__main__':
    main(Path(sys.argv[1]).resolve(), blank='--blank-screen' in sys.argv[2:])
