"""Native side-A retrace and whole-animal registered comparisons."""
import json
import sys
import numpy as np
from PIL import Image, ImageDraw, ImageChops, ImageFilter
from trace import ART, FIT, ROOT, KEYS
from measure import camera, font, bone_points, GROUND
from portrait import ARCHIVE, WORK, old_build

ROUNDS = [(3, ARCHIVE), (4, ROOT/'round-4'), (5, ROOT)]

STANDING_POINTS=[
 (779,138),(710,122),(552,57),(618,34),(646,130),(591,94),(420,247),(285,213),(18,159),
 (616,163),(584,256),(590,315),(611,355), (641,165),(636,257),(655,317),(681,351),
 (479,199),(461,249),(436,286),(449,354), (498,200),(517,250),(500,287),(518,348),
 (337,185),(323,242),(289,290),(304,354), (315,184),(280,236),(226,288),(233,348)]
# The spurious fourth support from the left is behind the belly and near hind calf.
EXTRA=[(402,241),(424,246),(415,262),(390,277),(385,290),(380,313),(382,326),(391,334),
       (396,344),(398,361),(339,362),(337,350),(334,339),(333,327),(330,309),(327,293),
       (327,276),(335,260),(345,247),(351,233)]
KEYS_BODY=('side-a','upright','elder-side-a','elder-upright-a')

def sections(im,scale):
    k=im.width/800
    def native(p):return tuple(np.rint(np.array(p)*k).astype(int).tolist())
    # Widths are perpendicular to the local segment where its edges are visible.
    cuts={'waist':[(412,128),(412,245)],'chest through foregirdle':[(597,99),(619,225)],
          'near foreleg at elbow':[(563,261),(612,257)],'near foreleg at wrist':[(572,317),(614,317)],
          'near mid hock':[(417,289),(458,292)],'near hind hock':[(272,292),(310,294)],
          'near forepaw with claws':[(570,359),(649,359)],'near hind paw with claws':[(273,355),(336,355)]}
    back=[(21,162),(74,165),(132,168),(203,168),(251,164),(294,154),(343,143),(384,147),
          (420,151),(459,148),(505,136),(541,122),(581,105),(610,100)]
    belly=[(32,168),(95,184),(153,196),(218,207),(275,216),(358,231),(391,236),
           (424,243),(493,249),(531,248),(568,241)]
    socks={'hind-near':[(272,298),(279,289),(293,287),(304,289),(310,297)],
           'mid-near':[(417,299),(426,289),(440,288),(450,290),(459,301)]}
    pts={'flank':(461,164),'back':(411,136),'belly':(532,234),'hind-paw':(290,345),
         'front-paw in painting':(601,347),'claw':(631,361)}
    out=Image.new('RGB',(im.width,im.height+76),GROUND);out.paste(im,(0,68),im)
    dr=ImageDraw.Draw(out);dr.text((16,9),'Veilhound   /   Measured sections of side A',font=font(31,True))
    screen=lambda p:(native(p)[0],native(p)[1]+68)
    for path,c in [(back,'#78edd4'),(belly,'#dbc1ed')]+[(path,'#fcb58a') for path in socks.values()]:
        dr.line([screen(p) for p in path],fill=c,width=3)
    data={}
    for i,(name,(p,q)) in enumerate(cuts.items(),1):
        ends=list(map(native,[p,q]));length=round(float(np.linalg.norm(np.subtract(*ends))*100/scale),2)
        data[name]={'endpoints_px':ends,'span_cm':length}
        dr.line((screen(p),screen(q)),fill='#ffd470',width=3);dr.text(screen(p),str(i),font=font(19,True),stroke_width=1,stroke_fill='black')
    (FIT/'standing-measurements.json').write_text(json.dumps(dict(source='veilhound-r3-side-a.png',pixels_per_m=scale,
        sections=data,upper_coat_seam_px=list(map(native,back)),belly_outline_and_inferred_crossings_px=list(map(native,belly)),
        visible_sock_edges_px={name:list(map(native,points)) for name,points in socks.items()},
        colour_samples={name:{'native_px':native(p),'srgb':im.getpixel(native(p))[:3]} for name,p in pts.items()}),indent=2)+'\n')
    out.save(FIT/'standing-coat-and-sections.png')

