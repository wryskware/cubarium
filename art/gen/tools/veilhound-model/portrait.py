"""Digitise the seven head portraits and measure like-for-like projections of their voxel surfaces."""
import importlib.util
import itertools
import json
import math
import sys
from pathlib import Path

import numpy as np
from PIL import Image, ImageChops, ImageDraw, ImageFilter, ImageFont
import build
from trace import ART, BOOK, FIT, ROOT, read_view, axes_for

WORK=ROOT/'work'
ARCHIVE=ROOT/'round-3'
# A 400-unit-wide digitising crop for each source. The boxes themselves are
# in the earlier digitiser's 800-wide whole-plate coordinates.
# Short triples of paths follow visible plate boundaries, including seams inside the head.
# Each feature point and path is exported in native source pixels.
VIEWS={
 'side-a':dict(box=(535,5,795,200),camera=(5,4),nose=(377,201),seam=(368,204),
  near=(27,81),far=(127,47),gap=(229,83),rim=(341,196),petal=(168,145),cheek=(244,215),
  base=(163,143),neck=[(84,136),(129,134),(161,142),(254,228),(239,245),(228,266)],
  eyes=[(268,182)],muzzle=[(319,189),(296,213)],
  paths=[[(27,81),(57,65),(112,62),(172,65),(241,87),(295,116),(337,152),(361,176),(359,189),(344,196),(327,192),(303,171),(274,153),(234,146),(175,142),(117,137),(61,114),(34,94)],
         [(127,47),(154,40),(205,43),(253,54),(288,70),(312,88),(332,116),(337,132),(308,109),(277,93),(236,82),(189,72),(149,59)],
         [(169,143),(223,146),(246,148),(236,165),(233,189),(243,206),(259,215),(219,209),(187,191),(170,169)]]),
 'artbook':dict(box=(517,65,753,242),camera=(21,9),nose=(369,247),seam=(352,266),
  near=(33,54),far=(134,43),gap=(197,78),rim=(328,241),petal=(152,158),cheek=(224,237),
  base=(151,152),neck=[(54,109),(94,115),(149,146),(229,256),(224,270),(224,286)],
  eyes=[(247,204)],muzzle=[(312,236),(229,246)],
  paths=[[(33,54),(56,49),(112,51),(183,65),(244,90),(286,119),(320,158),(345,197),(350,222),(343,237),(328,241),(306,235),(292,223),(272,198),(245,181),(200,159),(152,148),(103,122),(63,88)],
         [(134,43),(154,42),(194,47),(246,61),(302,86),(341,118),(359,156),(365,179),(340,151),(294,119),(250,99),(204,83),(160,60)],
         [(154,154),(166,149),(204,161),(201,177),(195,202),(201,225),(223,238),(198,228),(168,208),(153,186)]]),
 'three-quarter-a':dict(box=(502,65,762,325),camera=(40,32),nose=(348,312),seam=(289,351),
  near=(39,60),far=(162,25),gap=(276,158),rim=(296,319),petal=(55,135),cheek=(179,306),
  base=(122,226),neck=[(24,122),(50,119),(82,126),(195,319),(182,347),(160,367)],
  eyes=[(208,279),(355,252)],muzzle=[(339,289),(196,315)],
  paths=[[(39,60),(48,49),(91,50),(147,62),(188,84),(224,122),(257,170),(276,222),(278,261),(270,256),(250,217),(214,181),(159,153),(97,136),(75,126),(55,97)],
         [(162,25),(187,23),(238,34),(278,55),(306,85),(322,118),(335,177),(338,236),(335,260),(310,206),(285,163),(268,120),(230,82),(191,52)],
         [(55,135),(77,135),(136,148),(187,166),(232,196),(258,231),(278,275),(279,290),(258,272),(234,253),(199,241),(152,233),(100,218),(72,191),(56,154)]]),
 'three-quarter-b':dict(box=(455,72,735,352),camera=(43,31),nose=(346,296),seam=(318,307),
  near=(103,66),far=(178,39),gap=(205,80),rim=(297,296),petal=(56,105),cheek=(190,293),
  base=(144,203),neck=[(21,126),(40,121),(60,122),(210,301),(192,313),(175,337)],
  eyes=[(220,257),(343,234)],muzzle=[(335,270),(215,298)],
  paths=[[(103,66),(111,58),(144,56),(179,61),(222,82),(265,121),(294,165),(315,210),(326,250),(334,275),(322,289),(298,296),(282,292),(268,279),(249,250),(219,205),(177,155),(138,111)],
         [(178,39),(192,35),(232,39),(270,57),(299,81),(316,108),(328,147),(331,186),(325,215),(312,174),(291,139),(263,106),(225,75)],
         [(56,105),(67,97),(91,96),(134,111),(178,133),(219,164),(255,202),(275,241),(280,259),(269,249),(237,229),(196,216),(147,204),(104,184),(77,157),(60,128)]]),
 'mouth-t2':dict(box=(60,0,404,258),camera=(35,11),nose=(367,248),seam=(326,269),
  near=(22,80),far=(134,29),gap=(241,88),rim=(329,231),petal=(143,154),cheek=(212,225),
  base=(115,143),neck=[(87,135),(94,159),(116,178),(224,238),(246,256),(268,272)],
  eyes=[(242,193),(367,189)],muzzle=[(346,229),(226,231)],
  paths=[[(22,80),(33,65),(64,52),(116,50),(163,55),(215,73),(257,93),(289,122),(316,160),(333,199),(344,221),(331,231),(314,230),(291,216),(271,191),(241,174),(201,160),(151,152),(104,143),(61,123),(32,98)],
         [(134,29),(153,25),(194,28),(240,40),(283,60),(320,87),(344,120),(356,154),(355,180),(340,144),(315,124),(277,104),(236,85),(188,63)],
         [(145,156),(160,152),(204,161),(199,175),(199,196),(210,217),(227,229),(199,222),(171,208),(151,185)]]),
 'mouth-t1':dict(box=(60,0,404,258),camera=(35,11),nose=(366,246),seam=(326,266),
  near=(21,78),far=(140,28),gap=(247,89),rim=(330,229),petal=(144,153),cheek=(215,223),
  base=(115,142),neck=[(91,135),(97,158),(119,176),(226,237),(248,254),(272,269)],
  eyes=[(240,193),(365,190)],muzzle=[(344,226),(226,230)],
  paths=[[(21,78),(31,63),(68,51),(115,49),(166,54),(217,71),(258,91),(288,118),(316,157),(338,200),(349,220),(337,229),(316,228),(290,211),(273,189),(242,173),(199,158),(150,151),(99,140),(56,119),(29,94)],
         [(140,28),(159,24),(198,27),(244,40),(289,60),(322,87),(347,121),(353,151),(352,178),(337,142),(314,123),(277,104),(235,84),(188,60)],
         [(146,155),(161,151),(204,159),(197,176),(199,197),(210,216),(229,226),(199,220),(170,206),(151,183)]]),
 'upright-a':dict(box=(451,-14,691,166),camera=(9,5),nose=(361,166),seam=(341,181),
  near=(43,91),far=(132,50),gap=(230,82),rim=(325,166),petal=(54,160),cheek=(239,185),
  base=(165,134),neck=[(136,163),(128,186),(127,207),(256,198),(248,207),(244,229)],
  eyes=[(259,156)],muzzle=[(344,163),(254,186)],
  paths=[[(43,91),(53,82),(85,71),(127,66),(175,66),(221,74),(269,91),(310,117),(337,142),(345,157),(337,165),(322,167),(305,157),(283,144),(252,134),(211,132),(163,133),(119,129),(76,116),(51,101)],
         [(132,50),(148,45),(189,45),(227,50),(262,60),(298,80),(319,101),(333,124),(311,104),(279,88),(244,78),(201,67),(160,59)],
         [(54,160),(62,149),(86,135),(114,126),(143,130),(174,132),(177,160),(157,167),(125,173),(88,173),(64,169)]]),
}

