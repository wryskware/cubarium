"""Measurements on the supplied Veilhound plates. Digitizer grid is 800 units wide.
All published coordinates are in original PNG pixels. Near and far refer to the camera.
"""
from pathlib import Path
import json
import itertools
import math
import numpy as np
from PIL import Image, ImageDraw, ImageFont, ImageFilter, ImageChops

ROOT = Path(__file__).resolve().parent
ART = ROOT.parent / 'VEILHOUND-ART/r3'
BOOK = Path('/home/wrysk/wryskware/cubarium/art/gen/artbook/chorister.png')
FIT = ROOT/'fit'
# Nose, eye, near and far veil tips, skull base, withers, ventral waist, rump, tail tip.
# Limb chains trace the girdle, second joint, carpus/tarsus, and centre of the toe fan.
DATA = {
'standing': ('ref-body-side','young-standing', (6,5), [
(799,211),(721,193),(559,118),(630,98),(661,199),(595,160),(400,322),(275,282),(16,234)],
[[625,229,589,326,609,394,644,438],[651,231,657,327,683,386,734,422],[481,261,465,313,437,365,464,439],[508,260,523,323,513,373,540,432],[326,259,322,309,282,374,302,441],[311,260,271,320,217,368,216,435]]),
'upright': ('ref-upright','young-upright',(6,3),[
(663,92),(602,84),(473,35),(533,13),(550,100),(527,180),(424,379),(280,350),(27,312)],
[[568,205,551,257,601,306,609,362],[607,207,626,257,665,303,665,357],[513,315,500,367,474,428,495,504],[551,315,550,370,541,431,579,501],[321,329,316,383,291,437,323,501],[305,329,279,386,238,434,240,498]]),
'side-a': ('veilhound-r3-side-a','young-standing',(5,4),[
(780,138),(710,122),(552,57),(618,34),(648,128),(592,94),(417,244),(285,218),(18,159)],
[[615,161,584,259,589,314,614,357],[644,162,637,263,654,315,683,351],[477,202,459,248,437,287,451,354],[493,202,515,252,502,294,519,348],[337,186,326,239,292,292,307,352],[315,183,285,235,230,283,233,346]]),
'upright-a': ('veilhound-r3-upright-side-a','young-upright',(4,3),[
(667,94),(609,83),(477,40),(533,13),(552,100),(529,184),(423,380),(282,351),(27,316)],
[[571,204,556,258,604,308,611,363],[612,207,632,257,668,303,671,359],[508,317,495,369,473,427,489,502],[534,318,531,369,519,429,548,500],[324,332,315,390,290,436,306,506],[312,332,284,389,252,432,253,501]]),
'upright-b': ('veilhound-r3-upright-side-b','young-upright',(4,3),[
(692,92),(634,83),(495,38),(551,13),(573,101),(547,185),(433,390),(288,358),(28,315)],
[[595,206,574,258,616,310,628,363],[628,213,641,253,676,303,678,357],[529,326,523,374,501,429,515,505],[553,325,554,374,540,433,570,503],[332,334,324,390,297,438,322,505],[307,337,286,390,261,433,260,502]]),
'elder-side-a': ('veilhound-r3-elder-side-a','old-standing',(6,4),[
(781,139),(712,117),(565,54),(630,35),(646,126),(591,90),(395,247),(267,213),(17,161)],
[[610,154,578,247,590,310,616,348],[646,154,630,249,647,307,676,344],[460,187,438,242,418,281,442,347],[489,190,495,246,482,290,506,341],[317,178,307,227,268,283,287,347],[293,180,261,234,204,272,207,343]]),
'elder-side-b': ('veilhound-r3-elder-side-b','old-standing',(7,4),[
(782,131),(719,114),(565,56),(626,34),(651,125),(598,92),(394,242),(263,208),(18,157)],
[[612,155,578,246,590,314,621,350],[646,157,633,248,650,315,681,345],[459,185,440,240,415,281,436,350],[488,189,502,245,485,292,513,343],[310,176,300,226,264,284,281,349],[292,178,258,232,217,276,218,344]]),
'elder-upright-a': ('veilhound-r3-elder-upright-a','old-upright',(24,4),[
(683,133),(607,110),(480,46),(547,13),(552,134),(540,211),(439,487),(292,453),(53,408)],
[[581,255,570,319,603,406,612,474],[657,259,667,318,684,402,688,475],[519,416,506,482,482,548,509,639],[573,409,580,482,575,549,610,634],[342,422,329,497,292,552,313,635],[316,415,284,496,249,548,247,631]]),
'elder-upright-b': ('veilhound-r3-elder-upright-b','old-upright',(23,4),[
(683,151),(603,121),(476,40),(537,15),(545,147),(549,217),(430,510),(258,475),(30,441)],
[[581,283,558,348,589,434,598,509],[654,284,661,350,691,433,688,507],[472,442,451,511,423,594,446,683],[534,445,536,505,513,589,551,673],[315,447,298,521,256,590,275,675],[278,451,250,522,212,586,211,664]]),
'three-quarter-a': ('veilhound-r3-three-quarter-a','young-standing',(32,32),[
(724,281),(639,245),(529,101),(608,83),(589,251),(529,142),(455,315),(234,193),(35,37)],
[[540,255,511,342,519,409,544,467],[610,254,618,345,633,397,671,442],[405,238,390,292,365,341,382,412],[455,240,446,294,440,326,455,366],[275,171,274,233,238,277,246,346],[234,164,227,207,182,229,180,301]]),
'three-quarter-b': ('veilhound-r3-three-quarter-b','young-standing',(32,32),[
(697,279),(608,249),(528,116),(580,98),(563,254),(503,151),(439,320),(216,194),(42,27)],
[[518,275,494,349,496,414,521,472],[600,267,595,344,605,404,642,443],[387,248,371,299,357,340,366,409],[449,241,438,299,426,333,438,370],[264,171,249,228,228,280,241,347],[230,165,218,211,185,245,187,310]]),
'artbook': ('artbook','young-standing',(15,10),[
(736,210),(657,184),(537,96),(598,91),(611,199),(546,131),(464,286),(273,251),(29,211)],
[[559,190,557,264,574,321,672,441],[617,190,638,250,660,322,753,429],[436,223,430,277,435,330,498,436],[508,220,507,268,526,329,584,422],[318,229,331,314,231,358,259,423],[364,225,426,291,341,365,383,415]]),
}
BODY_KEYS='nose eye veil-near veil-far skull withers belly rump tail'.split()
PAIRS=['front-near','front-far','mid-near','mid-far','hind-near','hind-far']
def joint_labels(limb):
    return ('shoulder','elbow','wrist','paw') if limb.startswith('front') else ('hip','knee','hock','paw')
