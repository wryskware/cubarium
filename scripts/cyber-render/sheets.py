"""Assemble the matched native-resolution stills into four labelled comparison sheets."""
import sys
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont

out = Path(sys.argv[1])
labels = ("Normal", "A   Minimal outline", "B   Volumetric", "C   Dark solid forms")
font = ImageFont.truetype("DejaVuSans.ttf", 48)
for view in ("habitat-locked", "habitat-free", "colony-locked", "colony-free"):
    sheet = Image.new("RGB", (4 * 1920, 1080 + 88), "#10101a")
    header = ImageDraw.Draw(sheet)
    for col, (mode, label) in enumerate(zip(("normal", "a", "b", "c"), labels)):
        with Image.open(out / f"{view}-{mode}.png") as panel:
            if panel.size != (1920, 1080):
                raise ValueError(f"{panel.filename} has size {panel.size}")
            sheet.paste(panel, (col * 1920, 88))
        header.text((col * 1920 + 32, 16), label, fill="#eeeef5", font=font)
    sheet.save(out / f"{view}-sheet.png")