def source(key):
    if key.startswith('mouth'):
        return Image.open(ART.parent/'r2'/('veilhound-r2-'+key+'-a.png')).convert('RGBA')
    return read_view(key)[0]

def local(key):
    im=source(key)
    box=np.rint(np.array(VIEWS[key]['box'])*im.width/800).astype(int)
    k=(box[2]-box[0])/400
    return im.crop(tuple(box)),box,k

def components(mask):
    # Connected colour islands are disjoint across the dark outline in these paintings.
    im=Image.fromarray(mask.astype(np.uint8)).copy()
    while im.getbbox():
        ar=np.asarray(im)
        y,x=np.argwhere(ar)[0]
        ImageDraw.floodfill(im,(int(x),int(y)),2)
        hit=np.asarray(im)==2
        yield hit
        im=Image.fromarray(np.where(hit,0,np.asarray(im)).astype(np.uint8)).copy()

def eyes_from_pixels(rgb,centres,k):
    r,g,b=rgb[:,:,:3].astype(float).transpose(2,0,1)
    mask=(r>135)&(g<.80*r)&(b>130)&(g<.77*b)
    # Fill internal highlights before measuring the visible oval.
    mask=Image.fromarray(mask.astype(np.uint8)*255)
    groups=[a for a in components(np.asarray(mask)>0) if a.sum()>10]
    result=[]
    for p in centres:
        xy=np.array(p)*k
        chosen=min(groups,key=lambda a: np.linalg.norm(np.argwhere(a).mean(0)[::-1]-xy))
        result.append(chosen)
    return result

