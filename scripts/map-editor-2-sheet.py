"""MAP-2-SHOTS sheets: the Map Editor checkpoint 2 stills side by side, each under a header band
with a big title and the drive's caption (DIR/stills.json). Missing stills are drawn as gaps."""
import json
import sys
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont

out = Path(sys.argv[1])
bold = ImageFont.truetype("/usr/share/fonts/TTF/DejaVuSans-Bold.ttf", 60)
small = ImageFont.truetype("/usr/share/fonts/TTF/DejaVuSans.ttf", 38)
captions = {}
if (out / "stills.json").exists():
    captions = {s["name"]: s["caption"] for s in json.loads((out / "stills.json").read_text())}

SHEETS = {
    "sheet-1-hose": [("a1-hose-before", "Hose · before"), ("a2-hose-during", "Hose · pouring"),
                     ("a3-hose-after", "Hose · after")],
    "sheet-2-spring": [("b1-spring-placed", "Spring · aquifer supply"), ("b2-spring-later", "Spring · later")],
    "sheet-3-populate": [("c1-populate-progress", "Populate · in progress"), ("c2-populate-done", "Populate · done")],
    "sheet-4-checks": [("d1-checks-running", "Checks · running"), ("d2-checks-rows", "Checks · rows"),
                       ("d3-badge", "Panel hidden · badge")],
}
BAND = 190
for sheet_name, panels in SHEETS.items():
    sheet = Image.new("RGB", (1920 * len(panels), 1080 + BAND), "#100632")
    draw = ImageDraw.Draw(sheet)
    for i, (name, title) in enumerate(panels):
        x = 1920 * i
        path = out / (name + ".png")
        if path.exists():
            with Image.open(path) as picture:
                sheet.paste(picture.convert("RGB").resize((1920, 1080)), (x, BAND))
        else:
            draw.text((x + 40, BAND + 480), "missing: " + name, font=bold, fill="#FF5A8A")
        draw.text((x + 30, 22), title, font=bold, fill="#F7F0FF")
        draw.text((x + 30, 110), captions.get(name, "")[:90], font=small, fill="#C9B8F0")
        if i:
            draw.line([(x, 0), (x, BAND + 1080)], fill="#F7F0FF", width=4)
    sheet.save(out / (sheet_name + ".png"))
    print("SHEET", out / (sheet_name + ".png"))
