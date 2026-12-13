"""Check and show the hand-drawn dot font in glyphs.txt (beside this file).

    python3 sheet.py --check            validate the table, print what is wrong, exit 1 if anything is
    python3 sheet.py --print "Text 12"  print the text as dots in the terminal
    python3 sheet.py                    validate, then write sheet.png beside this file (needs Pillow)

The table: one block per character, a header line `== U+0041 A` and then 13 lines of 7 characters,
top row first, `#` a lit dot and `.` an unlit one. Line 1 is row 9 and line 13 is row -3:
capitals and figures stand on line 10 (row 0, the baseline) and reach line 4 (row 6); lower case
reaches line 6 (row 4); descenders hang to line 12 (row -2). Letters are drawn in columns 2 to 6;
columns 1 and 7 are the gap between letters.
"""
import os, sys
HERE = os.path.dirname(os.path.abspath(__file__))
COLS, ROWS, TOP = 7, 13, 9          # line i of a block is row TOP - i
WANT = list(range(0x20, 0x7F))

def load(path=os.path.join(HERE, "glyphs.txt")):
    glyphs, problems, cur, cp = {}, [], None, None
    for n, line in enumerate(open(path, encoding="utf-8").read().split("\n"), 1):
        if line.startswith("#!") or (cur is None and (line.startswith("# ") or line == "#")) or (line.strip() == "" and (cur is None or len(cur) == ROWS)):
            continue
        if line.startswith("== U+"):
            if cur is not None and len(cur) != ROWS: problems.append(f"U+{cp:04X}: {len(cur)} rows, wanted {ROWS}")
            cp = int(line[5:9], 16); cur = []
            if cp in glyphs: problems.append(f"U+{cp:04X}: more than one block")
            glyphs[cp] = cur
            continue
        if cur is None: problems.append(f"line {n}: text before the first block"); continue
        if len(line) != COLS or set(line) - set("#."): problems.append(f"line {n} (U+{cp:04X}): wanted {COLS} of '#' and '.', got {line!r}")
        cur.append(line)
    if cur is not None and len(cur) != ROWS: problems.append(f"U+{cp:04X}: {len(cur)} rows, wanted {ROWS}")
    for c in WANT:
        if c not in glyphs: problems.append(f"U+{c:04X} {chr(c)!r}: missing")
        elif c != 0x20 and not any("#" in r for r in glyphs[c]): problems.append(f"U+{c:04X} {chr(c)!r}: not drawn yet")
    notes = []
    for c, rows in glyphs.items():
        if len(rows) != ROWS or any(len(r) != COLS for r in rows): continue
        if any(r[0] == "#" or r[-1] == "#" for r in rows): notes.append(f"U+{c:04X} {chr(c)!r}: uses a gap column (fine if it is meant to touch its neighbours)")
        if any("#" in rows[i] for i in (0, 1, ROWS - 1)): notes.append(f"U+{c:04X} {chr(c)!r}: lit above row 7 or below row -2")
    return glyphs, problems, notes

def lit(glyphs, text):
    """Lit cells of a line of text as (column, line) pairs, and its width in columns."""
    cells = set()
    for k, ch in enumerate(text):
        for i, row in enumerate(glyphs.get(ord(ch), [])):
            for j, v in enumerate(row):
                if v == "#": cells.add((k * COLS + j, i))
    return cells, len(text) * COLS

def show(glyphs, text):
    cells, w = lit(glyphs, text)
    for i in range(ROWS):
        print("".join("#" if (x, i) in cells else "." for x in range(w)))

SAMPLES = [" CUBARIUM ", " Cubarium ", "Lanternjaw  Littershredder", "COLONY 0123456789", "SAVE  LOAD  SETTINGS  QUIT", "The quick brown fox jumps", "over the lazy dog. 12:45", "+-=/*<>()[]{}!?&@#$%^~_|\\", "O0 I1l| S5 B8 Z2 G6 rn m"]

