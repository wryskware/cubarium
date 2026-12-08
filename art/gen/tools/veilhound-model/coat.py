"""Native-pixel coat and width measurements from the primary standing plate."""
import json
import numpy as np
from PIL import Image, ImageDraw, ImageFont
import build
from trace import read_view, FIT

def main():
    im,_,_,_=read_view('standing')
    rec=json.loads((FIT/'landmarks.json').read_text())['standing']
    k=im.width/800; scale=rec['pixels_per_m']
    def px(pt):return tuple(round(c*k) for c in pt)
    dorsal=[(29,235),(83,237),(146,238),(206,239),(266,228),(338,215),(399,222),(458,220),(512,207),(563,185),(602,174)]
    belly=[(60,247),(100,253),(150,259),(202,265),(248,269),(281,284),(364,281),(388,277),(420,282),(441,292),(500,296),(528,289),(551,278),(573,278)]
    sections={
        'back above waist':((405,202),(405,323)), 'chest including girdle':((613,159),(644,313)),
        'hind thigh':((279,273),(358,286)), 'hind hock':((262,379),(305,382)), 'hind wrist above pad':((267,418),(307,418)),
        'middle upper leg':((442,311),(495,324)), 'middle hock':((416,369),(464,371)), 'middle wrist above pad':((426,414),(466,414)),
        'front upper leg':((588,266),(655,277)), 'front elbow':((566,327),(619,331)), 'front wrist above pad':((588,390),(628,390)),
        'forepaw fan with claws':((593,433),(680,433)), 'hind paw fan':((267,445),(335,445))}
    samples={'dark back':(425,209),'flank':(462,281),'rosette rim':(382,220),'ring centre':(392,222),
             'belly band':(537,293),'belly below band':(537,317),'dark lower leg':(436,384),
             'pale claw':(652,433),'temple':(674,184),'veil':(609,116),'eye':(722,194),'muzzle':(764,217)}
    out=Image.new('RGB',(im.width,im.height+134),(26,18,49));out.paste(im,(0,76),im);d=ImageDraw.Draw(out)
    font=ImageFont.truetype('/usr/share/fonts/TTF/DejaVuSans.ttf',17)
    d.text((14,10),'Veilhound   /   Standing coat and section measurements',font=ImageFont.truetype('/usr/share/fonts/TTF/DejaVuSans-Bold.ttf',29),fill='white')
    d.text((14,48),'Mint  dorsal boundary     Lilac  upper belly band     Gold  measured widths     White  rosette footprint',font=font,fill='white')
    def pos(pt):
        x,y=px(pt);return x,y+76
    for line,col in [(dorsal,'#65ead4'),(belly,'#edd1fc')]:
        d.line([pos(pt) for pt in line],fill=col,width=2)
    rings=[]
    for x,y,ro,ri in build.COAT_TRACE:
        d.ellipse([pos((x-ro,y-.72*ro)),pos((x+ro,y+.72*ro))],outline='white',width=1)
        rings.append(dict(center_px=px((x,y)),outer_semiaxes_px=px((ro,.72*ro)),inner_radius_px=round(k*ri)))
    lines={}
    for i,(label,(a,b)) in enumerate(sections.items()):
        d.line((pos(a),pos(b)),fill='#f3b64d',width=2)
        d.text(pos(a),str(i+1),font=font,fill='#fed780',stroke_width=1,stroke_fill='#1b1427')
        lines[label]=dict(ends_px=[px(a),px(b)],span_cm=round(np.linalg.norm(np.array(px(a))-px(b))/scale*100,2))
    socks=[[(262,379),(279,369),(296,373),(305,381)],[(416,378),(430,369),(447,370),(462,381)]]
    for line in socks:d.line([pos(pt) for pt in line],fill='#d3adfa',width=2)
    data=dict(source='ref-body-side.png',pixels_per_m=scale,dorsal_boundary_px=list(map(px,dorsal)),upper_belly_band_px=list(map(px,belly)),
              sock_boundaries_px=[list(map(px,l)) for l in socks],rosettes=rings,sections=lines,
              colour_samples={label:dict(pixel=px(pt),srgb=im.getpixel(px(pt))[:3]) for label,pt in samples.items()})
    (FIT/'standing-measurements.json').write_text(json.dumps(data,indent=2)+'\n')
    d.text((14,out.height-45),'Section numbers and sampled sRGB values are recorded in standing-measurements.json.',font=font,fill='white')
    out.save(FIT/'standing-coat-and-sections.png')
if __name__=='__main__':main()
