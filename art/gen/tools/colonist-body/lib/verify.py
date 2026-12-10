"""Verify the serialized candidates, including contact speed from the actual clip channels."""
import json,struct
from pathlib import Path
import numpy as np
from rig import WORK,PITCH,D
from build import voxkit

def rotation(q):
    x,y,z,w=q
    return np.array([[1-2*(y*y+z*z),2*(x*y-z*w),2*(x*z+y*w)],
                     [2*(x*y+z*w),1-2*(x*x+z*z),2*(y*z-x*w)],
                     [2*(x*z-y*w),2*(y*z+x*w),1-2*(x*x+y*y)]])
def verify(build):
    path=WORK/('colonist-body-'+build)
    data=np.load(path.with_suffix('.bones.npz'));g=data['material'];b=data['bone'];lo=data['lo'];label=data['label'];colours=list(data['label_srgb'])
    names=data['names'].tolist();par=data['parents'];J=data['joints_m']
    ref=D  # BODY-FIT: the donor skeleton this body was built on
    for k in ['names','joints_m','parents']: assert np.array_equal(data[k][:21],ref[k])
    assert len(names)==23 and names[21:]==['hold.R','hold.L'] and np.allclose(data['matrices'],np.eye(4))
    assert float(data['voxel_m'])==PITCH and np.array_equal(b!=255,g!=0)
    assert [par[-2],par[-1]]==[names.index('arm.hand.'+s) for s in ('R','L')]
    for i in (21,22):assert b[tuple(np.floor(J[i]/PITCH).astype(int)-lo)]==par[i]
    piece=data['piece'];head=names.index('head')
    # The head and hair are the head bone's, and only they are.
    assert np.array_equal(b==head,piece) and not np.any((b>=17)&(b<255))
    occ=g!=0
    # Every cell is joined face to face to the pelvis but loose hair (a piece's own cells).
    loose=occ&~voxkit.main_piece(occ,np.argwhere(b==0)[0])
    assert not np.any(loose&~piece) and int(loose.sum())==int(data['loose_cells'])
    # A piece's every corner: those vertices are weighted wholly to the head bone.
    whole=np.zeros(np.array(g.shape)+1,bool)
    for o in np.ndindex(2,2,2):
        whole[tuple(slice(k,k+n) for k,n in zip(o,g.shape))]|=piece
    inner=occ.copy();pad=np.pad(occ,1)
    for d in range(3):
        for off in (0,2):
            sl=[slice(1,-1)]*3;sl[d]=slice(off,off+g.shape[d])
            inner&=pad[tuple(sl)]
    assert np.all(g[inner]!=3) and np.array_equal(label==1,g==3) and np.array_equal(label>1,(g==1)|(g==2)|(g==4))
    raw=path.with_suffix('.glb').read_bytes();magic,ver,total,jl,kind=struct.unpack_from('<4sIII4s',raw)
    assert (magic,ver,total,kind)==(b'glTF',2,len(raw),b'JSON')
    doc=json.loads(raw[20:20+jl]);start=28+jl
    def read(i):
        a=doc['accessors'][i];v=doc['bufferViews'][a['bufferView']]
        dim={'MAT4':16,'VEC4':4,'VEC3':3,'SCALAR':1}[a['type']]
        ty={5126:'<f4',5125:'<u4',5121:'u1'}[a['componentType']]
        return np.frombuffer(raw,ty,a['count']*dim,start+v.get('byteOffset',0)).reshape(-1,dim)
    sk=doc['skins'][0];jn=sk['joints'];nd=doc['nodes']
    assert [nd[i]['name'] for i in jn]==names
    T=J*np.array([1,1,-1]);inv=read(sk['inverseBindMatrices']).reshape(-1,4,4).transpose(0,2,1)
    bind=np.tile(np.eye(4),(23,1,1));bind[:,:3,3]=T
    assert np.allclose(inv@bind,np.eye(4),atol=1e-7)
    for i in range(23):
        assert np.allclose(nd[jn[i]]['translation'],T[i]-(T[par[i]] if par[i]>=0 else 0))
        if par[i]>=0:assert jn[i] in nd[jn[par[i]]]['children']
    prims=doc['meshes'][0]['primitives'];seen=np.zeros(g.shape+(6,),bool)
    for p in prims:
        at=p['attributes']
        w=read(at['WEIGHTS_0']);j=read(at['JOINTS_0'])
        assert np.allclose(w.sum(axis=1),1) and np.all(w>=0) and np.max(j)<len(jn)
        pos=read(at['POSITION'])*[1,1,-1]/PITCH-lo
        assert np.allclose(pos,np.rint(pos))
        hv=whole[tuple(np.rint(pos).astype(int).T)]
        assert np.all(j[hv,0]==head) and np.allclose(w[hv,0],1),"a head vertex not wholly the head bone's"
        normals=read(at['NORMAL'])*[1,1,-1]
        idx=read(p['indices']).reshape(-1,6)
        assert np.array_equal(idx[:,0],idx[:,3]) and np.array_equal(idx[:,2],idx[:,4])
        corners=pos[idx[:,[0,1,2,5]]]
        n=normals[idx[:,0]];center=corners.mean(1)
        owner=np.floor(center-.5*n).astype(int)
        lab=doc['materials'][p['material']]['extras']['label']
        assert np.all(label[tuple(owner.T)]==lab)
        check=np.cross(corners[:,1]-corners[:,0],corners[:,2]-corners[:,1])
        assert np.array_equal(-check,n)
        direction=(abs(n).argmax(1)*2+(n.sum(1)>0)).astype(int)
        seen[(*owner.T,direction)]=True
        assert np.allclose(read(at['COLOR_0']),voxkit.srgb_linear(colours[lab-1]),rtol=2e-6)
    for d in range(3):
        for sign in (-1,1):
            sl=[slice(1,-1)]*3;sl[d]=slice(1+sign,1+sign+g.shape[d])
            assert np.array_equal(seen[...,2*d+int(sign>0)],occ&~pad[tuple(sl)])
    assert [a['name'] for a in doc['animations']]==['rest','walk']
    for clip in doc['animations']:
        tracks={}
        for ch in clip['channels']:
            sampler=clip['samplers'][ch['sampler']];times=read(sampler['input']).ravel()
            tr=read(sampler['output'])
            assert np.array_equal(tr[0],tr[-1]) and np.all(np.diff(times)>0)
            tracks[(ch['target']['node'],ch['target']['path'])]=tr
        speed=[]
        for k,t in enumerate(times):
            world=[]
            for i,node in enumerate(jn):
                rel=np.eye(4);rel[:3,3]=tracks[(node,'translation')][k] if (node,'translation') in tracks else nd[node]['translation']
                q=tracks[(node,'rotation')][k] if (node,'rotation') in tracks else nd[node].get('rotation',[0,0,0,1])
                assert np.isclose(np.linalg.norm(q),1)
                rel[:3,:3]=rotation(q);world.append(world[par[i]]@rel if par[i]>=0 else rel)
            speed.append([world[names.index('leg.foot.'+s)][:3,3] for s in ('R','L')])
        if clip['name']=='walk':
            assert np.isclose(times[-1],.6)
            v=np.diff(speed,axis=0)/np.diff(times)[:,None,None]
            for si in range(2):
                phase=(times[:-1]/times[-1]+si*.5)%1
                support=phase<.54-1/(len(times)-1)
                assert np.allclose(v[support,si],[-1,0,0],atol=4e-5)
    # The clothes (skin-palette.json `clothes`) and every other kept colour keep their colour in every tone: none is a
    # skin key, nor shares a key's game palette bin (the game swaps colours by bin), and skin.json lists them as kept.
    pal=json.loads((Path(__file__).resolve().parents[1]/'skin-palette.json').read_text())
    sk=json.loads((WORK/f'skin-{build}.json').read_text())
    binof=lambda h:tuple(((int(h[i:i+2],16)>>2)<<2)+2 for i in (0,2,4))
    keys={binof(k) for k in sk['drawn']}
    clothes=pal['clothes']['colours']
    assert set(clothes)<=set(sk['kept']['colours']),'a garment colour not kept in skin.json'
    for c in sk['kept']['colours']:
        assert c not in sk['drawn'] and binof(c) not in keys,f'{build}: kept colour {c} ({"a garment" if c in clothes else "not clothes"}) shares a skin key\'s palette bin'
    print(build,'garment colours',len(clothes),'clear of the',len(keys),'skin keys\' bins')
    print(build,'bind W/D/H',g.shape[::-1][0],g.shape[0],g.shape[1],'height',int(lo[1]+np.flatnonzero(occ.any((0,2))).max()+1),'cells (to the crown)','occupied',occ.sum(),'loose hair',int(loose.sum()),'surface',(occ&~inner).sum(),
          'paint',np.sum(g==3),'faces',seen.sum(),'measured stance 1.000 m/s')
if __name__=='__main__':
    import sys;verify(sys.argv[1])
