"""Review sheets with one registered crop per row and native, reciprocal portrait overlays."""
import json
from PIL import Image, ImageDraw, ImageChops, ImageFilter, ImageFont
import numpy as np
from portrait import VIEWS, ROOT, FIT, WORK, ARCHIVE, local
from trace import ART
from standing import outlined

BG=(27,21,44)
TILE=(34,26,55)
HEADER=(48,36,78)
WHITE=(247,243,253)
MUTED=(199,189,217)
MINT=(109,246,207)
GOLD=(255,178,103)
FONT='/usr/share/fonts/TTF/DejaVuSans'
def font(sz,bold=False):return ImageFont.truetype(FONT+('-Bold' if bold else '')+'.ttf',sz)
def title(d,xy,txt,size,bold=False,colour=WHITE):d.text(xy,txt,font=font(size,bold),fill=colour)
NAMES={'side-a':'Standing side A','artbook':'Accepted artbook portrait','three-quarter-a':'Elevated three-quarter A',
       'three-quarter-b':'Elevated three-quarter B','mouth-t2':'Closed-mouth portrait T2','mouth-t1':'Closed-mouth portrait T1','upright-a':'Upright side A'}

def union(images):
    mask=images[0].getchannel('A')
    for pic in images[1:]:mask=ImageChops.lighter(mask,pic.getchannel('A'))
    x,y,r,b=mask.getbbox()
    return (x-8,y-8,r+8,b+8)