def edgepoints(mask):
    ys,xs=np.where(mask)
    def extreme(a,b,mode,rev):
        lim=mode(a)
        sel=abs(a-lim)<2
        v=[float(lim),float(np.median(b[sel]))]
        return v[::-1] if rev else v
    return dict(left=extreme(xs,ys,min,False),right=extreme(xs,ys,max,False),
                top=extreme(ys,xs,min,True),bottom=extreme(ys,xs,max,True))

def jaw_junction(blue):
    """Upper/lower edge on a narrow section just inside the rear of the cyan cheek."""
    y,x=np.where(blue)
    section=x.min()+.12*(x.max()-x.min())
    sel=np.abs(x-section)<=max(1,.012*(x.max()-x.min()))
    return {name:np.array([np.median(x[sel]),which(y[sel])]) for name,which in
            [('muzzle-join-top',np.min),('muzzle-join-low',np.max)]}

def cleft(label,near,far):
    """Find exterior air with the far hood above it and the near hood below.
    If the sheets overlap all the way to the rear, report their first overlap.
    """
    outside=Image.fromarray(np.uint8(label==0)).copy()
    ImageDraw.floodfill(outside,(0,0),2)
    air=np.asarray(outside)==2
    # Each run of air must have two identifiable banks. This excludes open
    # sky, the underside of the jaw, and the notch below the secondary petal.
    openings=air[1:]&~air[:-1]&np.isin(label[:-1],(3,5))
    closings=air[:-1]&~air[1:]&np.isin(label[1:],(2,4))
    for x in np.flatnonzero(openings.any(0)&closings.any(0))[::-1]:
        for upper in np.flatnonzero(openings[:,x]):
            filled=np.flatnonzero(~air[upper+1:,x])
            if len(filled):
                lower=upper+filled[0]
                if lower-upper>=3 and closings[lower,x]:return np.array([x,(upper+lower)/2])
    overlap=near&far
    if overlap.any():
        y,x=np.where(overlap);tip=x.min()
        return np.array([tip,np.median(y[x<=tip+1])])
    x1=np.argwhere(near).mean(0)[::-1];x2=np.argwhere(far).mean(0)[::-1]
    return (x1+x2)/2

