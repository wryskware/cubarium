"""A removable cartographer outfit for comparing adult frames in the bind pose."""
from pathlib import Path
import sys

import numpy as np
from PIL import Image, ImageDraw, ImageFont
from scipy import ndimage as ndi

from plate import view
from study import arm_space, section

# Keep the outfit palette separate from the wearer.
COLOURS = dict(teal='187477', sea='2b9993', deep='154455', linen='ffdfae',
               honey='d59960', leather='743f35', umber='412637', copper='ed8639',
               brass='ffbe56', ink='352a46', grape='762b59', berry='a43b67',
               rust='c54939', coral='eb6750', slate='474058', light='63ede4')


def fit(person, ratio, woman, *, with_bones=False, goggles=True):
    # Neck and shoulders must fit the same way under every jaw, beard and braid.
    base = person['template'] if 'template' in person else person['base']
    bone = person['template_bones'] if 'template_bones' in person else person['bone']
    worn = np.zeros_like(base)
    x, height, side = [a.astype('f')+.5 for a in np.ogrid[-36:40,0:256,-64:64]]
    y = height / ((256-46*ratio)/210)
    z = abs(side)
    cloth = {k: i+1 for i,k in enumerate(COLOURS)}
    # Store attachment with the last layer painted at each cell. A sleeve can lie
    # closer to the chest than to the elbow, and a hem must not stick to a knee.
    attachment = np.full_like(bone, 255)
    pair = np.where(side<0,0,6)
    legs = pair + np.where(y<np.where(x>4,18,13),10,np.where(y<65,9,8))
    shoulder = 27 if woman else 33
    ay, _ = arm_space(y-4*np.clip((y-145)/45,0,1),z,shoulder,inverse=True)
    hands = pair + np.where(ay<113,7,np.where(ay<145,6,5))
    body = np.where(y<132,0,np.where(y<156,1,2))
    joint = np.where(y<121,legs,0)

    def put(mask, colour):
        worn[mask] = cloth[colour]
        np.copyto(attachment, np.asarray(joint, dtype='B'), where=mask)

    def expand(mask):
        return ndi.distance_transform_edt(~mask).astype('f')

    def box(cx, cy, cz, depth, high, wide, bevel=1):
        dx, dy, dz = abs(x-cx)-depth, abs(y-cy)-high, abs(side-cz)-wide
        return (np.maximum(np.maximum(dx,dy),dz)<0)&(dx+dy+dz < -bevel)

    # Follow the body independently for trousers, footwear and rolled sleeves.
    lower = expand((base>0)&np.isin(bone,[0,8,9,10,14,15,16]))
    arm = expand((base>0)&np.isin(bone,[5,6,7,11,12,13]))
    torso = expand((base>0)&np.isin(bone,[0,1,2,3]))
    # Leave the space between the thighs open below the seat.
    pants = (lower<=2.6)&(y<135)&((z>1.5)|(y>105)|(lower==0))
    put(pants,'slate')
    put(pants & (z>22),'ink')
    put((lower<=3.2)&(abs(y-52)<3),'ink')
    put((lower<=3.5)&(abs(y-82)<2)&(side<0),'leather')
    put(box(12,82,-17,2,3,4),'brass')
    put(box(14,82,-17,1,1.5,2),'umber')
    boot = (lower<=3.5)&(y<39)
    put(boot,'umber')
    put(boot & (y<22),'leather')
    put(boot & (y<4),'ink')
    put(boot & (y>=4)&(y<6),'copper')
    put(boot & (x>17)&(y>=6),'ink')
    put(boot & (x>4)&(abs(z-17)<6)&(y>11)&(y<27)&(y%5<2),'linen')
    put((lower<=4.5)&(abs(y-36)<4),'leather')
    put((lower<=4.5)&(abs(y-31)<1.4),'honey')
    for sign in [-1,1]:
        put(box(8,36,17*sign,2,3,4),'brass')
        put(box(10,36,17*sign,1,1,2),'umber')

    joint = body
    put((torso<=1.5)&(y>=124)&(y<196)&(z<21),'linen')
    put((torso<=3)&(abs(y-139)<5)&(z<17),'leather')
    put(box(17,139,0,3,6,8),'umber')
    put(box(20,139,0,1,5,7),'brass')
    put(box(21,139,0,1,3,5),'leather')
    put(box(22,139,-4,1,1,3),'copper')

    joint = hands
    sleeve = (arm<=3.5)&(ay>=145)&(ay<199)
    put(sleeve,'teal')
    put(sleeve & (abs(ay-157)<1.4),'sea')
    put((arm<=4.7)&(abs(ay-148)<5),'linen')
    put((arm<=4.7)&(abs(ay-151)<1),'honey')
    put((arm<=1.6)&(ay>=97)&(ay<121),'ink')
    put((arm<=2.5)&(abs(ay-117)<2),'leather')
    put((arm<=2.8)&(abs(ay-117)<1)&(x>4),'brass')

    # Open coat skirts hang clear of the thighs. Widen the opening toward the hem.
    half = 27 if woman else 28
    # The wider seat needs a little ease at the back, including over the belt.
    # Keep the fronts and the space for the hands where they were.
    ease = np.clip(1-((y-125)/24)**2,0,1) if woman else 0.
    # Let the back flare behind the lifted boot while the open fronts follow the thighs.
    flare = np.clip((95-y)/37,0,1)**1.5
    coat_x = np.where(x<0, x/(1+.14*ease+.18*flare), x)
    coat_z = z/(1+.04*ease*np.clip(-x/6,0,1))
    # Start the loft below the cut. Its closed end must not form a sheet across the knees.
    shell = section(coat_x,y,coat_z,[(50,-3,0,27,40),(92,-2,0,25,35),(109,-2,0,25,34),(123,-2,0,22,32),
                           (141,0,0,18,half),(155,1,0,19,half+1),
                           (175,1,0,22,shoulder+1),(190,-1,0,18,shoulder+2),
                           (198,-1,0,15,shoulder),(203,0,0,12,19),
                           (205,1,0,10,11)],2.45)
    gap = 11 + np.maximum(138-y,0)*.135 + np.maximum(y-176,0)*.21
    # A shallow rising hem at the back clears the lifted calf at mid-swing.
    hem = 58+9*np.clip((-x-2)/21,0,1)**2
    coat = (y>=hem)&(shell<=0)&((shell>=-3.4)|(y>=124))&((x<0)|(z>=gap))
    coat &= (arm>1.1)|(y>175)
    # Even a diagonal touch at a lattice corner can weld a pant leg to the hem.
    trousers = (lower==0) | ((worn>0) & np.isin(attachment,[8,9,10,14,15,16]))
    coat &= (y>=114) | ~ndi.maximum_filter(trousers,size=(5,3,3))
    joint = np.where(y<124,17,body)
    put(coat,'teal')
    put(coat & (shell<-2)&(y<124),'grape')
    put(coat & (y<hem+6),'linen')
    put(coat & (abs(y-hem-9)<1.4),'sea')
    put(coat & (x>=0)&(z<gap+4),'linen')
    put(coat & (x>=0)&(z<gap+1.3),'honey')
    put(coat & (x>0)&(side<0)&(abs(z-gap-2)<1.4)&(y%23<3),'copper')
    put(coat & (x<0)&(abs(z-10)<1)&(y<130),'deep')
    put(coat & (x<0)&(abs(y-80-z*.42)<2),'sea')

    # Map case, shoulder strap, clasp and a small luminous survey instrument.
    joint = body
    front = np.max(np.where((worn>0)&(arm>1),x,-36), axis=0)
    strap = (abs(side-(171-y)*.9)<4)&(x>=front)&(x<=front+3)&(y>139)&(y<199)&(front>0)
    put(strap,'leather')
    put(strap & (abs(side-(171-y)*.9)>3),'umber')
    put(strap & (abs(y-161)<2),'brass')
    for sign in [-1,1]:
        put(box(18,124,sign*22,6,10,8),'umber')
        put(box(22,124,sign*22,4,9,7),'rust')
        put(box(25,129,sign*22,2,4,8),'coral')
        put(box(27,127,sign*22,1,2,2),'brass')
    put(box(21,179,-16,4,9,8),'umber')
    put(box(25,179,-16,2,8,7),'copper')
    put(box(27,179,-16,1,6,5),'ink')
    put(box(28,179,-16,1,3,1),'light')
    put(box(28,179,-16,1,1,3),'light')

    # The pack abuts the back panel without altering the silhouette of either shoulder.
    joint = 18
    put(box(-23,164,0,8,25,19,5),'umber')
    put(box(-29,164,0,4,23,18,4),'leather')
    put(box(-32,176,0,2,10,18,3),'honey')
    put(box(-33,156,0,2,8,14,3),'rust')
    for sign in (-1,1):
        put(box(-33,165,sign*10,2,22,2),'umber')
        put(box(-35,172,sign*10,1,3,3),'brass')
        put(box(-35,172,sign*10,1,1,1),'leather')
    roll = (x+25)**2+(y-192)**2<6**2
    put(roll & (z<22),'linen')
    put(roll & (abs(z-11)<2),'leather')
    put(roll & (z>21)&(z<23),'honey')
    put(((x+25)**2+(y-192)**2<3**2)&(z<23),'linen')
    # Stitched sleeve badges and reinforced lower panels.
    joint = hands
    patch = sleeve & (x>4)&(abs(z-shoulder-6)<5)&(abs(ay-171)<7)
    put(patch,'linen')
    put(patch & (abs(ay-172)+abs(z-shoulder-6)<5),'rust')
    joint = 17
    put(coat & (x>0)&(side>gap+5)&(abs(y-78)<9),'rust')
    put(coat & (x>0)&(side>gap+5)&(abs(y-85)<2),'coral')
    put(coat & (x>0)&(side<-gap-5)&(abs(y-85)<12),'ink')
    put(coat & (x>0)&(side<-gap-5)&(abs(y-85)<12)&((y%6<1)|(z%6<1)),'sea')
    joint = 2
    hood = ((x+5)**2/19**2+z**2/24**2+((y-198)/11)**2 < 1)&(x<8)
    put(hood,'linen')
    scarf = (x*x/19**2+z*z/17**2<1)&(y<207)&(y>196-np.maximum(x,0)*.71+.48*z)
    put(scarf,'grape')
    put(scarf & (abs(y-199+.22*x-.25*z)<1.7),'berry')

    if not goggles:
        return (worn, attachment) if with_bones else worn

    joint = 4
    glasses = headband(ratio, person['hair'])
    worn[glasses>0] = glasses[glasses>0]
    if with_bones:
        attachment[glasses>0] = joint
    return (worn, attachment) if with_bones else worn