KEYS=BODY_KEYS+[f'{p}-{s}' for p in PAIRS for s in joint_labels(p)]
FRONT_HEAD={'nose':(400,337),'eye':(326,272),'eye-far':(475,272),'veil-near':(283,132),'veil-far':(516,132),'petal-near':(198,190),'petal-far':(601,190),'chin':(400,363)}
def read_view(key):
    if key=='head-front':
        file=ART/'veilhound-r3-front-a.png'
        model='young-standing'; angles=(90,2); pts=FRONT_HEAD
    else:
        stem,model,angles,core,legs=DATA[key]
        file=BOOK if stem=='artbook' else ART/(stem+'.png')
        pts=dict(zip(KEYS,core+[tuple(row[i:i+2]) for row in legs for i in (0,2,4,6)]))
    im=Image.open(file).convert('RGBA')
    k=im.width/800
    pts={k1:[round(i*k) for i in xy] for k1,xy in pts.items()}
    return im,model,angles,pts
def mask_for(im,pts,key=None):
    mask=im.getchannel('A').point(lambda x:255 if x>=128 else 0)
    ImageDraw.floodfill(mask,tuple(pts['eye']),127)
    mask=mask.point(lambda x:255 if x==127 else 0)
    if key=='head-front':
        # The tail and chest are visible behind the frontal portrait. Trace the
        # few shared borders by hand and retain the source alpha at free edges.
        half=[(400,173),(392,153),(375,137),(350,123),(326,118),(306,118),(282,127),
              (275,134),(316,174),(271,159),(228,159),(193,181),(189,205),
              (204,226),(239,244),(259,245),(260,263),(272,282),(290,298),
              (309,305),(326,306),(330,324),(346,341),(371,353),(385,362),(400,366)]
        outline=half+[(800-x,y) for x,y in reversed(half[1:-1])]
        region=Image.new('L',im.size);k=im.width/800
        ImageDraw.Draw(region).polygon([(round(x*k),round(y*k)) for x,y in outline],fill=255)
        mask=ImageChops.darker(mask,region)
    return mask