def art_data(key):
    data=VIEWS[key]
    im,box,k=local(key)
    pts={name:np.array(data[src])*k for name,src in
         [('muzzle-tip','nose'),('mouth-seam','seam'),('lobe-near','near'),('lobe-far','far'),
          ('central-gap','gap'),('hood-rim','rim'),('petal-near','petal'),('cheek','cheek'),('skull-base','base')]}
    for name,p in zip(('muzzle-join-top','muzzle-join-low'),data['muzzle']): pts[name]=np.array(p)*k
    eyes=eyes_from_pixels(np.array(im),data['eyes'],k)
    for label,a in zip(('near','far'),eyes):
        for name,pt in edgepoints(a).items(): pts['eye-'+label+'-'+name]=np.array(pt)
    # Isolate light petal, blue muzzle and pink eye pigments inside a hand-traced
    # envelope. Close one outline width and fill the dark sockets between pigments.
    ar=np.array(im);r,g,b=ar[:,:,:3].astype(float).transpose(2,0,1)
    pigment=(ar[:,:,3]>=128)&(((r>123)&(g>112)&(b>150))|((b>105)&(b>1.24*r)&(g>1.33*r))|((r>125)&(b>140)&(g<r*.52)))
    fence=Image.new('L',im.size)
    # Upper/side bounds use the source alpha; this polygon follows the underside
    # where pale coat and neck continue behind the isolated head.
    
    # A generous leftward region includes the full rear tip of the lower petal.
    anchors={'side-a':[(75,131),(157,143),(168,164),(193,197),(229,211),(273,218),(306,225),(340,239),(382,228)],
      'artbook':[(80,111),(142,148),(152,190),(185,225),(223,242),(240,265),(294,290),(380,288)],
      'upright-a':[(39,166),(79,180),(133,176),(170,164),(195,179),(235,191),(256,194),(269,205),(326,211),(369,190)],
      'mouth-t1':[(72,130),(130,154),(142,179),(161,201),(192,220),(222,228),(248,247),(294,264),(347,294),(382,285)],
      'mouth-t2':[(72,132),(129,155),(142,180),(162,201),(191,221),(221,229),(248,249),(292,268),(345,297),(384,287)],
      'three-quarter-a':[(45,165),(80,211),(121,230),(120,253),(136,285),(164,306),(195,316),(209,332),(271,361),(337,366),(379,313)],
      'three-quarter-b':[(44,151),(75,183),(140,205),(143,230),(155,265),(182,290),(210,302),(240,319),(303,343),(367,320)]}[key]
    poly=[(0,0),(400,0),(400,anchors[-1][1]),*anchors[::-1],(0,anchors[0][1])]
    ImageDraw.Draw(fence).polygon([tuple(np.array(p)*k) for p in poly],255)
    yy,xx=np.ogrid[:im.height,:im.width]
    if key in ('side-a','upright-a'):
        # The shaded rear fold is violet. Its free outer edge is still bounded by source alpha.
        edge=np.interp(xx/k,[24,58,100,144,170,214,244],[100,119,134,143,144,145,148] if key=='side-a' else [98,112,126,132,135,136,136])
        pigment |= (ar[:,:,3]>=128)&(r>88)&(b>140)&(yy/k<edge)
    pigment = (pigment & (np.asarray(fence)>0)) | ((ar[:,:,3]>=128)&(b>100)&(g>1.40*r)&(g>70))
    mask=Image.fromarray(np.uint8(pigment)*255)
    width=2*round(3*k)+1
    mask=mask.filter(ImageFilter.MaxFilter(width)).filter(ImageFilter.MinFilter(width))
    # Tight envelope eliminates disconnected paint from the neck at the cut.
    comp=max(components(np.asarray(mask)>0),key=np.sum)
    inv=Image.fromarray(np.uint8(~comp)).copy()
    ImageDraw.floodfill(inv,(0,0),2)
    artmask=Image.fromarray(np.uint8(np.asarray(inv)!=2)*255)
    blue=(np.asarray(artmask)>0)&(ar[:,:,3]>=128)&(b>100)&(g>r*1.40)&(g>70)
    pts.update(jaw_junction(blue))
    return im,artmask,pts,box,k