def headband(ratio, hair):
    """Wrap the strap over the temples and bring both lenses clear of the fringe."""
    x, height, side = [a.astype('f')+.5 for a in np.ogrid[-36:40,0:256,-64:64]]
    u,v,w = (x+1.5)/ratio, 256+(height-256)/ratio, abs(side)/ratio
    ink = {k:i+1 for i,k in enumerate(COLOURS)}
    grid = np.zeros((76,256,128),'B')
    band = abs(v-242)<2.4
    lens = np.maximum(np.maximum(abs(w-8),abs(v-242)),(abs(w-8)+abs(v-242))*.71)
    if not hair.any():
        # Match the temple section of the skull at y=32 in local head coordinates.
        outer = abs(u/18.45)**3.1 + (w/17.35)**3.1
        inner = abs(u/14.9)**3.1 + (w/14.6)**3.1
        grid[band & (outer<1) & (inner>1)] = ink['umber']
        u = u+3.2
    else:
        # A taut band follows the convex outline of this haircut in plan view.
        # Slip it under a bun or loose ends beyond the main volume of the hair.
        a, b = np.nonzero((hair[:, band.ravel(), :]>0).any(axis=1))
        row, col = u.ravel()[a], side.ravel()[b]/ratio
        radius = np.hypot(row, col)
        use = radius < (23.5 if radius.max(initial=0)>28 else 28)
        edge = np.full((76,1,128),-np.inf,'f')
        for phi in np.arange(64)*np.pi/32:
            c, s = np.cos(phi), np.sin(phi)
            limit = (c*row[use]+s*col[use]).max(initial=17)
            edge = np.maximum(edge, c*u+s*side/ratio-limit)
        grid[band & (edge<1.48) & (edge>-1.1)] = ink['umber']
        fringe = np.flatnonzero(((hair>0)&(lens<7)).any(axis=(1,2)))
        if len(fringe):
            u = u-max(0, u.ravel()[fringe[-1]]-22.15)
    grid[(u>14)&(u<23)&(lens<7)] = ink['ink']
    grid[(u>20)&(u<24)&(lens<6)] = ink['linen']
    grid[(u>22)&(u<25)&(lens<4.5)] = ink['copper']
    grid[(u>24)&(u<25)&(lens<4.5)&(v<243)] = ink['brass']
    grid[(u>24)&(u<25)&(abs(w-9)<1.5)&(abs(v-244)<1)] = ink['linen']
    return grid


