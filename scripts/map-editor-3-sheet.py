"""MAP-3-SHOTS sheets: the Map Editor checkpoint 3 stills in a grid (three across), each under a
header band with a big title and the drive's caption (DIR/stills.json). Missing stills are drawn
as gaps."""
import json
import sys
import textwrap
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont

out = Path(sys.argv[1])
bold = ImageFont.truetype("/usr/share/fonts/TTF/DejaVuSans-Bold.ttf", 60)
small = ImageFont.truetype("/usr/share/fonts/TTF/DejaVuSans.ttf", 34)
captions = {}
if (out / "stills.json").exists():
    captions = {s["name"]: s["caption"] for s in json.loads((out / "stills.json").read_text())}

SHEETS = {
    "sheet-1-strokes": [("a1-live-before", "Live water · before"), ("a2-live-after", "Live water · after Raise"),
                        ("a3-undo-sent", "Undo · sent"), ("a4-undo-done", "Undo · done"),
                        ("a5-fade-after", "Faded water · after Raise"), ("a6-fade-water-tab", "Water tab after fade")],
    "sheet-2-paint": [("b1-paint", "Paint stroke")],
    "sheet-3-life": [("c1-den", "Den designated"), ("c2-place-1", "Placed · 1"), ("c3-place-2", "Placed · 2"),
                     ("c4-place-3", "Placed · 3"), ("c5-refused", "Placement refused"),
                     ("c6-refused-checks", "Checks after placing")],
    "sheet-4-undo-redo": [("e1-before-undo", "Life rows · before undo"), ("e2-after-undo", "After undo"),
                          ("e3-after-redo", "After redo")],
    "sheet-5-fill": [("d1-fill-progress", "Fill around · in progress"), ("d2-fill-done", "Fill around · done")],
    "sheet-6-views": [("f1-topdown-relief", "Top-down · relief"), ("f2-topdown-heatmap", "Top-down · heatmap"),
                      ("f3-checks-rows", "Checks · rows")],
}
BAND = 230
W, H = 1920, 1080
for sheet_name, panels in SHEETS.items():
    cols = min(3, len(panels))
    rows = (len(panels) + cols - 1) // cols
    sheet = Image.new("RGB", (W * cols, (H + BAND) * rows), "#100632")
    draw = ImageDraw.Draw(sheet)
    for i, (name, title) in enumerate(panels):
        x, y = W * (i % cols), (H + BAND) * (i // cols)
        path = out / (name + ".png")
        if path.exists():
            with Image.open(path) as picture:
                sheet.paste(picture.convert("RGB").resize((W, H)), (x, y + BAND))
        else:
            draw.text((x + 40, y + BAND + 480), "missing: " + name, font=bold, fill="#FF5A8A")
        draw.text((x + 30, y + 22), title, font=bold, fill="#F7F0FF")
        lines = textwrap.wrap(captions.get(name, ""), 95)[:3]
        for k, line in enumerate(lines):
            draw.text((x + 30, y + 100 + 40 * k), line, font=small, fill="#C9B8F0")
        if i % cols:
            draw.line([(x, y), (x, y + BAND + H)], fill="#F7F0FF", width=4)
        if i // cols:
            draw.line([(x, y), (x + W, y)], fill="#F7F0FF", width=4)
    sheet.save(out / (sheet_name + ".png"))
    print("SHEET", out / (sheet_name + ".png"))