def trace():
    calibrate()
    result={}
    for key,d in VIEWS.items():
        im,mask,pts,box,k=art_data(key)
        uv=lambda p:(np.array(p)+box[:2]).round(2).tolist()
        result[key]=dict(source='accepted-artbook' if key=='artbook' else (ART.parent/'r2'/('veilhound-r2-'+key+'-a.png')).name if key.startswith('mouth') else read_view(key)[0].filename if hasattr(read_view(key)[0],'filename') and read_view(key)[0].filename else 'veilhound-r3-'+('upright-side-a' if key=='upright-a' else key)+'.png',
            crop_native_px=box.tolist(),landmarks_px={n:uv(p) for n,p in pts.items()},
            near_lobe_px=[uv(np.array(p)*k) for p in d['paths'][0]],far_lobe_visible_px=[uv(np.array(p)*k) for p in d['paths'][1]],
            near_petal_visible_px=[uv(np.array(p)*k) for p in d['paths'][2]],neck_contours_px=[[uv(np.array(p)*k) for p in q] for q in (d['neck'][:3],d['neck'][3:])],
            far_petal='occluded' if key not in ('three-quarter-a','three-quarter-b') else 'partial lateral edge',
            camera_deg=d['camera'])
        eye_contours=[]
        for hit in eyes_from_pixels(np.asarray(im),d['eyes'],k):
            ys=np.where(np.any(hit,axis=1))[0]
            ys=np.unique(np.linspace(ys.min(),ys.max(),32).astype(int))
            l=[];r=[]
            for y in ys:
                xs=np.where(hit[y])[0]
                if len(xs):
                    l.append(uv((int(xs.min()),y)))
                    r.append(uv((int(xs.max()),y)))
            eye_contours.append(l+r[::-1])
        result[key]['visible_eye_outlines_px']=eye_contours
        seam={'mouth-t2':[(296,261),(307,267),(323,270),(342,267),(360,258)],
              'mouth-t1':[(293,257),(306,264),(324,267),(345,264),(361,256)],
              'three-quarter-a':[(243,338),(264,349),(284,353),(305,351),(327,341)],
              'three-quarter-b':[(279,311),(294,312),(311,309),(326,304)]}.get(key,[])
        result[key]['visible_mouth_seam_px']=[uv(np.array(p)*k) for p in seam]
        result[key]['mouth_seam_visibility']='visible' if seam else 'indistinct in profile, omitted from the point score'
        far_edges={'three-quarter-a':[(319,104),(337,118),(350,139),(364,168),(366,194),(359,217)],
                   'three-quarter-b':[(314,100),(333,114),(351,138),(359,156),(359,180),(350,195)],
                   'mouth-t1':[(349,141),(360,152),(367,168),(369,177)],
                   'mouth-t2':[(350,142),(361,155),(369,170),(371,183)]}.get(key,[])
        result[key]['far_petal_visible_edge_px']=[uv(np.array(p)*k) for p in far_edges]
        result[key]['far_petal']='partly visible' if far_edges else 'occluded'
        result[key]['landmark_visibility']={'skull-base':'inferred at neck overlap','neck':'supplementary contour at the attachment','far-lobe':'visible arc, hidden root inferred'}
        out=Image.new('RGB',(im.width+250,im.height+34),(31,24,49));out.paste(im,(0,34),im)
        dr=ImageDraw.Draw(out);dr.text((7,9),'Veilhound  /  '+key,fill='white')
        for curve,col in zip(d['paths']+[d['neck'][:3],d['neck'][3:]],['#ffeab2','#93d6ff','#a0eea0','#ffa894','#ffa894']):
            dr.line([(round(x*k),round(y*k)+34) for x,y in curve],fill=col,width=2)
        for path in eye_contours+[result[key]['visible_mouth_seam_px'],result[key]['far_petal_visible_edge_px']]:
            if path:dr.line([(round(x-box[0]),round(y-box[1])+34) for x,y in path],fill='#60e3de',width=2)
        for i,(n,(x,y)) in enumerate(pts.items()):
            y+=34;dr.ellipse((x-2,y-2,x+2,y+2),fill='#29eac4')
            dr.text((x+3,y-11),str(i+1),stroke_width=1,stroke_fill='black')
            dr.text((im.width+5,30+i*16),f'{i+1:2}  {n}')
        mask.save(FIT/f'portrait-{key}-mask.png');out.save(FIT/f'portrait-{key}-landmarks.png')
    (FIT/'portrait-landmarks.json').write_text(json.dumps(result,indent=2)+'\n')

