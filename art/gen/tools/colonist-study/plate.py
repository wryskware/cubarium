"""CPU orthographic previews. Smooth the lighting normals only."""
from pathlib import Path
import sys

import numpy as np
from scipy import ndimage as ndi
from PIL import Image, ImageDraw, ImageFont, ImageColor


def view(data, angle):
    grid = np.maximum.reduce([data[k] for k in ('base','face','hair')])
    palette = np.array([(0,0,0)]+[ImageColor.getrgb('#'+s) for s in data['palette']])
    c,s = np.cos(np.deg2rad(angle)), np.sin(np.deg2rad(angle))
    d,u = np.ogrid[64:-64:-1,-64:64]
    i = np.floor(c*(d-.5)+s*(u+.5)).astype(int)-data['lo'][0]
    k = np.floor(c*(u+.5)-s*(d-.5)).astype(int)-data['lo'][2]
    rays = grid.transpose(0,2,1)[i.clip(0,grid.shape[0]-1),k.clip(0,127)]
    rays[(i<0)|(i>=grid.shape[0])|(k<0)|(k>=128)] = 0
    rays = rays.transpose(0,2,1)[:,::-1]
    hit = (rays!=0).argmax(0)
    rgb = palette[np.take_along_axis(rays,hit[None],0)[0]]
    mask = rgb.any(-1)
    blur = lambda a: ndi.gaussian_filter(a.astype(float),1.25)
    depth = blur(hit*mask)/np.maximum(blur(mask),.001)
    dy,dx = np.gradient(depth)
    key = (.76-.45*dx-.68*dy)/np.sqrt(1+dx*dx+dy*dy)
    light = .72+.39*key+.12*abs(dx).clip(0,1)
    rgba = np.dstack([np.clip(rgb*light[:,:,None],0,255),255*mask]).astype('B')
    return Image.fromarray(rgba).resize((256,512),Image.Resampling.NEAREST)


if __name__ == '__main__':
    out = Path(sys.argv[1])
    sheet = Image.new('RGB',(1560,1830),'#1a2030')
    draw = ImageDraw.Draw(sheet)
    font = ImageFont.truetype('NotoSans-Bold.ttf',27)
    for row,style in enumerate('ABC'):
        top = row*610
        draw.rectangle((0,top,1559,top+609),fill=['#242c3d','#202738','#242c3d'][row])
        draw.text((36,top+18),['A    /    Longer limbs','B    /    Larger heads','C    /    Smaller heads, longer frame'][row],font=font,fill='#ffc17e')
        draw.line((24,top+582,1536,top+582),fill='#536176')
        for j,model in enumerate(['man-crop','woman-bun']):
            with np.load(out/f'{style}-{model}.npz') as data:
                for col,angle in enumerate([0,38,90,180]):
                    im = view(data,angle)
                    sheet.paste(im,(j*780+[0,205,355,536][col],top+70),im)
    sheet.save(out/'three-frames.png')

    # Keep the three alternatives together at the same display height.
    lineup = Image.new('RGB',(1500,610),'#242c3d')
    for row in range(3):
        for j in range(2):
            left = j*780
            crop = sheet.crop((left,row*610,left+250,row*610+610))
            if j:
                ImageDraw.Draw(crop).rectangle((0,0,249,65),fill=crop.getpixel((0,0)))
            lineup.paste(crop,(500*row+j*250,0))
        ImageDraw.Draw(lineup).rectangle((500*row,0,500*row+499,65),fill='#1a2030')
        ImageDraw.Draw(lineup).text((500*row+26,12),['A   /   5.6 heads','B   /   4.7 heads','C   /   6.5 heads'][row],font=font,fill='#ffc17e')
    lineup.save(out/'lineup.png')
