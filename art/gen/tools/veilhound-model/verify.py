"""Verify the five delivered meshes against their bone grids and the protected mouth."""
import ast
import importlib.util
import json
import struct
from pathlib import Path
import numpy as np
import build
import voxkit

ROOT=Path(__file__).resolve().parent

def mesh_occupancy(path,origin,shape,voxel):
    raw=path.read_bytes()
    magic,version,length=struct.unpack_from('<4sII',raw)
    assert (magic,version,length)==(b'glTF',2,len(raw))
    jl=struct.unpack_from('<I',raw,12)[0]
    doc=json.loads(raw[20:20+jl]);start=28+jl
    def floats(index):
        acc=doc['accessors'][index];view=doc['bufferViews'][acc['bufferView']]
        assert acc['componentType']==5126 and acc['type']=='VEC3'
        return np.frombuffer(raw,dtype='<f4',count=acc['count']*3,offset=start+view.get('byteOffset',0)).reshape(-1,4,3)
    events=np.zeros((shape[0]+1,*shape[1:]),np.int16)
    for primitive in doc['meshes'][0]['primitives']:
        attrs=primitive['attributes']
        pos=floats(attrs['POSITION']);norm=floats(attrs['NORMAL'])[:,0,0]
        assert 'COLOR_0' in attrs
        sel=abs(norm)>.5
        p=np.rint(pos[sel]*[1,1,-1]/voxel).astype(int)-origin
        for low,high,sign in zip(p.min(axis=1),p.max(axis=1),norm[sel]):
            x,y,z=low;_,end_y,end_z=high
            events[x,y:end_y,z:end_z]-=int(sign)
    interior=np.cumsum(events,axis=0)
    assert not interior[-1].any() and set(np.unique(interior))=={0,1}
    return interior[:-1].astype(bool)

def mouth_cells(model,material):
    pts=np.argwhere(model.g==build.MID[material])+model.lo
    return set(map(tuple,pts))