def trace():
    records=json.loads((ARCHIVE/'fit/landmarks.json').read_text())
    rec=records['side-a'];im=Image.open(ART/'veilhound-r3-side-a.png').convert('RGBA')
    k=im.width/800
    def native(p):return np.rint(np.array(p)*k).astype(int).tolist()
    pts=dict(zip(KEYS,map(native,STANDING_POINTS)))
    rec['landmarks_px']=pts;rec['extra-limb-polygon-native-px']=list(map(native,EXTRA))
    # Same chord and orthographic body angles for both generations.
    dxdy=np.array([pts['nose'][0]-pts['rump'][0],pts['rump'][1]-pts['nose'][1]])
    path=1.45*dxdy/np.linalg.norm(dxdy)
    rad=np.deg2rad(rec['projection_deg'])
    span=np.linalg.norm([path[0]*np.cos(rad[0]),path[1]*np.cos(rad[1])-path[0]*np.sin(rad[0])*np.sin(rad[1])])
    rec['pixels_per_m']=np.linalg.norm(dxdy)/span
    scale=rec['pixels_per_m']
    sections(im,scale)
    rec['landmarks_m_right_up']={name:((np.array(p)-pts['rump'])*[1,-1]/scale).round(5).tolist() for name,p in pts.items()}
    rec['scale_datum']='1.45 m nose to rump, pelvis and middle-plane floor'
    (FIT/'landmarks.json').write_text(json.dumps(records,indent=2)+'\n')
    alpha=Image.open(ARCHIVE/'fit/side-a-mask.png')
    region=Image.new('L',im.size);ImageDraw.Draw(region).polygon(list(map(tuple,rec['extra-limb-polygon-native-px'])),255)
    ignore=ImageChops.darker(region,alpha);ignore.save(FIT/'side-a-excluded-limb.png')
    mask=ImageChops.subtract(alpha,ignore);mask.save(FIT/'side-a-mask.png')
    out=Image.new('RGB',(im.width+370,im.height+60),GROUND);out.paste(im,(0,58),alpha)
    out.paste((134,81,82),(0,58,im.width,58+im.height),ignore)
    dr=ImageDraw.Draw(out);dr.text((20,10),'Veilhound   /   Standing side A',font=font(32,True))
    dr.text((im.width+6,9),'Native pixels',font=font(23,True))
    for i,(name,(x,y)) in enumerate(pts.items()):
        col='#ffc485' if name in rec['inferred'] else '#71ffe1'
        dr.ellipse((x-4,y+54,x+4,y+62),fill=col);dr.text((x+4,y+39),str(i+1),font=font(15),fill=col,stroke_width=1,stroke_fill='black')
        dr.text((im.width+5,46+i*23),f'{i+1}  {name}   {x}, {y}',font=font(16),fill=col)
    dr.text((20,out.height-28),'Muted red marks the excluded seventh limb. Amber marks inferred joints.',font=font(17))
    out.save(FIT/'side-a-landmarks.png')
    return records

def jobs(records):
    batch=[]
    for key in KEYS_BODY:
        rec=records[key];r,u,ppm,origin=camera(key,rec);w,h=rec['size_px'];pad=round(w*.12)
        centre=r*((w/2-origin[0])/ppm)+u*((origin[1]-h/2)/ppm)
        for n,root in ROUNDS:
            batch.append(dict(glb=str(root/('veilhound-'+rec['model']+'.glb')),out=str(WORK/f'body-{key}-{n}.png'),
                view=rec['projection_deg'],px_per_m=ppm,w=w+2*pad,h=h+2*pad,centre=centre.tolist(),samples=10))
    for idx in range(0,len(batch),4):(WORK/f'jobs-body-{idx//4}.json').write_text(json.dumps(batch[idx:idx+4]))

def outlined(pic,mask,colour):
    a=pic.copy().convert('RGBA')
    line=ImageChops.subtract(mask.filter(ImageFilter.MaxFilter(5)),mask.filter(ImageFilter.MinFilter(3)))
    a.paste((*colour,255),(0,0,*a.size),line)
    return a

