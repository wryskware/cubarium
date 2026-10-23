"""Readable before/after evidence sheets, and whole-world timing lines in one file."""
from pathlib import Path
import sys
from PIL import Image, ImageDraw, ImageFont
r=Path(sys.argv[1])
font=ImageFont.truetype('/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf', 32)
lines=[]
for arm in ['base','tip','base2']:
    text=(r/'wrap-4k'/arm/'wrap.txt').read_text()
    lines.extend(f'{arm}: {line}' for line in text.splitlines() if line.startswith('whole torus '))
(r/'whole-world-cost.txt').write_text('\n'.join(lines)+'\n')
for view in ['whole','seam']:
    sheet=Image.new('RGB',(2880,900),'#121221')
    draw=ImageDraw.Draw(sheet)
    for i,arm in enumerate(['base','tip','base2']):
        img=Image.open(r/'wrap-4k'/arm/'panels'/f'{view}-torus.png').convert('RGB')
        img.thumbnail((960,800))
        sheet.paste(img,(i*960,100))
        draw.text((i*960+20,20),f'{view}: {arm} (4K torus)',font=font,fill='white')
    sheet.save(r/f'{view}-aba.png')
