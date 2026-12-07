"""Orthographic registration, reciprocal outlines, IoU and projected landmark errors."""
import json
import math
import os
import sys
from pathlib import Path
import numpy as np
from PIL import Image, ImageDraw, ImageChops, ImageFilter, ImageFont
from trace import FIT, ROOT, DATA, PAIRS, read_view, joint_labels

WORK=ROOT/'work'
GROUND=(26,21,49)
ART_LINE=(74,250,211)
MODEL_LINE=(255,160,79)
FONTS='/usr/share/fonts/TTF/DejaVuSans'
def font(size,bold=False):
    return ImageFont.truetype(FONTS+('-Bold' if bold else '')+'.ttf',size)
# Floor at the animal's middle plane, averaged across the slightly elevated view.
FLOOR={'standing':453,'upright':511,'side-a':365,'upright-a':511,'upright-b':514,
       'elder-side-a':355,'elder-side-b':362,'elder-upright-a':642,'elder-upright-b':682,'artbook':443}
def camera(key,rec):
    yaw,elev=np.deg2rad(rec['projection_deg'])
    r=np.array([np.cos(yaw),0,np.sin(yaw)])
    u=np.array([-np.sin(yaw)*np.sin(elev),np.cos(elev),np.cos(yaw)*np.sin(elev)])
    size=np.array(rec['size_px']);scale=rec['pixels_per_m'];pts=rec['landmarks_px'];k=size[0]/800.
    # Registration uses the same physical pelvic datum and floor for BOTH rounds.
    if key=='head-front':
        eye=(np.array(pts['eye'])+pts['eye-far'])/2
        datum=np.array([.722,.7295,0])
        origin=eye-np.array([datum@r,-datum@u])*scale
    else:
        datum=np.array([-.579,.510,-.100 if 'three-quarter' in key or 'elder-upright' in key else 0.])
        origin=np.array(pts['rump'])-scale*np.array([datum@r,-datum@u])
        if key in FLOOR and key!='artbook' and 'elder-upright' not in key:origin[1]=FLOOR[key]*k
    return r,u,scale,np.asarray(rec.get("origin_px",origin))
def heads():
    import importlib.util
    import build
    spec=importlib.util.spec_from_file_location('previous_veilhound',ROOT/'round-2'/'build.py')
    previous=importlib.util.module_from_spec(spec)
    spec.loader.exec_module(previous)
    for n,package in [(2,previous),(3,build)]:
        v=package.Body('standing')
        head_ids=[i for i,name in enumerate(v.names) if name=='head' or name.startswith(('lip.','veil.'))]
        trimmed=np.where(np.isin(v.b,head_ids),v.g,0)
        package.K.write_glb(str(WORK/f'head-round-{n}.glb'),trimmed,v.lo,package.VOX,package.MATERIALS,'Veilhound head')

