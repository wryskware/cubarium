"""Prepare the original mock fixture, then assemble the Rust specimen captures.

python vine_game_sheet.py fixture SCRATCH
vine_game_capture SCRATCH [look.toml]  (headless, through the GPU build slot)
python vine_game_sheet.py sheet SCRATCH ROUND_2 ROUND_3
"""
import json
from pathlib import Path
import sys

import numpy as np
from PIL import Image, ImageDraw, ImageFont
import vine_fine_mock as mock


def fixture(out):
    sc = mock.Scene()

    def address(f):
        # Mirror depth to put the mock's visible wall towards the game's camera.
        return dict(x=f.x + 16, y=f.y + 2, z=32 - f.z,
                    dir=dict(PZ="NegZ", DN="Down", PX="PosX", NX="NegX")[f.d])

    rows = []
    for f in sc.covered:
        parent = None if f.parent_side is None else address(f.nb[f.parent_side])
        rows.append(dict(face=address(f), owner=f.owner, parent=parent, distance=f.dist,
                         lip_root=f.root_side == mock.UP, leafiness=f.L, spur=f.spur.title()))
    rock = [[int(x+16), int(y+2), int(32-z)] for x,y,z in np.argwhere(sc.rock)]
    (out/'fixture.json').write_text(json.dumps(dict(rock=rock, faces=rows)))


def assemble(src, references, dest):
    sc = mock.Scene()
    snap = json.loads((src/'cubes.json').read_text())
    grid = np.zeros((mock.NX*8, mock.NY*8, mock.NZ*8), np.uint8)
    for (x,y,z), tone in snap['cells']:
        grid[x-16*8, y-2*8, 33*8-1-z] = tone+5
    for tone, rgb in enumerate(snap['palette']):
        name = mock.PAL[tone+5][0]
        mock.PAL[tone+5] = (name, rgb)
    rock = np.repeat(np.repeat(np.repeat(sc.rock,8,0),8,1),8,2)
    mock.write_glb(dest/'vine-game.glb', [('Wall',mock.rock_parts()),
                   ('Latticevine',mock.mesh_parts(grid, mock.VOXEL_M/8, rock))])
    sheet(src, references, dest)


def sheet(src, references, dest):
    width = 2100
    rows = [
        ('As grown · eighth-voxel runners and softened quarter clumps', 'grown', [8]),
        ('Quarter voxel · at distance and inspected close', 'grown', [4,4]),
        ('Half voxel and world voxel · enlarged for inspection', 'grown', [2,1]),
        ('Leafless · fruit retained', 'bare', [8]),
        ('Leafless · half voxel and world voxel', 'bare', [2,1]),
        ('Leafing out · 0, 0.25, 0.5, 0.75, 1 and 0.5 at quarter voxel', 'sequence', []),
        ('1080-row detail strip · 2 px per cube, grown above leafless', 'strip', []),
    ]
    heights=[600,400,400,600,400,600,558]
    canvas=Image.new('RGB',(width,120+sum(heights)), '#100d1d')
    dr=ImageDraw.Draw(canvas)
    font=lambda size:ImageFont.truetype('DejaVuSans.ttf',size)
    def label(x,y,text,size=29): dr.text((x,y),text,font=font(size),fill='#f0e9ff')
    col=width//3
    for j,t in enumerate(['Today · plain cells','Rust · game light','D · original mock']):
        label(j*col+14,19,t,42)
    label(14,82,'LATTICEVINE   /   ROUND 3                                      Same 92 faces, four vines and 16 spurs',24)
    def paste(path,x,y,w,h,scale=None):
        im=(path if isinstance(path, Image.Image) else Image.open(path)).convert('RGB')
        if scale:
            im=im.resize((round(im.width*scale),round(im.height*scale)),Image.Resampling.LANCZOS)
        else:
            im.thumbnail((w,h),Image.Resampling.LANCZOS)
        canvas.paste(im,(int(x+(w-im.width)/2),int(y+(h-im.height)/2)))
    original = Image.open(references/'vine-mix-sheet.png')
    pw,ph=Image.open(references/'panels/4-8.png').size
    tw=(pw-20)//3
    th=tw*ph//pw
    seq_y=200 + 5*(70+20) + 2*ph + 3*(ph//2) + 70
    last_x=20+4*(pw+20)+2*(tw+10)
    last_y=seq_y+th+10
    mock_half_quarter=original.crop((last_x,last_y,last_x+tw,last_y+th))
    y=120
    for (title,state,levels),height in zip(rows,heights):
        dr.rectangle((0,y,width,y+43),fill='#29233a')
        label(14,y+3,title); top=y+54; area=height-60
        for j in range(3):
            def panel(s,r):
                if j==2:
                    tag={'grown':f'4-{r}','bare':f'4-leafless-{r}'}.get(s,f'4-leafing-{s}')
                    return references/'panels'/f'{tag}.png'
                return src/f"{'plain' if j==0 or r==1 else 'fine'}-{s}-{1 if j==0 or r==1 else r}.png"
            x=j*col
            if state=='strip':
                for line,s in enumerate(['grown','bare']):
                    xx=x+10
                    for r in (8,4,2,1):
                        if j<2:
                            kind='plain' if j==0 or r==1 else 'fine'
                            im=Image.open(src/f'native-{kind}-{s}-{r}.png')
                        else:
                            im=Image.open(panel(s,r))
                            im.thumbnail((round(pw*2*r/64),round(ph*2*r/64)),Image.Resampling.LANCZOS)
                        yy=top+line*242
                        label(xx,yy, {8:'⅛',4:'¼',2:'½',1:'1'}[r],18)
                        canvas.paste(im,(xx,yy+230-im.height))
                        xx+=im.width+12
            elif state=='sequence':
                for k,s in enumerate(['bare','0.25','0.5','0.75','1.0','0.5']):
                    r=4 if k==5 else 8
                    xx=x+(k%3)*col//3; yy=top+(k//3)*area//2
                    label(xx+8,yy, ['0','0.25','0.5','0.75','1','0.5 · ¼'][k],18)
                    paste(mock_half_quarter if j==2 and k==5 else panel(s,r),xx,yy+24,col//3,area//2-24)
            else:
                for k,r in enumerate(levels):
                    box=col//len(levels)
                    if levels==[4,4]:
                        label(x+k*box+10,top,'At distance' if k==0 else 'Close crop',18)
                        if k==0 and j<2:
                            kind='plain' if j==0 else 'fine'
                            im=Image.open(src/f'native-{kind}-{state}-4.png')
                            paste(im,x+k*box,top+24,box,area-34)
                        elif k==0:
                            im=Image.open(panel(state,r))
                            paste(im,x+k*box,top+24,box,area-34,0.125)
                        else:
                            im=Image.open(panel(state,r))
                            cw,ch=box-12,area-40
                            xx,yy=int(im.width*0.22),int(im.height*0.23)
                            paste(im.crop((xx,yy,xx+cw,yy+ch)),x+k*box,top+24,box,area-34)
                    else:
                        paste(panel(state,r),x+k*box,top,box-4,area-10)
        y+=height
    canvas.save(dest/'vine-game-sheet.png')


if __name__=='__main__':
    mode,*paths=sys.argv[1:]
    paths=list(map(Path,paths))
    if mode=='fixture':
        paths[0].mkdir(parents=True,exist_ok=True)
        fixture(*paths)
    elif mode=='sheet':
        paths[-1].mkdir(parents=True,exist_ok=True)
        assemble(*paths)