def bounds(im):
    return im.getbbox()
def axes_for(y,e):
 a,b=np.deg2rad([y,e]);return np.array([[np.cos(a),0,np.sin(a)],[np.sin(a)*np.sin(b),-np.cos(b),-np.cos(a)*np.sin(b)]])
def cross_view_camera(key,records):
 ref='upright' if 'upright' in key else 'standing'; p=DATA[ref]
 primary=records[ref]; A=axes_for(*primary['projection_deg']);s=primary['pixels_per_m']
 datum=np.array([-.579,.510,0.]);o=np.array([primary['landmarks_px']['rump'][0]-s*(datum@A[0]),(511 if ref=='upright' else 453)*primary['size_px'][0]/800])
 aa=primary['landmarks_px']
 depths={'tail':0,'nose':0,'eye':-.08,'rump':-.12,'skull':-.056,'withers':0,'belly':0,'veil-near':-.15,'veil-far':.15}
 for limb,widths in zip(('front','mid','hind'),[(.12,.15,.16,.16),(.11,.13,.14,.14),(.11,.13,.13,.13)]):
  for side,sign in [('near',-1),('far',1)]:
   for j,w in zip(joint_labels(limb),widths):depths[f'{limb}-{side}-{j}']=sign*w
 keys=['tail','nose','eye','rump','withers','belly','skull','veil-near','veil-far']
 if key!='artbook':keys+= [f'{l}-{side}-paw' for l in ('front','mid','hind') for side in ['near','far']]
 XYZ=[]
 for k in keys:
  z=depths[k]; xy=np.linalg.solve(A[:,:2],(np.array(aa[k])-o)/s-A[:,2]*z);XYZ.append([*xy,z])
 xyz=np.array(XYZ)
 target=np.array([records[key]['landmarks_px'][k] for k in keys])
 best=(1e20,)
 for yaw,elev in itertools.product(range(5,61),range(0,56)):
  B=axes_for(yaw,elev);uv=xyz@B.T
  # absolute scale from the measured nose-to-rump chord
  scale=np.linalg.norm(target[1]-target[3])/np.linalg.norm(uv[1]-uv[3]);orig=np.median(target-scale*uv,axis=0)
  err=np.linalg.norm(target-orig-scale*uv,axis=1)
  loss=np.mean(np.minimum(err,scale*.22)**2)
  if loss<best[0]:best=(loss,yaw,elev,scale,orig,np.mean(err)/scale)
 return best