def jobs(records,keys,preview=False):
    alljobs=[]
    for key in keys:
        rec=records[key];r,u,scale,origin=camera(key,rec);w,h=rec['size_px'];pad=round(w*.12)
        center=r*((w/2-origin[0])/scale)+u*((origin[1]-h/2)/scale)
        k=min(1.,800/w) if preview else 1.
        for n in (2,3):
            folder=ROOT/'round-2' if n==2 else ROOT
            path=WORK/f'head-round-{n}.glb' if key=='head-front' else folder/('veilhound-'+rec['model']+'.glb')
            alljobs.append(dict(glb=str(path),out=str(WORK/f'fit-{key}-{n}.png'),
               w=round((w+2*pad)*k),h=round((h+2*pad)*k),px_per_m=scale*k,view=rec['projection_deg'],centre=center.tolist(),samples=6 if preview else 12))
    # Split so a full native-resolution batch completes comfortably within its timeout.
    for i in range(0,len(alljobs),4):
        (WORK/f'fit-jobs-{i//4}.json').write_text(json.dumps(alljobs[i:i+4]))
    print((len(alljobs)+3)//4,'render batches')
def bone_points(path):
    with np.load(path) as data:
        bones=data['bone'];names=list(data['names']);lo=data['lo'];vox=float(data['voxel_m']);joints=data['joints_m'];mats=data['matrices']
    def world(name,rest):
        return (mats[names.index(name)]@[*rest,1])[:3]
    def joint(name):
        return world(name,joints[names.index(name)])
    def cells(name):
        return (np.argwhere(bones==names.index(name))+lo+.5)*vox
    eye=(.722,.7295,.071)
    pts={'eye':world('head',(eye[0],eye[1],-eye[2])),'eye-far':world('head',eye),
         'skull':world('head',(.548,.713,0)),'nose':world('head',(.871,.644,0)),
         'chin':world('head',(.665,.611,0))}
    for side,which in [('L','near'),('R','far')]:
        for name,key in [('veil.','veil-'),('veil.petal.','petal-')]:
            a=cells(name+side); rest=(a-mats[names.index(name+side),:3,3])@mats[names.index(name+side),:3,:3]
            pts[key+which]=a[rest[:,0]<rest[:,0].min()+.012].mean(0)
        for limb in ('front','mid','hind'):
            for seg,label in zip(('upper','lower','foot','paw'),joint_labels(limb)):
                bone=f'{limb}.{seg}.{side}'
                if seg=='paw':
                    pad=cells(bone)
                    toes=f'{limb}.toes.{side}'
                    if toes in names:pad=np.concatenate([pad,cells(toes)])
                    value=(pad.max(0)+pad.min(0))/2
                else:value=joint(bone)
                pts[f'{limb}-{which}-{label}']=value
    tail=cells('tail.6');pts['tail']=tail[tail[:,0]<tail[:,0].min()+vox*1.1].mean(0)
    # Surface points are selected in rest anatomy and carried by their actual owner.
    # Rump is the caudal edge of the near haunch at mid-hip. Withers and waist
    # are the dorsal and ventral midline on their marked longitudinal sections.
    def surface(nameset,xband,yband,axis,sign,zrange):
        pp=[];rr=[]
        for name in nameset:
            i=names.index(name); a=cells(name);rest=(a-mats[i,:3,3])@mats[i,:3,:3]
            valid=(rest[:,0]>=xband[0])&(rest[:,0]<=xband[1])&(rest[:,1]>=yband[0])&(rest[:,1]<=yband[1])&(rest[:,2]>=zrange[0])&(rest[:,2]<=zrange[1])
            pp.append(a[valid]);rr.append(rest[valid])
        pp=np.concatenate(pp);rr=np.concatenate(rr);v=sign*rr[:,axis]
        return pp[v>=v.max()-.006].mean(0)
    trunk=[n for n in names if n=='root' or n.startswith(('spine.','chest.','neck.'))]
    pts['withers']=surface(trunk,(.27,.43),(.6,1.),1,1,(-.035,.035))
    pts['belly']=surface(trunk,(-.25,-.19),(.2,.56),1,-1,(-.035,.035))
    pts['rump']=surface(['hind.upper.L'],(-.8,-.3),(.43,.55),0,-1,(-.24,-.06))
    return pts
def overlay(key,rec):
    art,_,_,pts=read_view(key);mask=Image.open(FIT/(key+'-mask.png'))
    rr,uu,scale,origin=camera(key,rec); out={}
    panels=[]
    for n in (2,3):
        model=Image.open(WORK/f'fit-{key}-{n}.png').convert('RGBA')
        w,h=model.size;pad=round(art.width*.12);k=w/(art.width+2*pad)
        # Use the same threshold and raster extent. Only head-front has an ROI.
        mm=model.getchannel('A').point(lambda x:255 if x>=128 else 0)
        asize=(art.width+2*pad,art.height+2*pad)
        am=Image.new("L",asize);am.paste(mask,(pad,pad));am=am.resize((w,h),Image.Resampling.NEAREST)
        ai=Image.new("RGBA",asize);ai.paste(art,(pad,pad));ai=ai.resize((w,h),Image.Resampling.LANCZOS)
        ar=np.asarray(am)>0;mo=np.asarray(mm)>0
        iou=float(np.sum(ar&mo)/np.sum(ar|mo))
        def outlined(pic,base_mask,outline,col):
            panel=Image.new('RGB',pic.size,GROUND);panel.paste(pic,mask=base_mask)
            edge=ImageChops.subtract(outline.filter(ImageFilter.MaxFilter(3)),outline.filter(ImageFilter.MinFilter(3 if w<=900 else 5)))
            panel.paste(col,(0,0,*pic.size),edge)
            return panel
        a=outlined(ai,am,mm,MODEL_LINE);b=outlined(model,mm,am,ART_LINE)
        crop=ImageChops.lighter(am,mm).getbbox()
        crop=(max(0,crop[0]-10),max(0,crop[1]-10),min(a.width,crop[2]+10),min(a.height,crop[3]+10))
        a=a.crop(crop);b=b.crop(crop)
        folder=ROOT/'round-2' if n==2 else ROOT
        landmarks=bone_points(folder/('veilhound-'+rec['model']+'.bones.npz'))
        distances={}; projected={}
        for name,xy in pts.items():
            p=landmarks[name]
            uv=origin+np.array([p@rr,-p@uu])*scale
            projected[name]=uv.round(2).tolist()
            distances[name]=round(float(np.linalg.norm(uv-xy)*100/scale),2)
        out[f'round-{n}']=dict(iou=round(iou,5),landmark_error_cm=distances,projected_px=projected,
            mean_cm=round(np.mean(list(distances.values())),2),intersection_px=int((ar&mo).sum()),union_px=int((ar|mo).sum()))
        panel=Image.new('RGB',(a.width*2+8,a.height+52),GROUND);panel.paste(b,(0,52));panel.paste(a,(a.width+8,52))
        d=ImageDraw.Draw(panel);d.text((8,8),f'R{n}   Art on model   /   IoU {iou:.3f}',font=font(max(10,min(23,a.width//24)),True),fill=ART_LINE)
        d.text((a.width+15,8),'Model outline on art',font=font(max(10,min(23,a.width//24)),True),fill=MODEL_LINE)
        panel.save(FIT/f'{key}-overlay-round-{n}.png')
        panels.append(panel)
    return out
def sheet(scores):
    canvas=Image.new('RGB',(2060,1460),GROUND);d=ImageDraw.Draw(canvas)
    d.rectangle((0,0,2060,142),fill=(55,40,91));d.text((35,15),'Veilhound   /   Side silhouette fit',font=font(52,True),fill='white')
    d.text((36,91),'Mint traces the artwork on the voxel render. Amber traces the voxel render on the artwork.',font=font(25),fill=(226,219,249))
    for i,key in enumerate(('standing','upright')):
        for j,n in enumerate((2,3)):
            score=scores[key][f'round-{n}'];x=28+j*1010;y=157+i*638
            d.text((x+8,y),f'{key.capitalize()}    /    Round {n}    /    IoU {score["iou"]:.3f}',font=font(33,True),fill='white')
            d.text((x+8,y+51),f'Mean landmark error  {score["mean_cm"]:.1f} cm',font=font(23),fill=(201,194,226))
            p=Image.open(FIT/f'{key}-overlay-round-{n}.png');p=p.crop((0,52,p.width,p.height))
            # Stack reciprocal overlays vertically to keep the profiling scale legible.
            for t in (0,1):
                tile=p.crop((0 if t==0 else (p.width+8)//2,0,(p.width-8)//2 if t==0 else p.width,p.height))
                tile.thumbnail((976,257),Image.Resampling.LANCZOS);canvas.paste(tile,(x+(980-tile.width)//2,y+93+t*263))
    canvas.save(ROOT/'veilhound-round-3-overlay-sheet.png')
if __name__=='__main__':
    records=json.loads((FIT/'landmarks.json').read_text())
    command=sys.argv[1];keys=sys.argv[2:] or list(records)
    if command=='heads':heads()
    elif command in ('jobs','preview'):jobs(records,keys,command=='preview')
    else:
        scores={key:overlay(key,records[key]) for key in keys}
        (FIT/'scores.json').write_text(json.dumps(scores,indent=2)+'\n')
        if 'standing' in scores and 'upright' in scores:sheet(scores)
        print({k:[v[i]['iou'] for i in ('round-2','round-3')] for k,v in scores.items()})
