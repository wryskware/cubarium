"""Lay out native Blender renders of the workshop GLBs for approval."""
import argparse
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont

import review

BG = '#242e42'
ALT = '#2d394f'
BAR = '#172033'
INK = '#ffd38c'


def place(page, path, left, top):
    with Image.open(path) as im:
        page.paste(im, (left, top), im.getchannel('A'))


def faces(painted, sculpted, out):
    w, h = 396, 368
    page = Image.new('RGB', (4*w, 2*h+72), BG)
    draw = ImageDraw.Draw(page)
    draw.rectangle((0,72+h,4*w,2*h+72),fill=ALT)
    page.paste(review.header(w*2, 'Compact frame   /   4.7 heads', review.FACES))
    for col, folder in enumerate((painted, sculpted)):
        for row, build in enumerate(('woman', 'man')):
            for j, shot in enumerate(('face', 'profile' if row==0 else 'turn')):
                place(page, folder / f'B-{build}-{shot}.png', (2*col+j)*w, 72+h*row)
    draw.line((2*w,72,2*w,2*h+72),fill='#58647a',width=2)
    page.save(out/'faces.png')


def bodies(folder, out, dressed=False):
    w, h = 348, 704
    page = Image.new('RGB', (4*w+420, h*2+92), BG)
    draw = ImageDraw.Draw(page)
    draw.rectangle((0,0,page.width,91),fill=BAR)
    draw.rectangle((0,92+h,page.width,page.height),fill=ALT)
    title = 'B    /    Field kit' if dressed else 'B    /    Compact frame'
    draw.text((32,44), title, fill=INK, font=ImageFont.truetype('NotoSans-Bold.ttf',42), anchor='lm')
    draw.text((page.width-32,44), '4.7 heads     /     256 cells     /     Rest and stride',
              fill='#d0dbe6',font=ImageFont.truetype('NotoSans-Regular.ttf',32),anchor='rm')
    for i, build in enumerate(('man', 'woman')):
        top = 92+h*i
        for j, shot in enumerate(('front', 'three', 'side', 'back', 'stride')):
            place(page, folder / f'B-{build}-{shot}.png', w*j, top)
    page.save(out/('field-kit.png' if dressed else 'bodies.png'))


def roster(pair, samples, out):
    # The same full-body view in each slot keeps the scale of each hairstyle visible.
    w, h = 612, 466
    page = Image.new('RGB', (4*w,3*h), BG)
    draw = ImageDraw.Draw(page)
    font = ImageFont.truetype('NotoSans-Bold.ttf',32)
    caption = ImageFont.truetype('NotoSans-Regular.ttf',24)
    entries = [(pair,'B-man','Swept fringe','turn'), (samples,'surveyor','Short curls','face'),
               (samples,'traveller','Waves','turn'), (samples,'lichenologist','Curled forelock','turn'),
               (pair,'B-woman','Gathered curls','turn'), (samples,'redsun','Ringlets','face'),
               (samples,'tinkerer','Knotted kerchief','face'), (samples,'archivist','Side braid','face'),
               (samples,'apprentice','Windblown crest','turn'), (samples,'steward','Close crop','turn'),
               (samples,'tender','Angled bob','turn'), (samples,'naturalist','Tied twists','turn')]
    for n,(folder,stem,title,shot) in enumerate(entries):
        x, y = n%4*w, n//4*h
        draw.rectangle((x,y,x+w-1,y+h-1), fill=ALT if (n+n//4)%2 else BG)
        draw.rectangle((x,y,x+w-1,y+63), fill=BAR)
        draw.text((x+22,y+31),title,font=font,fill=INK,anchor='lm')
        name = {'B-man': 'Cartographer', 'B-woman': 'Botanist'}.get(stem, stem.title())
        draw.text((x+w-22,y+31),name,font=caption,fill='white',anchor='rm')
        with Image.open(folder/f'{stem}-three.png') as body:
            small = body.resize((193,391), Image.Resampling.LANCZOS)
            page.paste(small, (x+12,y+h-6-small.height),small.getchannel('A'))
        place(page,folder/f'{stem}-{shot}.png',x+214,y+h-368)
    page.save(out / 'features.png')


def noses(old, new, out):
    page = Image.new('RGB',(4*396,2*440),BG)
    draw = ImageDraw.Draw(page)
    for row,(label,folder) in enumerate(zip(review.NOSES,(old,new))):
        y = row*440
        draw.rectangle((0,y,page.width,y+71),fill=BAR)
        draw.text((26,y+35),label,fill=INK,font=ImageFont.truetype('NotoSans-Bold.ttf',32),anchor='lm')
        draw.text((page.width-26,y+35),'Compact frame    /    Sculpted face',
                  font=ImageFont.truetype('NotoSans-Regular.ttf',24),fill='#d0dbe6',anchor='rm')
        for j,view in enumerate(('woman-face','woman-turn','woman-profile','man-turn')):
            place(page,folder/f'B-{view}.png',j*396,y+72)
    page.save(out/'nose.png')


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('out', type=Path)
    parser.add_argument('--faces', nargs=2, type=Path, metavar=('PAINTED','SCULPTED'))
    parser.add_argument('--bodies', type=Path)
    parser.add_argument('--kit', type=Path)
    parser.add_argument('--roster', nargs=2, type=Path, metavar=('PAIR','SAMPLES'))
    parser.add_argument('--noses', nargs=2, type=Path, metavar=('OLD','NEW'))
    args = parser.parse_args()
    args.out.mkdir(exist_ok=True, parents=True)
    if args.noses:
        noses(*args.noses,args.out)
    if args.faces:
        faces(*args.faces, args.out)
    if args.kit:
        bodies(args.kit, args.out, dressed=True)
    if args.roster:
        roster(*args.roster, args.out)
    if args.bodies:
        bodies(args.bodies, args.out)