def frame(yaw,elev,roll=0):
    a=np.deg2rad(roll)
    return np.array([[np.cos(a),-np.sin(a)],[np.sin(a),np.cos(a)]])@axes_for(yaw,elev)

def calibrate():
    """Bundle-adjust a bilateral pair of tips and eyes using only painted landmarks.
    Angles are local to the head. Inclinations in the picture plane are relative
    to side A. The trunk registration is independent and uses the strict side camera.
    """
    records=json.loads((ARCHIVE/'fit/landmarks.json').read_text())
    # Anatomical depths at the nose datum are zero. Left/right eye and tip points
    # share all three coordinates up to a sign flip of transverse depth.
    widths={'tip':.18,'eye':.11}
    features=[('near','tip',-1),('far','tip',1),('eye','eye',-1)]
    keys=list(VIEWS)
    prior=dict(zip(keys,[(27,10,0),(26,11,9),(46,32,17),(49,32,18),(37,13,4),(37,13,4),(25,10,-5)]))
    angles={key:np.array(v,float) for key,v in prior.items()};obs={};scales={}
    for key in keys:
        im,box,k=local(key);d=VIEWS[key]
        feats=[(s,sg,np.array(d[n] if n!='eye' else d['eyes'][0],float)-d['nose']) for n,s,sg in features]
        if len(d['eyes'])==2:feats.append(('eye',1,np.array(d['eyes'][1])-d['nose']))
        if key.startswith('mouth'):
            sk=local('side-a')[2];sd=VIEWS['side-a']
            scales[key]=records['side-a']['pixels_per_m']/sk*(np.linalg.norm(feats[0][2])/np.linalg.norm(np.array(sd['near'])-sd['nose']))*.95
        else:scales[key]=records[key]['pixels_per_m']/k
        obs[key]=[(n,sign,v/scales[key]) for n,sign,v in feats]
    for step in (4,2,1,.5,.5):
        geom={}
        for part in widths:
            A=[];b=[]
            for key in keys:
                for n,sign,xy in obs[key]:
                    if n==part:A.extend(frame(*angles[key])*[1,1,sign]);b.extend(xy)
            A.append([0,0,1]);b.append(widths[part])
            geom[part]=np.linalg.lstsq(A,b,rcond=None)[0]
        for key in keys:
            p=np.array(prior[key]);d=angles[key]
            trials=d+np.array(list(itertools.product(range(-2,3),repeat=3)))*step
            if key=='side-a':trials=trials[trials[:,2]==0]
            def loss(v):
                ax=frame(*v)
                return sum(np.sum((ax@(geom[n]*[1,1,sg])-p0)**2) for n,sg,p0 in obs[key])+np.sum(((p-v)*[.0025,.0025,.003])**2)
            angles[key]=min(trials,key=loss)
    for key in keys:
        VIEWS[key]['camera']=angles[key].tolist()
        VIEWS[key]['scale']=scales[key]*local(key)[2]
    (FIT/'portrait-registration.json').write_text(json.dumps(dict(
        method='Symmetric tip and eye bundle from painted landmarks, side A roll datum, per-view camera shared by both rounds.',
        reconstructed_relative_m={n:v.tolist() for n,v in geom.items()},
        views={k:dict(yaw_elevation_roll_deg=angles[k].tolist(),pixels_per_m=VIEWS[k]['scale']) for k in keys}),indent=2)+'\n')