def put(canvas,pic,rect):
    x,y,w,h=rect
    im=pic.convert('RGBA')
    k=min((w-10)/im.width,(h-10)/im.height)
    im=im.resize((max(1,round(im.width*k)),max(1,round(im.height*k))),Image.Resampling.LANCZOS)
    ImageDraw.Draw(canvas).rectangle((x,y,x+w-1,y+h-1),fill=TILE)
    canvas.paste(im,(x+(w-im.width)//2,y+(h-im.height)//2),im)

def portraits(key):
    im,_,_=local(key);mask=Image.open(FIT/f'portrait-{key}-mask.png');im.putalpha(mask)
    pad=round(im.width*.30);src=Image.new('RGBA',(im.width+2*pad,im.height+2*pad));src.paste(im,(pad,pad))
    return [src]+[Image.open(WORK/f'portrait-{key}-{n}.png').convert('RGBA') for n in (3,4,5)]

def body(key):
    rec=json.loads((FIT/'landmarks.json').read_text())[key]
    im=Image.open(ART/(rec['source']+'.png')).convert('RGBA')
    m=Image.open(FIT/(key+'-mask.png'));im.putalpha(m)
    pad=round(im.width*.12);src=Image.new('RGBA',(im.width+2*pad,im.height+2*pad));src.paste(im,(pad,pad))
    return [src]+[Image.open(WORK/f'body-{key}-{n}.png').convert('RGBA') for n in (3,4,5)]

def overlays():
    scores=json.loads((FIT/'portrait-scores.json').read_text())
    W=2100;M=28;gap=12;cw=(W-2*M-3*gap)//4;rh=345;head=164
    sheet=Image.new('RGB',(W,head+rh*len(VIEWS)+18),BG);d=ImageDraw.Draw(sheet)
    d.rectangle((0,0,W,head-7),fill=HEADER)
    title(d,(M,12),'Veilhound   /   Head silhouette and landmark fit',50,True)
    title(d,(M,78),'Mint outlines the artwork on the model. Amber outlines the model on the artwork. Each row has one scale and camera.',23,False,MUTED)
    for i,label in enumerate(('Round 3  ·  model','Round 3  ·  artwork','Round 5  ·  model','Round 5  ·  artwork')):
        title(d,(M+i*(cw+gap),117),label,26,True)
    for row,key in enumerate(VIEWS):
        pics=portraits(key);art=pics[0];am=art.getchannel('A');target=np.asarray(am)>=128
        bb=union(pics);y=head+row*rh
        title(d,(M,y+4),NAMES[key],28,True)
        # The frozen R4 score uses the rendered alpha and the same registration.
        scores[key]['round-4'] = json.loads((ROOT/'round-4/fit/portrait-scores.json').read_text())[key]['round-4']
        for j,n in enumerate((3,5)):
            render=pics[(3,4,5).index(n)+1];mm=render.getchannel('A').point(lambda t:255 if t>=128 else 0);mo=np.asarray(mm)>0
            s=scores[key][f'round-{n}'];s['id_projection_iou']=s['iou'] if 'id_projection_iou' not in s else s['id_projection_iou']
            s['intersection_px']=int((mo&target).sum());s['union_px']=int((mo|target).sum())
            s['iou']=round(s['intersection_px']/s['union_px'],5)
            q=f"IoU {s['iou']:.3f}     Mean landmark error {s['mean_cm']:.1f} cm"
            x=M+2*j*(cw+gap)
            title(d,(x,y+46),q,22,False,MUTED)
            pp=[outlined(render,am,MINT).crop(bb),outlined(art,mm,GOLD).crop(bb)]
            for i,p in enumerate(pp):put(sheet,p,(x+i*(cw+gap),y+82,cw,rh-92))
            trace=json.loads((FIT/'portrait-landmarks.json').read_text())[key]
            errors=s['landmark_error_cm']
            loc=np.array(trace['crop_native_px'][:2]);pad=round((trace['crop_native_px'][2]-loc[0])*.30)
            arrows=art.crop(bb);ad=ImageDraw.Draw(arrows)
            for tag,error in errors.items():
                start=np.array(trace['landmarks_px'][tag])-loc+pad-np.array(bb[:2])
                end=np.array(s['projected_native_px'][tag])-loc+pad-np.array(bb[:2])
                ad.line((tuple(start),tuple(end)),fill=GOLD,width=2)
                for pt,colour in ((start,MINT),(end,GOLD)):
                    px,py=pt
                    ad.ellipse((px-3,py-3,px+3,py+3),fill=colour,outline='black')
            detailed=Image.new('RGB',(pp[0].width*3+32,pp[0].height+76),BG)
            dd=ImageDraw.Draw(detailed);title(dd,(8,5),f'Veilhound  /  {NAMES[key]}  /  Round {n}',23,True)
            title(dd,(8,37),q,19,False,MUTED)
            title(dd,(2*pp[0].width+37,9),'Projected landmarks',21,True)
            title(dd,(2*pp[0].width+37,37),'Artwork in mint, model in amber',16,False,MUTED)
            for i,p in enumerate(pp+[arrows]):detailed.paste(p,((p.width+16)*i,76),p)
            detailed.save(FIT/f'portrait-{key}-overlay-round-{n}.png')
    sheet.save(ROOT/'veilhound-round-5-head-overlay-sheet.png')
    (FIT/'portrait-scores.json').write_text(json.dumps(scores,indent=2)+'\n')
    bodies=json.loads((FIT/'body-scores.json').read_text())
    (FIT/'scores.json').write_text(json.dumps({'body':bodies,'head':scores},indent=2)+'\n')

def front_jobs():
    jobs=[dict(glb=str(WORK/f'portrait-standing-{n}.glb'),out=str(WORK/f'portrait-front-{n}.png'),
               view=[90,2],px_per_m=1280,w=740,h=555,centre=[.57,.771,0],samples=36) for n in (3,4,5)]
    (WORK/'jobs-portrait-front.json').write_text(json.dumps(jobs))

def compare():
    W=2670;M=25;gap=12;cw=(W-2*M-3*gap)//4;head=158
    rows=[('body','side-a','Standing on six  /  Picture A',329),('head','side-a','Head  /  Side A',310),
          ('head','mouth-t2','Head  /  Closed-mouth three-quarter',331),
          ('head','three-quarter-a','Head  /  From above',370),
          ('front',None,'Head  /  Front     ·     Artwork shows the two reference angles',336),
          ('body','elder-upright-a','Elder  /  Upright',409),('body','elder-side-a','Elder  /  Standing side',324)]
    H=head+sum(h+58 for _,_,_,h in rows)+18
    sheet=Image.new('RGB',(W,H),BG);d=ImageDraw.Draw(sheet);d.rectangle((0,0,W,head-8),fill=HEADER)
    title(d,(M,10),'Veilhound   /   Round 3 head on the round 4 body',52,True)
    title(d,(M,79),'Each comparison shares a camera and scale. The seventh support in side A is masked.',23,False,MUTED)
    for i,s in enumerate(('Artwork','Round 3','Round 4','Round 5')):title(d,(M+i*(cw+gap),112),s,29,True)
    y=head
    for typ,key,label,h in rows:
        title(d,(M,y+6),label,30,True)
        if typ=='front':
            refs=[portraits(ref)[0] for ref in ('mouth-t2','three-quarter-a')]
            for i,art in enumerate(refs):put(sheet,art.crop(art.getbbox()),(M+i*cw//2,y+49,cw//2-2,h))
            pics=[Image.open(WORK/f'portrait-front-{n}.png').convert('RGBA') for n in (3,4,5)]
            box=union(pics)
            for i,p in enumerate(pics):put(sheet,p.crop(box),(M+(i+1)*(cw+gap),y+49,cw,h))
        else:
            pics=body(key) if typ=='body' else portraits(key);box=union(pics)
            for i,p in enumerate(pics):put(sheet,p.crop(box),(M+i*(cw+gap),y+49,cw,h))
        y+=h+58
    sheet.save(ROOT/'veilhound-round-5-compare-sheet.png')
if __name__=='__main__':
    import sys
    if sys.argv[1:] == ['jobs']:front_jobs()
    else:overlays();compare()