def preview(out):
    font = ImageFont.truetype('NotoSans-Bold.ttf',24)
    sheet = Image.new('RGB',(1440,1230),'#21293b')
    draw = ImageDraw.Draw(sheet)
    for row,model in enumerate(['man-crop','woman-bun']):
        for col,style in enumerate('AB'):
            with np.load(out/f'{style}-{model}.npz') as person:
                outfit = fit(person, 1 if style=='A' else 1.19, row==1)
                palette = list(person['palette'])
                grid = np.maximum.reduce([person[k] for k in ('base','face','hair')])
                grid = np.where(outfit, outfit+len(palette), grid)
                sizes = np.bincount(ndi.label(grid>0)[0].ravel())[1:]
                print(style, model, sizes.tolist())
                assert len(sizes)==1
                dressed = dict(base=grid,face=person['face'],hair=person['hair'],
                               palette=palette+list(COLOURS.values()),lo=person['lo'])
                left,top = col*720,row*615
                draw.rectangle((left,top,left+719,top+58),fill='#171e2c')
                draw.text((left+26,top+10),style+['   /   5.6 heads','   /   4.7 heads'][col],
                          font=font,fill='#ffbf79')
                for j,angle in enumerate([0,37,155]):
                    im = view(dressed,angle)
                    sheet.paste(im,(left+[0,224,452][j],top+78),im)
                    if j==1:
                        small = im.resize((48,96),Image.Resampling.LANCZOS)
                        sheet.paste(small,(left+451,top+488),small)
                draw.line((left+24,top+590,left+690,top+590),fill='#526077')
    sheet.save(out/'cartographer.png')


if __name__ == '__main__':
    preview(Path(sys.argv[1]))
