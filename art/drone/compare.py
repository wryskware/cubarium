"""Pair the five owner-supplied views with the fine pass at the same scale."""
import sys
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont, ImageOps

TILE = 360
WIDTH = 6*TILE+7*12
PAPER = '#e8e7e4'
INK = '#222b39'
MUTED = '#475363'
GAP = 12
GUTTER = 20


def font(px, bold=False):
    name = 'DejaVuSans-Bold.ttf' if bold else 'DejaVuSans.ttf'
    return ImageFont.truetype(name, px)


def build(run, refs):
    band = 45
    y = 76
    sheet = Image.new('RGB',(WIDTH, y + (TILE+band+GAP)*2 + (TILE+band+GAP)*2 + 14),PAPER)
    pen = ImageDraw.Draw(sheet)
    pen.text((GUTTER,15),'Colony AI drone',font=font(38,True),fill=INK)
    pen.text((WIDTH-GUTTER,28),'7.8125 mm voxels   /   Cubarium fine pass   /   4× MSAA',font=font(24),fill=MUTED,anchor='rt')
    def panel(x, top, w, label, path):
        pen.text((x+4,top+6),label,font=font(32),fill=INK)
        with Image.open(path) as im:
            square = ImageOps.contain(im.convert('RGB'),(w,TILE),Image.Resampling.LANCZOS)
            # Wide cells centre a square unaltered view on its native surround.
            colour = square.getpixel((0,0))
            pen.rectangle((x,top+band,x+w-1,top+band+TILE-1), fill=colour)
            sheet.paste(square,(x+(w-square.width)//2,top+band))
    for row, views in enumerate([('pick','front','side'),('back','top')]):
        for j, view in enumerate(views):
            x = GAP + 2*j*(TILE+GAP)
            label = '¾ view' if view=='pick' else view.title()
            panel(x,y,TILE,label+'  /  concept',refs/(view+'.png'))
            panel(x+TILE+GAP,y,TILE,label+'  /  arms out',run/'views'/('out-'+view+'.png'))
        if row==1:
            x = GAP+4*(TILE+GAP)
            panel(x,y,2*TILE+GAP,'Wave  /  raised left fin',run/'views/wave.png')
        y += band+TILE+GAP
    for i,view in enumerate(['pick','front','side']):
        label = '¾ view' if i==0 else view.title()
        panel(GAP+2*i*(TILE+GAP),y,2*TILE+GAP,'Rest  /  '+label,run/'views'/('rest-'+view+'.png'))
    y += band+TILE+GAP
    for n in range(5):
        x = GAP + n*(WIDTH-GAP)//5
        end = (n+1)*(WIDTH-GAP)//5
        panel(x,y,end-x,'L%d  /  %g mm'%(n,7.8125*2**n),run/'views'/f'level-{n}.png')
    sheet.save(run/'compare.png')


if __name__=='__main__':
    build(Path(sys.argv[1]), Path(sys.argv[2]))
