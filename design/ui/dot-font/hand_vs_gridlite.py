"""Our hand-drawn dot font, both passes, beside Gridlite PE, the same lines in each: writes
hand-vs-gridlite.png beside this file. Run from the repository root:
    python3 design/ui/dot-font/hand_vs_gridlite.py
"""
import os, sys
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "hand")); sys.dont_write_bytecode = True
import sheet
from PIL import Image, ImageDraw, ImageFont
ns = {"__file__": os.path.join(HERE, "overlay_sheet.py")}
exec(open(ns["__file__"]).read().split("g, _ = matrix(G, CHARS)")[0], ns)
g, _ = ns["matrix"](ns["G"], ns["CHARS"]); d, _ = ns["matrix"](ns["D"], ns["CHARS"])
table, problems, _ = sheet.load()
def cells(t):
    return {chr(c): {(j - 1, sheet.TOP - i) for i, r in enumerate(rows) for j, v in enumerate(r) if v == "#"} for c, rows in t.items()}
h = cells(table)
h1 = cells(sheet.load(os.path.join(HERE, "hand", "pass1.txt"))[0])
g[" "] = d[" "] = set()
FONTS = [("Ours, second pass", h), ("Ours, first pass", h1), ("Gridlite PE", g)]
LINES = [" CUBARIUM ", "COLONY 0123456789", "SAVE  LOAD  SETTINGS  QUIT", "DAY 12  14:05  +3.5%  (X2)", "SCOUT CACHE  BRIDGE  QUEUE", "The quick brown fox jumps", "over the lazy dog? Yes!"]
BG, PANEL, UNLIT, LIT, INK, DIM = (12, 6, 34), (22, 10, 58), (58, 36, 112), (255, 214, 246), (230, 224, 240), (150, 140, 180)
COLS, ROWS, TOP = 7, 13, 9
def font(sz):
    for p in ("/usr/share/fonts/TTF/DejaVuSans.ttf", "/usr/share/fonts/noto/NotoSans-Regular.ttf"):
        try: return ImageFont.truetype(p, sz)
        except OSError: pass
    return ImageFont.load_default(sz)
F, FH = font(13), font(20)
def line(m, text, pitch, dw, dh, field=True):
    im = Image.new("RGB", (len(text) * COLS * pitch, ROWS * pitch), PANEL); dr = ImageDraw.Draw(im)
    for k, ch in enumerate(text):
        for i in range(ROWS):
            for j in range(COLS):
                on = (j - 1, TOP - i) in m[ch]
                if not on and not field: continue
                w, hh = (dw, dh) if on else (max(1, dw // 3),) * 2
                x0, y0 = (k * COLS + j) * pitch + (pitch - w) // 2, i * pitch + (pitch - hh) // 2
                dr.rectangle([x0, y0, x0 + w - 1, y0 + hh - 1], fill=LIT if on else UNLIT)
    return im
P = 8
W = max(len(s) for s in LINES) * COLS * P + 56 + 130
blocks = []
for s in LINES:
    blocks.append([(name, line(m, s, P, 6, 6)) for name, m in FONTS])
small = [[(name, line(m, s.upper(), 16, 12, 14, field=False).resize((len(s) * COLS * 2, ROWS * 2), Image.BOX)) for name, m in FONTS] for s in LINES[:4]]
H = 70 + sum(sum(b.height + 6 for _, b in bl) + 18 for bl in blocks) + 50 + sum(sum(b.height * 2 + 4 for _, b in bl) + 12 for bl in small) + 30
im = Image.new("RGB", (W, H), BG); dr = ImageDraw.Draw(im)
dr.text((28, 22), "The same lines in our second pass, our first pass and Gridlite PE", font=FH, fill=INK)
y = 70
for bl in blocks:
    for name, b in bl:
        dr.text((28, y + b.height // 2 - 8), name, font=F, fill=DIM); im.paste(b, (158, y)); y += b.height + 6
    y += 18
dr.text((28, y + 8), "At the chrome size in the game (2 px between dots), shown at twice its size", font=F, fill=DIM); y += 42
for bl in small:
    for name, b in bl:
        dr.text((28, y + b.height - 8), name, font=F, fill=DIM); im.paste(b.resize((b.width * 2, b.height * 2), Image.NEAREST), (158, y)); y += b.height * 2 + 4
    y += 12
out = os.path.join(HERE, "hand-vs-gridlite.png"); im.crop((0, 0, W, y + 20)).save(out); print("wrote", out)