def verify():
    cache={};results={}
    for name,pose,mane,gape,lobes,deliver in build.VARIANTS:
        if not deliver:continue
        path=ROOT/f'veilhound-{name}.glb'
        with np.load(path.with_suffix('.bones.npz')) as data:
            b=data['bone'];names=list(data['names']);parents=data['parents'];joints=data['joints_m'];M=data['matrices']
            occ=b!=255;lo=data['lo'];unit=float(data['voxel_m'])
            assert np.array_equal(mesh_occupancy(path,lo,b.shape,unit),occ)
            assert len(names)<=64 and b[occ].max()<len(names) and max(b.shape)<=512 and unit==.125/16
            seed=np.floor(joints[0]/unit).astype(int)-lo
            assert np.array_equal(voxkit.main_piece(occ,seed),occ)
            assert np.array_equal(M,build.solve(names,parents,joints,build.POSES[pose]))
            rotation=M[:,:3,:3]
            assert np.allclose(rotation@rotation.transpose(0,2,1),np.eye(3))
            assert np.allclose(np.linalg.det(rotation),1) and np.allclose(M[:,3,:],[0,0,0,1])
            if cache:
                assert cache['names']==names and np.array_equal(cache['parents'],parents) and np.array_equal(cache['joints'],joints)
            else:cache=dict(names=names,parents=parents.copy(),joints=joints.copy())
            floor_contacts=[]
            for limb in ('front','mid','hind'):
                for side in 'LR':
                    indices=[names.index(f'{limb}.{seg}.{side}') for seg in ('upper','lower','foot','paw')]
                    assert all((b==i).any() for i in indices)
                    sole_layer=int(np.min(np.nonzero(b==indices[-1])[1])+lo[1])
                    if pose=='standing' or limb!='front':assert sole_layer==0,(name,limb,side,sole_layer)
                    else:assert sole_layer>0
                    if sole_layer==0:floor_contacts.append(f'{limb}-{side}')
            results[name]=dict(occupied=int(occ.sum()),bones=len(names),face_connected=True,grounded_paws=floor_contacts)
    oldfile=ROOT/'round-3/build.py'
    spec=importlib.util.spec_from_file_location('previous_veilhound',oldfile)
    old=importlib.util.module_from_spec(spec);spec.loader.exec_module(old)
    def mouth_ast(path):
        tree=ast.parse(path.read_text())
        return ast.dump(next(x for x in ast.walk(tree) if isinstance(x,ast.FunctionDef) and x.name=='muzzle'))
    assert mouth_ast(ROOT/'build.py')==mouth_ast(oldfile)
    for name in ('MUZZLE_BASE','MUZZLE_LIP','MUZZLE_R','GAPE_R','THROAT_R','THROAT_BACK','TEETH','TOOTH_LEN','GOLDEN','RIM_TURN'):
        assert getattr(build,name)==getattr(old,name)
    stats_mouth=('tooth','mouth','throat','muzzle')
    before,after=old.Body(gape=1),build.Body(gape=1)
    results['open-mouth-matching-positions']={}
    for material in stats_mouth:
        a,c=mouth_cells(before,material),mouth_cells(after,material)
        assert a==c,material
        results['open-mouth-matching-positions'][material]=len(c)
    assert before.teeth==after.teeth
    # Count the empty voxels in the original open funnel and ensure the new hood
    # and cheek leave all of them empty, including the space in front of the rim.
    base=np.array([*build.MUZZLE_BASE,0]);lip=np.array([*build.MUZZLE_LIP,0])
    grid_lo=np.floor((np.minimum(base,lip)-.10)/unit).astype(int)
    grid_hi=np.ceil((np.maximum(base,lip)+.10)/unit).astype(int)
    cells=np.indices(grid_hi-grid_lo).transpose(1,2,3,0)
    xyz=(cells+grid_lo+.5)*unit
    direction=(lip-base)/np.linalg.norm(lip-base)
    delta=xyz-base
    axial=delta@direction
    radial=np.linalg.norm(delta-axial[...,None]*direction,axis=3)
    length=np.linalg.norm(lip-base)
    funnel=(axial>=-build.THROAT_BACK)&(axial<=length+.025)&(radial<=build.GAPE_R)
    local=np.argwhere(funnel)+grid_lo-after.lo;prev=local+after.lo-before.lo
    empty=before.g[tuple(prev.T)]==0
    assert np.all(after.g[tuple(local[empty].T)]==0)
    results['protected-open-air-voxels']=int(np.sum(empty))
    stats=json.loads((ROOT/'work/stats.json').read_text())
    (ROOT/'fit/rig.json').write_text(json.dumps(dict(bones=stats['bones'],poses=stats['poses'],
        occupied_by_bone={k:v['bones'] for k,v in stats['models'].items() if 'bones' in v}),indent=2)+'\n')
    results['paw-materials']={}
    young=build.Body()
    for limb in ('front','mid','hind'):
        for side in ('L','R'):
            bones=[i for i,n in enumerate(young.names) if n in (f'{limb}.paw.{side}',f'{limb}.toes.{side}')]
            region=np.isin(young.b,bones);p=young.g[region]
            assert set(np.unique(p))=={build.MID['limb'],build.MID['claw']}
            results['paw-materials'][limb+'-'+side]={'dark':int(np.sum(p==build.MID['limb'])),'pale-claw':int(np.sum(p==build.MID['claw']))}
    for pose in ('standing','upright'):
        fur=[]
        for prefix in ('young','mane-033','mane-066','old'):
            mats=stats['models'][prefix+'-'+pose]['materials']
            fur.append(mats['fur']+mats['fur_hi'])
        assert fur[0]==0 and all(a<b for a,b in zip(fur,fur[1:]))
        results['fur-'+pose]=fur
    assert len(build.skeleton(3)[0])<=64
    (ROOT/'fit/verification.json').write_text(json.dumps(results,indent=2)+'\n')
    print('Five exact mesh/grid matches. Six planted paws standing, four upright. Protected mouth voxels match.')
if __name__=='__main__':verify()