def head_rectangle(rec, r, u, ppm, origin, pad):
    # One exclusion rectangle for all rounds, in the registered image. Include
    # painted head landmarks and every model head cube, with one pixel for AA.
    tags = ('nose', 'eye', 'veil-near', 'veil-far', 'skull')
    bounds = [np.array([rec['landmarks_px'][k] for k in tags]) + pad]
    for _, folder in ROUNDS:
        with np.load(folder / ('veilhound-' + rec['model'] + '.bones.npz')) as data:
            ids = [i for i,n in enumerate(data['names']) if n=='head' or n.startswith(('veil.','lip.'))]
            pitch = float(data['voxel_m'])
            xyz = (np.argwhere(np.isin(data['bone'],ids)) + data['lo'] + .5) * pitch
            uv = origin + pad + ppm * np.column_stack((xyz@r, -xyz@u))
            radius = .5 * ppm * pitch * np.array([np.abs(r).sum(), np.abs(u).sum()])
            bounds.append(np.array([uv.min(0)-radius, uv.max(0)+radius]))
    points = np.concatenate(bounds)
    return [*np.floor(points.min(0)-1).astype(int).tolist(), *np.ceil(points.max(0)+2).astype(int).tolist()]

def score():
    records=json.loads((FIT/'landmarks.json').read_text());out={}
    for key in KEYS_BODY:
        rec=records[key];r,u,ppm,origin=camera(key,rec);w,h=rec['size_px'];pad=round(w*.12)
        size=(w+2*pad,h+2*pad);target=Image.new('L',size);target.paste(Image.open(FIT/(key+'-mask.png')),(pad,pad))
        ignore=Image.new('L',size)
        if key=='side-a':ignore.paste(Image.open(FIT/'side-a-excluded-limb.png'),(pad,pad))
        art=Image.new('RGBA',size)
        src=Image.open(ART/(rec['source']+'.png')).convert('RGBA');src.putalpha(target.crop((pad,pad,w+pad,h+pad)))
        art.paste(src,(pad,pad))
        out[key]={}
        rect = head_rectangle(rec,r,u,ppm,origin,pad)
        x0,y0,x1,y1 = rect
        for n,root in ROUNDS:
            render=Image.open(WORK/f'body-{key}-{n}.png').convert('RGBA')
            mm=render.getchannel('A').point(lambda x:255 if x>=128 else 0)
            am,mo,valid=np.asarray(target)>0,np.asarray(mm)>0,np.asarray(ignore)==0
            iou=np.sum(am&mo&valid)/np.sum((am|mo)&valid)
            file=root/('veilhound-'+rec['model']+'.bones.npz');bp=bone_points(file)
            if n==4:
                fourth=old_build(ROOT/'round-4')
                with np.load(file) as b:mat=b['matrices'][list(b['names']).index('head')]
                bp['eye']=(mat@[*np.array(fourth.OPTIC_C)*[1,1,-1],1])[:3]
            ds={};uv={}
            for tag,p in rec['landmarks_px'].items():
                q=origin+ppm*np.array([r@bp[tag],-u@bp[tag]])
                uv[tag]=q.round(2).tolist();ds[tag]=round(np.linalg.norm(q-p)*100/ppm,3)
            out[key][f'round-{n}']=dict(iou=round(float(iou),5),mean_cm=round(float(np.mean(list(ds.values()))),3),landmark_error_cm=ds,projected_native_px=uv)
            body_valid = valid.copy()
            body_valid[y0:y1,x0:x1] = False
            body_ious = np.sum(am&mo&body_valid)/np.sum((am|mo)&body_valid)
            limb_trunk = {k:e for k,e in ds.items() if k not in ('nose','eye','veil-near','veil-far','skull')}
            out[key][f'round-{n}']['body_only'] = dict(iou=round(float(body_ious),5),
                mean_cm=round(float(np.mean(list(limb_trunk.values()))),3),landmarks=list(limb_trunk),
                excluded_head_rectangle_padded_px=rect)
            box=ImageChops.lighter(target,mm).getbbox()
            left=outlined(render,target,(101,250,213)).crop(box)
            right=outlined(art,ImageChops.subtract(mm,ignore),(255,174,103)).crop(box)
            tile=Image.new('RGB',(left.width*2+12,left.height+55),GROUND)
            tile.paste(left,(0,55),left);tile.paste(right,(left.width+12,55),right)
            ImageDraw.Draw(tile).text((12,9),f'Veilhound   /   {key}   /   Round {n}     IoU {iou:.3f}     {np.mean(list(ds.values())):.1f} cm',font=font(29,True))
            tile.save(FIT/f'{key}-overlay-round-{n}.png')
        print(key,[(q['iou'],q['mean_cm']) for q in out[key].values()])
    (FIT/'body-scores.json').write_text(json.dumps(out,indent=2)+'\n')
if __name__=='__main__':
    if sys.argv[1]=='jobs':jobs(trace())
    else:score()
