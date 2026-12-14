"""Our dot font beside Gridlite PE, every glyph: writes a sheet with, per glyph, Gridlite's drawing, ours,
and the two laid over each other (white: both, orange: only Gridlite, blue: only ours).

Run from the repository root: python3 design/ui/dot-font/ours_vs_gridlite.py [--pairs] [OUT.png]
--pairs: the plain sheet instead: each glyph large, Gridlite's on the left and ours on the right, nothing else.
Ours is hand/glyphs.txt; a glyph Wrysk drew themselves (a D pick in hand/picks.txt) is marked.
Needs fontTools, Pillow and the Gridlite font file (not in git). OUT defaults to ours-vs-gridlite.png
beside this file.
"""
import os, re, sys
sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
ns = {}
exec(open(os.path.join(HERE, "overlay_sheet.py")).read().split("CHARS = [chr(i)")[0], ns)   # contours, dots, matrix, G
sys.path.insert(0, os.path.join(HERE, "hand")); import sheet
from PIL import Image, ImageDraw, ImageFont

PAIRS = "--pairs" in sys.argv
if PAIRS: sys.argv.remove("--pairs")
table = sheet.load()[0]
chars = [chr(c) for c in sorted(table) if c != 0x20]
ours = {chr(c): {(j - 1, 9 - i) for i, r in enumerate(rows) for j, v in enumerate(r) if v == "#"} for c, rows in table.items()}
grid, _ = ns["matrix"](ns["G"], chars + [" "])
grid[" "] = set(); ours[" "] = set()
drawn = {chr(int(cp, 16)) for cp in re.findall(r"^U\+([0-9A-F]{4})  .  D", open(os.path.join(HERE, "hand", "picks.txt"), encoding="utf-8").read(), re.M)}

allc = set().union(*[s for s in list(ours.values()) + [s for s in grid.values() if s]])
C0, C1 = min(-1, min(c for c, _ in allc)), max(5, max(c for c, _ in allc))
R0, R1 = min(-2, min(r for _, r in allc)), max(7, max(r for _, r in allc))
P = 14 if PAIRS else 9
DW, DH = (C1 - C0 + 1) * P, (R1 - R0 + 1) * P
GAP, PAD, LAB = (16 if PAIRS else 10), 12, 24
TW, TH = DW * (2 if PAIRS else 3) + GAP * (1 if PAIRS else 2) + PAD * 2, DH + LAB + PAD + (8 if PAIRS else 20)
PER = 8
# the neon UI's colours (design/ui/design-language.md): the panel's violets, ink, hot for Gridlite, accent for ours
def rgb(h): return tuple(int(h[i:i + 2], 16) for i in (0, 2, 4))
BG, TILE, GRIDC = rgb("100632"), rgb("1D0D50"), rgb("3D2A85")
INK, DIM, SAME, MINE = rgb("F7F0FF"), rgb("A595D8"), rgb("FDA243"), rgb("FFD6F6")
HOT, ACCENT = rgb("F25BDB"), rgb("42C5F8")
BOTH, GONLY, OONLY = INK, HOT, ACCENT
GTINT, OTINT = HOT, ACCENT
def font(sz, bold=False):
    for p in ("/usr/share/fonts/TTF/DejaVuSans%s.ttf" % ("-Bold" if bold else ""), "/usr/share/fonts/noto/NotoSans-%s.ttf" % ("Bold" if bold else "Regular")):
        try: return ImageFont.truetype(p, sz)
        except OSError: pass
    return ImageFont.load_default(sz)
F, FB, FH, FS = font(13), font(14, True), font(22, True), font(11)