def old_build(folder=ARCHIVE):
    spec=importlib.util.spec_from_file_location('previous_veilhound',folder/'build.py')
    module=importlib.util.module_from_spec(spec);spec.loader.exec_module(module)
    return module

class Portrait:
    """Orthographic painter's algorithm on exposed unit-cube faces. IDs survive occlusion."""
    def __init__(self,v):
        names=np.asarray(v.names)
        ids=[i for i,n in enumerate(names) if n=='head' or n.startswith(('veil.','lip.'))]
        keep=np.isin(v.b,ids)
        self.faces=[]
        kinds=np.zeros(v.g.shape,np.uint8)
        kinds[keep]=1
        for i,tag in enumerate(('veil.L','veil.R','veil.petal.L','veil.petal.R')):
            kinds[v.b==v.bi[tag]]=2+i
        kinds[keep&np.isin(v.g,[build.MID[s] for s in ('muzzle','muzzle_lo','jaw-blue','jaw-light')])]=6
        kinds[keep&(v.g==build.MID['muzzle_lo'])]=7
        eye=keep&np.isin(v.g,[build.MID[s] for s in ('eye','eye_lo','eye_glint','eye-rim')])
        kinds[eye]=8
        for axis,sign in itertools.product(range(3),[-1,1]):
            rolled=np.roll(keep,-sign,axis=axis)
            sl=[slice(None)]*3;sl[axis]=-1 if sign==1 else 0;rolled[tuple(sl)]=False
            ix=np.asarray(np.where(keep&~rolled)).T
            cen=(ix+v.lo+.5)*build.VOX
            kind=kinds[tuple(ix.T)].copy()
            kind[(kind==8)&(cen[:,2]>0)]=9
            off=np.zeros((4,3));off[:,axis]=sign*.5
            off[:,np.arange(3)!=axis]=[[-.5,-.5],[-.5,.5],[.5,.5],[.5,-.5]]
            self.faces.append((axis,sign,cen,off*build.VOX,kind,v.g[tuple(ix.T)]))
        self.muzzle=np.vstack([a[2][np.isin(a[5],[build.MID['muzzle'],build.MID['muzzle_lo']])] for a in self.faces])
        self.v=v
    def draw(self,angles,ppm,origin,size):
        axes=frame(*angles);forward=np.cross(*axes)
        polys=[];depths=[];kinds=[]
        for axis,sign,cen,off,kind,_ in self.faces:
            if forward[axis]*sign<=1.e-8:continue
            polygons=(cen@axes.T)[:,None,:]+(off@axes.T)[None,:,:]
            polys.extend(np.rint(origin+ppm*polygons).astype(int).reshape(-1,8).tolist())
            depths.extend(cen@forward);kinds.extend(kind)
        sort=np.argsort(depths)
        label=Image.new('L',size);d=ImageDraw.Draw(label)
        layers={k:Image.new('L',size) for k in range(2,6)};ld={k:ImageDraw.Draw(m) for k,m in layers.items()}
        for i in sort:
            k=int(kinds[i]);d.polygon(polys[i],k)
            if k in layers:ld[k].polygon(polys[i],255)
        return label,layers

def setup(key,portrait):
    im,box,k=local(key);data=VIEWS[key]
    angles=data['camera'];axes=frame(*angles)
    ppm=data['scale']
    uv=portrait.muzzle@axes.T
    support=uv[uv[:,0]>uv[:,0].max()-.006].mean(0)
    origin=np.array(data['nose'])*k-ppm*support
    pad=round(im.width*.30)
    return ppm,origin+pad,(im.width+2*pad,im.height+2*pad),pad,axes

