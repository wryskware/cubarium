"""Build a dot-matrix font file from a glyph table (hand/glyphs.txt and its like).

    python3 design/ui/dot-font/build_font.py TABLE.txt OUT.ttf --name "Family Name"

The font is made to take Gridlite PE's place in the game with nothing else changed, so it has the
same lattice, metrics and axes, and game/ui/neon/gridlite.gd reads it as it reads Gridlite:

- 5200 units per em; every glyph is 7 cells wide (2800) and 13 tall, cells of 400 units, the first
  dot centre at (200, 200) from the pen on the baseline, rows -3..9 (ascent 4000, descent 1200).
- Every one of a glyph's 91 cells holds one dot, and each dot belongs to one zone:
    lit   the glyph's own dots, sized by `wght` (1..900, default 900);
    BACK  the unlit dots behind the letter, sized by `BACK` (1..900, default 1): whole rows across
          the advance, rows 0..4 always, up to row 6 or 7 if the letter reaches there, down to row
          -2 if it goes below the baseline; a space has none;
    RECT  every other cell, sized by `RECT` (1..900, default 1).
- A dot at axis value v has size s = (v - 1) / 899 of its cell. `ELSH` (1..4, default 3) shapes
  every dot: 1 rows (full width, height s), 2 columns (width s, full height), 3 squares (side s),
  4 rounds (diameter s), and evenly between.

Needs fontTools.
"""
import argparse, io, math, os, sys
from fontTools.fontBuilder import FontBuilder
from fontTools.ttLib import TTFont
from fontTools.ttLib.tables._g_l_y_f import Glyph, GlyphCoordinates
from fontTools.ttLib.tables import ttProgram
from fontTools.designspaceLib import DesignSpaceDocument, AxisDescriptor, SourceDescriptor
from fontTools import varLib

UPM, PITCH, COLS, ROWS, ROW_LOW = 5200, 400, 7, 13, -3
HALF = PITCH // 2
ADVANCE = COLS * PITCH
ASCENT, DESCENT = 4000, -1200
K = math.tan(math.pi / 8)        # control-point distance for a quarter circle in two quadratic arcs
LIT, BACK, RECT = 2, 1, 0
AXES = [("wght", 1, 900, 900, "Weight"), ("BACK", 1, 1, 900, "Background"), ("RECT", 1, 1, 900, "Rectangle"), ("ELSH", 1, 3, 4, "Element Shape")]


def read_table(path):
    """{codepoint: 13 strings of 7, top row first}"""
    glyphs, cur = {}, None
    for line in open(path, encoding="utf-8").read().split("\n"):
        if line.startswith("== U+"):
            cur = glyphs.setdefault(int(line[5:9], 16), [])
        elif cur is not None and len(cur) < ROWS and len(line) == COLS and not set(line) - set("#."):
            cur.append(line)
    bad = [f"U+{c:04X}" for c, r in glyphs.items() if len(r) != ROWS]
    if bad:
        sys.exit("these blocks are not 13 rows of 7: " + " ".join(bad))
    return glyphs


def zones(rows):
    """The zone of each cell, row-major from row ROW_LOW up."""
    lit = {(ROW_LOW + ROWS - 1 - i, j) for i, r in enumerate(rows) for j, v in enumerate(r) if v == "#"}
    res = [RECT] * (ROWS * COLS)
    if lit:
        top = max(r for r, _ in lit)
        low = -2 if min(r for r, _ in lit) < 0 else 0
        high = 7 if top >= 7 else 6 if top >= 5 else 4
        for r in range(low, high + 1):
            for c in range(COLS):
                res[(r - ROW_LOW) * COLS + c] = BACK
        for r, c in lit:
            res[(r - ROW_LOW) * COLS + c] = LIT
    return res