def draw_cells(dr, ox, oy, cells, colour, pitch=P, field=True, c0=None, c1=None):
    c0 = C0 if c0 is None else c0; c1 = C1 if c1 is None else c1
    for r in range(R0, R1 + 1):
        for c in range(c0, c1 + 1):
            cx, cy = ox + (c - c0) * pitch + pitch // 2, oy + (R1 - r) * pitch + pitch // 2
            col = colour(c, r)
            if col is None:
                if field: dr.point((cx, cy), fill=GRIDC)
                continue
            s = pitch - 3 if pitch > 6 else pitch - 2
            dr.rectangle([cx - s // 2, cy - s // 2, cx - s // 2 + s - 1, cy - s // 2 + s - 1], fill=col)

def tile(dr, ox, oy, ch):
    g, o = grid.get(ch), ours[ch]
    dr.rounded_rectangle([ox, oy, ox + TW - 6, oy + TH - 6], 6, fill=TILE, outline=MINE if ch in drawn else None)
    dr.text((ox + PAD, oy + 5), ch, font=FB, fill=INK)
    dr.text((ox + PAD + 22, oy + 7), "U+%04X" % ord(ch), font=FS, fill=DIM)
    if g is None: note, col = "not in Gridlite", DIM
    elif g == o: note, col = "same", SAME
    else: note, col = ("1 dot differs" if len(g ^ o) == 1 else "%d dots differ" % len(g ^ o)), DIM
    if ch in drawn: note = "yours · " + note
    w = dr.textlength(note, font=F); dr.text((ox + TW - 6 - PAD - w, oy + 6), note, font=F, fill=col)
    y = oy + LAB + 4
    x = ox + PAD
    if PAIRS:
        if g is not None: draw_cells(dr, x, y, g, lambda c, r: GTINT if (c, r) in g else None)
        draw_cells(dr, x + DW + GAP, y, o, lambda c, r: OTINT if (c, r) in o else None)
        return
    if g is not None: draw_cells(dr, x, y, g, lambda c, r: BOTH if (c, r) in g else None)
    draw_cells(dr, x + DW + GAP, y, o, lambda c, r: BOTH if (c, r) in o else None)
    if g is not None:
        draw_cells(dr, x + (DW + GAP) * 2, y, None, lambda c, r: BOTH if (c, r) in g and (c, r) in o else GONLY if (c, r) in g else OONLY if (c, r) in o else None)
    for k, lab in enumerate(("Gridlite", "ours", "overlaid")):
        dr.text((x + (DW + GAP) * k, y + DH + 1), lab, font=FS, fill=DIM)

def line(dr, ox, oy, text, src, pitch, col):
    for k, ch in enumerate(text):
        cells = src.get(ch) or set()
        draw_cells(dr, ox + k * 7 * pitch, oy, cells, lambda c, r: col if (c, r) in cells else None, pitch, False, -1, 5)

def rule(dr, x0, x1, y):   # the UI's dotted rule
    for x in range(x0, x1, 6): dr.rectangle([x, y, x + 2, y + 2], fill=HOT)

GROUPS = [("Capitals", [c for c in chars if "A" <= c <= "Z"]), ("Lower case", [c for c in chars if "a" <= c <= "z"]),
          ("Figures", [c for c in chars if "0" <= c <= "9"]), ("Punctuation and symbols", [c for c in chars if ord(c) < 127 and not c.isalnum()]),
          ("Outside ASCII", [c for c in chars if ord(c) > 127])]
SAMPLES = ["Cubarium  Lanternjaw", "LOAD NEW WORLD 0123456789", "The quick brown fox jumps", "over the lazy dog. 12:45 #7"]
SP = 6
sample_h = len(SAMPLES) * ((R1 - R0 + 1) * SP * 2 + 34)
W = PER * TW + 24 + 6
H = 96 + sample_h + sum(46 + -(-len(cs) // PER) * TH for _, cs in GROUPS) + 20
im = Image.new("RGB", (W, H), BG); dr = ImageDraw.Draw(im)
both = [c for c in chars if grid.get(c) is not None]
same = [c for c in both if grid[c] == ours[c]]
dr.text((24, 16), "Our dot font beside Gridlite PE", font=FH, fill=INK)
dr.text((24, 50), "%d glyphs in ours, %d also in Gridlite: %d of those are the same dot for dot. Pink outline: drawn by you (%d)." % (len(chars), len(both), len(same), len(drawn)), font=F, fill=DIM)
x = 24
for col, lab in (((GTINT, "left: Gridlite"), (OTINT, "right: ours")) if PAIRS else ((BOTH, "in both"), (GONLY, "only Gridlite"), (OONLY, "only ours"))):
    dr.rectangle([x, 74, x + 10, 84], fill=col); dr.text((x + 16, 71), lab, font=F, fill=INK); x += 34 + int(dr.textlength(lab, font=F))
y = 100
for s in SAMPLES:
    for lab, src, col in (("Gridlite", grid, HOT if PAIRS else INK), ("ours", ours, ACCENT if PAIRS else INK)):
        dr.text((24, y + 30), lab, font=F, fill=DIM)
        line(dr, 100, y, s, src, SP, col)
        y += (R1 - R0 + 1) * SP
    y += 34
for title, cs in GROUPS:
    if not cs: continue
    dr.text((24, y + 8), title.upper(), font=FB, fill=DIM); rule(dr, 24, W - 30, y + 32); y += 46
    for k, ch in enumerate(cs):
        tile(dr, 24 + (k % PER) * TW, y + (k // PER) * TH, ch)
    y += -(-len(cs) // PER) * TH
out = sys.argv[1] if len(sys.argv) > 1 else os.path.join(HERE, "ours-vs-gridlite.png")
im.crop((0, 0, W, y + 20)).save(out); print("wrote", out, im.size, "same:", "".join(same))
