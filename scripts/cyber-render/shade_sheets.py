"""Assemble the solid treatment's volumetric-shading steps beside the volumetric treatment, one sheet per camera.
shade_sheets.py DIR (holds plan_capture --mode c --shade 0|0.25|0.5|0.75 and --mode b pictures)"""
import sys
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont

out = Path(sys.argv[1])
panels = (("c-shade00", "C as picked"), ("c-shade25", "C + 25 % of B's shading"),
          ("c-shade50", "C + 50 %"), ("c-shade75", "C + 75 %"), ("b", "B for reference"))
font = ImageFont.truetype("DejaVuSans.ttf", 56)
band = 104
for view in ("habitat-locked", "habitat-free", "colony-locked", "colony-free"):
    sheet = Image.new("RGB", (len(panels) * 1920, 1080 + band), "#10101a")
    header = ImageDraw.Draw(sheet)
    for col, (mode, label) in enumerate(panels):
        with Image.open(out / f"{view}-{mode}.png") as panel:
            if panel.size != (1920, 1080):
                raise ValueError(f"{panel.filename} has size {panel.size}")
            sheet.paste(panel.convert("RGB"), (col * 1920, band))
        header.text((col * 1920 + 32, 20), label, fill="#eeeef5", font=font)
    sheet.save(out / f"{view}-shade-sheet.png")
    print(out / f"{view}-shade-sheet.png")