def dot(cx, cy, s, elsh):
    """One dot's 16 points (8 on the curve, 8 off), clockwise, for size s (0..1) and a whole ELSH."""
    a = HALF if elsh == 1 else HALF * s
    b = HALF if elsh == 2 else HALF * s
    r = a if elsh == 4 else 0.0
    k = r * K
    pts = [(-a + r, b, 1), (a - r, b, 1), (a - r + k, b, 0), (a, b - r + k, 0),
           (a, b - r, 1), (a, -b + r, 1), (a, -b + r - k, 0), (a - r + k, -b, 0),
           (a - r, -b, 1), (-a + r, -b, 1), (-a + r - k, -b, 0), (-a, -b + r - k, 0),
           (-a, -b + r, 1), (-a, b - r, 1), (-a, b - r + k, 0), (-a + r - k, b, 0)]
    return [(round(cx + x), round(cy + y), on) for x, y, on in pts]


def glyph(zone, size, elsh):
    """A glyph with one contour per cell; size = {zone: s}."""
    coords, flags, ends = [], [], []
    for i, z in enumerate(zone):
        cx, cy = HALF + (i % COLS) * PITCH, HALF + (ROW_LOW + i // COLS) * PITCH
        for x, y, on in dot(cx, cy, size[z], elsh):
            coords.append((x, y)); flags.append(on)
        ends.append(len(coords) - 1)
    g = Glyph()
    g.numberOfContours = len(ends)
    g.coordinates = GlyphCoordinates(coords)
    g.flags = bytearray(flags)
    g.endPtsOfContours = ends
    g.program = ttProgram.Program(); g.program.fromBytecode(b"")
    return g


def master(table, name, size, elsh):
    order = [".notdef"] + [f"uni{c:04X}" for c in sorted(table)]
    box = ["......."] * 3 + [".#####."] + [".#...#."] * 5 + [".#####."] + ["......."] * 3
    zone = {".notdef": zones(box), **{f"uni{c:04X}": zones(r) for c, r in table.items()}}
    fb = FontBuilder(UPM, isTTF=True)
    fb.setupGlyphOrder(order)
    cmap = {c: f"uni{c:04X}" for c in table}
    if 0x20 in table:
        cmap[0xA0] = "uni0020"
    fb.setupCharacterMap(cmap)
    glyphs = {n: glyph(zone[n], size, elsh) for n in order}
    fb.setupGlyf(glyphs)
    fb.setupHorizontalMetrics({n: (ADVANCE, HALF) for n in order})
    fb.setupHorizontalHeader(ascent=ASCENT, descent=DESCENT)
    fb.setupNameTable({"familyName": name, "styleName": "Regular"})
    fb.setupOS2(sTypoAscender=ASCENT, sTypoDescender=DESCENT, sTypoLineGap=0, usWinAscent=ASCENT, usWinDescent=-DESCENT,
                sxHeight=5 * PITCH, sCapHeight=7 * PITCH)
    fb.setupPost(isFixedPitch=1)
    buf = io.BytesIO(); fb.font.save(buf); buf.seek(0)
    return TTFont(buf)


def build(table_path, out_path, name):
    table = read_table(table_path)
    ds = DesignSpaceDocument()
    for tag, lo, default, hi, label in AXES:
        a = AxisDescriptor(); a.tag = a.name = tag; a.minimum, a.default, a.maximum = lo, default, hi
        a.labelNames = {"en": label}
        ds.addAxis(a)
    # at each whole ELSH: the default sizes, then each zone moved to its other end
    for elsh in (3, 1, 2, 4):
        for wght, back, rect in ((900, 1, 1), (1, 1, 1), (900, 900, 1), (900, 1, 900)):
            s = SourceDescriptor()
            s.location = {"wght": wght, "BACK": back, "RECT": rect, "ELSH": elsh}
            s.font = master(table, name, {LIT: (wght - 1) / 899, BACK: (back - 1) / 899, RECT: (rect - 1) / 899}, elsh)
            ds.addSource(s)
    font, _, _ = varLib.build(ds)
    os.makedirs(os.path.dirname(os.path.abspath(out_path)), exist_ok=True)
    font.save(out_path)
    return len(table)


if __name__ == "__main__":
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("table"); ap.add_argument("out"); ap.add_argument("--name", default="Cubarium Dots")
    a = ap.parse_args()
    n = build(a.table, a.out, a.name)
    print(f"wrote {a.out}: {n} characters, {os.path.getsize(a.out)} bytes")