def sheet(glyphs):
    from PIL import Image, ImageDraw, ImageFont
    BG, PANEL, UNLIT, LIT, INK, DIM = (12, 6, 34), (22, 10, 58), (58, 36, 112), (255, 214, 246), (230, 224, 240), (150, 140, 180)
    def font(sz):
        for p in ("/usr/share/fonts/TTF/DejaVuSans.ttf", "/usr/share/fonts/noto/NotoSans-Regular.ttf"):
            try: return ImageFont.truetype(p, sz)
            except OSError: pass
        return ImageFont.load_default(sz)
    F, FH = font(13), font(20)
    def line(text, pitch, dot_w, dot_h, field=True):
        cells, w = lit(glyphs, text)
        im = Image.new("RGB", (w * pitch, ROWS * pitch), PANEL); dr = ImageDraw.Draw(im)
        for i in range(ROWS):
            for x in range(w):
                on = (x, i) in cells
                if not on and not field: continue
                dw, dh = (dot_w, dot_h) if on else (max(1, dot_w // 3), max(1, dot_w // 3))
                x0, y0 = x * pitch + (pitch - dw) // 2, i * pitch + (pitch - dh) // 2
                dr.rectangle([x0, y0, x0 + dw - 1, y0 + dh - 1], fill=LIT if on else UNLIT)
        return im
    big = [line(s, 8, 6, 6) for s in SAMPLES]
    # the chrome size in the game: 2 px between dots, a lit dot about 1.5 x 1.7 px, drawn here 8x and shrunk
    small = [line(s.upper(), 16, 12, 14, field=False).resize((len(s) * COLS * 2, ROWS * 2), Image.BOX) for s in (SAMPLES[0], SAMPLES[3], SAMPLES[4], SAMPLES[7])]
    P, PER = 12, 16
    TW, TH = COLS * P + 20, ROWS * P + 34
    chars = [c for c in sorted(glyphs) if c != 0x20]
    rows = (len(chars) + PER - 1) // PER
    W = max(PER * TW + 56, max(b.width for b in big) + 56)
    H = 70 + sum(b.height + 10 for b in big) + 50 + sum(s.height * 2 + 8 for s in small) + 60 + rows * TH + 30
    im = Image.new("RGB", (W, H), BG); dr = ImageDraw.Draw(im)
    dr.text((28, 22), "Our own dot font", font=FH, fill=INK)
    y = 70
    for b in big: im.paste(b, (28, y)); y += b.height + 10
    dr.text((28, y + 12), "At the chrome size in the game (2 px between dots), shown at twice its size", font=F, fill=DIM); y += 44
    for s in small: im.paste(s.resize((s.width * 2, s.height * 2), Image.NEAREST), (28, y)); y += s.height * 2 + 8
    dr.text((28, y + 14), "Every character", font=F, fill=DIM); y += 46
    for k, c in enumerate(chars):
        ox, oy = 28 + (k % PER) * TW, y + (k // PER) * TH
        im.paste(line(chr(c), P, 9, 9), (ox, oy))
        dr.line([ox, oy + (TOP + 1) * P, ox + COLS * P - 1, oy + (TOP + 1) * P], fill=(110, 80, 170))
        dr.text((ox + 2, oy + ROWS * P + 4), chr(c), font=F, fill=INK)
    out = os.path.join(HERE, "sheet.png"); im.save(out); print("wrote", out, im.size)

if __name__ == "__main__":
    glyphs, problems, notes = load()
    if len(sys.argv) > 2 and sys.argv[1] == "--print":
        show(glyphs, sys.argv[2]); sys.exit(0)
    for n in notes: print("note:", n)
    for p in problems: print("PROBLEM:", p)
    print(f"{len(glyphs)} blocks, {len(problems)} problems, {len(notes)} notes")
    if problems: sys.exit(1)
    if "--check" not in sys.argv: sheet(glyphs)