def landmarks(label,layers):
    a=np.array(label)
    def support(mask,axis,sign,tol=1):
        y,x=np.where(mask)
        if not len(y):return None
        vals=(x,y)[axis]*sign
        j=vals>=vals.max()-tol
        return np.array([np.median(x[j]),np.median(y[j])])
    near,far,petal,_=(np.array(layers[i])>0 for i in range(2,6))
    mu=(a==6)|(a==7);head=(a==1)
    out={'muzzle-tip':support(mu,0,1),'mouth-seam':None,
         'lobe-near':support(near,0,-1),'lobe-far':support(far,0,-1),
         'hood-rim':support(near,1,1),
         'petal-near':support((a==4) if np.any(a==4) else petal,0,-1),'cheek':support(head,1,1),'skull-base':support(head,0,-1)}
    if (a==7).any():
        y,x=np.where(a==7);out['mouth-seam']=np.array([np.median(x),np.median(y)])
    else:out['mouth-seam']=support(mu,0,1)
    out.update(jaw_junction(mu))
    out['central-gap']=cleft(a,near,far)
    for k,tag in [(8,'near'),(9,'far')]:
        if (a==k).any():
            for n,v in edgepoints(a==k).items():out['eye-'+tag+'-'+n]=np.array(v)
    return out

def poses():
    previous=old_build()
    fourth=old_build(ROOT/'round-4')
    for pose in ('standing','upright'):
        for n,p in [(3,previous),(4,fourth),(5,build)]:
            v=p.Body(pose)
            ids=[i for i,name in enumerate(v.names) if name=='head' or name.startswith(('veil.','lip.'))]
            p.K.write_glb(str(WORK/f'portrait-{pose}-{n}.glb'),np.where(np.isin(v.b,ids),v.g,0),v.lo,p.VOX,p.MATERIALS,'Veilhound')
            yield n,pose,Portrait(v),p

def evaluate():
    calibrate()
    result={};jobs=[]
    for n,pose,P,package in poses():
        if n==3:baseline=P
        for key,d in VIEWS.items():
            if (pose=='upright')!=(key=='upright-a'):continue
            im,mask,pts,box,k=art_data(key)
            ppm,origin,size,pad,axes=setup(key,baseline)
            label,layers=P.draw(d['camera'],ppm,origin,size)
            surface=np.asarray(label)>0
            target=Image.new('L',size);target.paste(mask,(pad,pad))
            target=np.asarray(target)>0
            out=landmarks(label,layers)
            # A completely hidden eye is compared to its projected globe centre.
            for name in pts:
                if name.startswith('eye-') and name not in out:
                    sign=-1 if '-near-' in name else 1
                    c=(package.OPTIC_C if n==4 else package.EYE_C)
                    mat=P.v.M[P.v.bi['head']]
                    out[name]=origin+ppm*(axes@(mat@[*np.array(c)*[1,1,sign],1])[:3])
            if key in ('side-a','artbook','upright-a'):
                pts.pop('mouth-seam')
            dist={tag:round(float(np.linalg.norm(out[tag]-p-pad)*100/ppm),3) for tag,p in pts.items()}
            iou=np.sum(target&surface)/np.sum(target|surface)
            result.setdefault(key,{})[f'round-{n}']=dict(iou=round(float(iou),5),mean_cm=round(float(np.mean(list(dist.values()))),3),landmark_error_cm=dist,
                pixels_per_m=ppm,projected_native_px={tag:(val-pad+box[:2]).round(2).tolist() for tag,val in out.items() if val is not None},
                camera_deg=d['camera'],origin_native_px=(origin-pad+box[:2]).tolist())
            center=axes.T@((np.array(size)*.5-origin)/ppm)
            jobs.append(dict(glb=str(WORK/f'portrait-{pose}-{n}.glb'),out=str(WORK/f'portrait-{key}-{n}.png'),view=d['camera'],px_per_m=ppm,w=size[0],h=size[1],centre=center.tolist(),samples=12))
    for i in range(0,len(jobs),4):
        (WORK/f'jobs-portrait-{i//4}.json').write_text(json.dumps(jobs[i:i+4]))
    (FIT/'portrait-scores.json').write_text(json.dumps(result,indent=2)+'\n')
    for key,rs in result.items():
        print(key,[(v['iou'],v['mean_cm']) for v in rs.values()])

if __name__=='__main__':
    if sys.argv[1]=='trace':trace()
    else:evaluate()