def record():
    FIT.mkdir(exist_ok=True)
    records={}
    for key in [*DATA,'head-front']:
        im,model,angles,pts=read_view(key)
        mask=mask_for(im,pts,key)
        if key=='head-front':
            # Frontal artwork has no projected longitudinal span. Use transverse eye centres.
            ppm=math.dist(pts['eye'],pts['eye-far'])/.150
        else:
            yaw,elev=np.deg2rad(angles)
            # 1.45 m nose-to-rump chord in each side plate. Correct the oblique
            # camera's foreshortening using the inclination measured in the primary side.
            p=DATA['upright' if 'upright' in model else 'standing'][3]
            inclination=math.atan2(p[7][1]-p[0][1],p[0][0]-p[7][0])
            dx,dy=1.45*math.cos(inclination),1.45*math.sin(inclination)
            projected=math.hypot(dx*math.cos(yaw),dy*math.cos(elev)-dx*math.sin(yaw)*math.sin(elev))
            ppm=math.dist(pts['nose'],pts['rump'])/projected
        inferred=[k for k in pts if k.endswith(('-shoulder','-hip')) or ('far' in k and any(v in k for v in ('elbow','wrist','knee','hock'))) or k=='skull']
        records[key]=dict(model=model,source=('owner-artbook' if key=='artbook' else ('veilhound-r3-front-a' if key=='head-front' else DATA[key][0])),
            size_px=im.size,projection_deg=angles,pixels_per_m=ppm,landmarks_px=pts,inferred=inferred)
        mask.save(FIT/(key+'-mask.png'))
        out=Image.new('RGB',(im.width+max(270,round(im.width*.31)),im.height),(23,20,45))
        out.paste(im,(0,0),mask); draw=ImageDraw.Draw(out)
        edge=ImageChops.subtract(mask,mask.filter(ImageFilter.MinFilter(5)))
        out.paste((112,236,213),(0,0,im.width,im.height),edge)
        size=max(12,round(im.width/86));font=ImageFont.truetype('/usr/share/fonts/TTF/DejaVuSans.ttf',size)
        for i,(name,xy) in enumerate(pts.items()):
            x,y=xy; col=(255,194,115) if name in inferred else (118,255,220)
            rad=max(3,size//4);draw.ellipse((x-rad,y-rad,x+rad,y+rad),fill=col,outline=(16,12,29))
            draw.text((x+3,y-size-3),str(i+1),font=font,fill=col,stroke_width=1,stroke_fill=(15,10,25))
            draw.text((im.width+8,(i+2)*(size+2)),f'{i+1:02d}  {name}   {xy[0]}, {xy[1]}',font=font,fill=col)
        draw.text((im.width+8,5),key,font=font,fill='white')
        out.save(FIT/(key+'-landmarks.png'))
    for key in ('three-quarter-a','three-quarter-b','elder-upright-a','elder-upright-b','artbook'):
        _,yaw,elev,scale,origin,err=cross_view_camera(key,records)
        records[key].update(projection_deg=(yaw,elev), pixels_per_m=float(scale), origin_px=origin.tolist(),
                            cross_view_mean_cm=round(100*err,2))
    # Side-to-front head pitch is identifiable from the nose and both swept tips.
    # Face-on yaw removes lateral position from the vertical projection.
    side=records['standing'];portrait=records['head-front']
    side_axes=axes_for(*side['projection_deg'])
    def side_xy(name,z):
        return np.linalg.solve(side_axes[:,:2],np.array(side['landmarks_px'][name])/side['pixels_per_m']-side_axes[:,2]*z)
    eye=side_xy('eye',-.075)
    features=[('nose',0),('veil-near',-.12),('veil-far',.12)]
    offsets=np.array([side_xy(name,z)-eye for name,z in features])
    face=portrait['landmarks_px'];eye_row=(face['eye'][1]+face['eye-far'][1])/2
    observed=np.array([(face[name][1]-eye_row)/portrait['pixels_per_m'] for name,z in features])
    elevation=min(range(-35,36),key=lambda d:np.linalg.norm(offsets@axes_for(90,d)[1,:2]-observed))
    portrait['projection_deg']=[90,elevation]
    for key,rec in records.items():
        anchor='eye' if key=='head-front' else 'rump'
        start=np.array(rec['landmarks_px'][anchor])
        rec['metric_anchor']=anchor
        rec['landmarks_m_right_up']={tag:((np.array(pt)-start)*[1,-1]/rec['pixels_per_m']).round(5).tolist()
                                    for tag,pt in rec['landmarks_px'].items()}
    (FIT/'landmarks.json').write_text(json.dumps(records,indent=2)+'\n')
if __name__=='__main__': record()
