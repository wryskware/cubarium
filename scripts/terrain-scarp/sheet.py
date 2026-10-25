#!/usr/bin/env python3
"""Contact sheets for Wrysk's visual review; labels occupy a separate header band."""
import sys
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont
root=Path(sys.argv[1])
font=ImageFont.truetype('/usr/share/fonts/TTF/DejaVuSans.ttf',22)
for stage in ('bare','populated'):
    entries=[(root/name,label) for name,label in (line.split('\t',1) for line in (root/'labels.tsv').read_text().splitlines()) if name.startswith(stage+'/')]
    tiles=[]
    for path,label in entries:
        with Image.open(path) as src:
            img=src.convert('RGB');img.thumbnail((640,360))
        tile=Image.new('RGB',(640,412),(18,20,26));tile.paste(img,(0,52))
        ImageDraw.Draw(tile).text((12,12),f'Scarp | {label}',fill='white',font=font)
        tiles.append(tile)
    sheet=Image.new('RGB',(1920,1236),(18,20,26))
    for i,tile in enumerate(tiles):sheet.paste(tile,((i%3)*640,(i//3)*412))
    sheet.save(root/f'{stage}-sheet.png')
