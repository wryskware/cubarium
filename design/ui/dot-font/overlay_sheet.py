"""Gridlite PE and Doto laid over each other, dot for dot: writes gridlite-vs-doto.png beside this file.

Run from the repository root: python3 design/ui/dot-font/overlay_sheet.py
Both fonts are read at their default instance (wght 900: a lit dot fills its cell), so a dot's
bounding box names its cell. Column 0 is the leftmost of the five body columns, row 0 sits on the
baseline. Needs fontTools and Pillow, and the two font files (neither is in git).
"""
import os
from fontTools.ttLib import TTFont
from fontTools.pens.recordingPen import DecomposingRecordingPen
from PIL import Image, ImageDraw, ImageFont

def contours(font, gname):
    gs = font.getGlyphSet()
    pen = DecomposingRecordingPen(gs)
    gs[gname].draw(pen)
    out, cur = [], []
    for op, args in pen.value:
        if op == "moveTo":
            cur = [args[0]]
        elif op in ("lineTo", "qCurveTo", "curveTo"):
            cur += [a for a in args if a is not None]
        elif op in ("closePath", "endPath"):
            if cur: out.append(cur)
            cur = []
    return out

def dots(font, gname, min_side):
    res = []
    for c in contours(font, gname):
        xs = [p[0] for p in c]; ys = [p[1] for p in c]
        w, h = max(xs) - min(xs), max(ys) - min(ys)
        if max(w, h) < min_side: continue
        res.append(((min(xs) + max(xs)) / 2, (min(ys) + max(ys)) / 2, w, h))
    return res

G = ("game/fonts/gridlite-pe-vf-all.ttf", 400, 600, 200, 100)   # pitch, x of body col 0, y of row 0, min side
D = ("design/ui/round2/fonts/doto/Doto[ROND,wght].ttf", 100, 50, 50, 20)

def matrix(spec, chars):
    path, pitch, x0, y0, ms = spec
    f = TTFont(path); cm = f.getBestCmap(); out = {}; off = 0
    for ch in chars:
        if ord(ch) not in cm: out[ch] = None; continue
        cells = set()
        for x, y, w, h in dots(f, cm[ord(ch)], ms):
            c, r = (x - x0) / pitch, (y - y0) / pitch
            if abs(c - round(c)) > 0.01 or abs(r - round(r)) > 0.01: off += 1
            cells.add((round(c), round(r)))
        out[ch] = cells
    return out, off

CHARS = [chr(i) for i in range(33, 127)]
g, _ = matrix(G, CHARS)
d, _ = matrix(D, CHARS)

P = 14                      # px between dot centres
C0, C1, R0, R1 = -1, 5, -2, 7   # lattice shown: 7 columns, 10 rows
CW, CH = (C1 - C0 + 1) * P, (R1 - R0 + 1) * P
PAD, LAB = 12, 22
TW, TH = CW + PAD * 2, CH + PAD + LAB + 8
BG, TILE, GRID = (14, 12, 22), (24, 21, 36), (52, 48, 70)
BOTH, GONLY, DONLY = (226, 224, 234), (255, 140, 40), (60, 170, 255)
INK, DIM = (226, 224, 234), (150, 146, 170)
def font(sz, bold=False):
    for p in ("/usr/share/fonts/TTF/DejaVuSans%s.ttf" % ("-Bold" if bold else ""), "/usr/share/fonts/noto/NotoSans-%s.ttf" % ("Bold" if bold else "Regular"), "/usr/share/fonts/liberation/LiberationSans-%s.ttf" % ("Bold" if bold else "Regular")):
        try: return ImageFont.truetype(p, sz)
        except OSError: pass
    return ImageFont.load_default(sz)
F, FB, FH = font(13), font(13, True), font(20, True)

GROUPS = [("Capitals", [chr(i) for i in range(65, 91)]), ("Lower case", [chr(i) for i in range(97, 123)]),
          ("Figures", list("0123456789")), ("Punctuation and symbols", [chr(i) for i in range(33, 127) if not chr(i).isalnum()])]
PER = 13
def tile(dr, ox, oy, ch):
    a, b = g[ch], d[ch]
    dr.rectangle([ox, oy, ox + TW - 4, oy + TH - 4], fill=TILE)
    gx, gy = ox + PAD, oy + PAD
    # baseline rule under row 0
    by = gy + (R1 - 0 + 1) * P
    dr.line([gx - 4, by, gx + CW + 3, by], fill=(70, 64, 96))
    for r in range(R0, R1 + 1):
        for c in range(C0, C1 + 1):
            cx, cy = gx + (c - C0) * P + P // 2, gy + (R1 - r) * P + P // 2
            ina, inb = (c, r) in a, (c, r) in b
            if ina and inb: col, rad = BOTH, 5
            elif ina: col, rad = GONLY, 5
            elif inb: col, rad = DONLY, 5
            else: col, rad = GRID, 1
            dr.rectangle([cx - rad, cy - rad, cx + rad, cy + rad], fill=col)
    n = len(a ^ b)
    dr.text((ox + PAD, oy + PAD + CH + 4), ch, font=FB, fill=INK)
    t = "same" if n == 0 else "%d differ" % n
    dr.text((ox + TW - 4 - PAD - dr.textlength(t, font=F), oy + PAD + CH + 4), t, font=F, fill=(DIM if n else (120, 210, 140)))

rows = sum((len(cs) + PER - 1) // PER for _, cs in GROUPS)
W = PER * TW + 28 * 2 - 4
HEAD = 118
H = HEAD + rows * TH + len(GROUPS) * 36 + 24
im = Image.new("RGB", (W, H), BG); dr = ImageDraw.Draw(im)
dr.text((28, 22), "Gridlite PE and Doto, dot for dot", font=FH, fill=INK)
dr.text((28, 54), "Both fonts put a 5-dot-wide letter on the same lattice with 7-dot capitals, so each glyph is laid over the other cell for cell. The line marks the baseline.", font=F, fill=DIM)
x = 28
for col, lab in ((BOTH, "lit in both"), (GONLY, "Gridlite only"), (DONLY, "Doto only")):
    dr.rectangle([x, 84, x + 11, 95], fill=col); dr.text((x + 18, 82), lab, font=F, fill=INK); x += 18 + dr.textlength(lab, font=F) + 26
y = HEAD
for title, cs in GROUPS:
    same = sum(1 for c in cs if g[c] == d[c]); near = sum(1 for c in cs if 0 < len(g[c] ^ d[c]) <= 2)
    dr.text((28, y + 6), title, font=FB, fill=INK)
    dr.text((28 + dr.textlength(title, font=FB) + 14, y + 6), "%d of %d the same, %d more within 2 dots" % (same, len(cs), near), font=F, fill=DIM)
    y += 36
    for i, ch in enumerate(cs):
        tile(dr, 28 + (i % PER) * TW, y + (i // PER) * TH, ch)
    y += ((len(cs) + PER - 1) // PER) * TH
im.save(os.path.join(os.path.dirname(os.path.abspath(__file__)), "gridlite-vs-doto.png"))
print(im.size)
