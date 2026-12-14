"""Build a glyph table from Wrysk's picks (the text pick.html exports).

    python3 design/ui/dot-font/apply_picks.py hand/picks.txt OUT.txt

A = hand/pass1-u.txt, B = hand/pass2.txt, C = hand/pass3.txt; a glyph with no pick takes C.
Prints the glyphs that carry a note: those still want redrawing by hand.
"""
import os, re, sys
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "hand"))
import sheet

src = {k: sheet.load(os.path.join(HERE, "hand", f))[0] for k, f in (("A", "pass1-u.txt"), ("B", "pass2.txt"), ("C", "pass3.txt"))}
picks, notes = {}, {}
for line in open(sys.argv[1], encoding="utf-8"):
    m = re.match(r"U\+([0-9A-F]{4})  (.)  ([ABC-])(?:  \| (.*))?$", line.rstrip("\n"))
    if not m: continue
    cp = int(m.group(1), 16)
    if m.group(3) != "-": picks[cp] = m.group(3)
    if m.group(4): notes[cp] = m.group(4)
out, count = [], {"A": 0, "B": 0, "C": 0}
for cp in sorted(src["C"]):
    p = picks.get(cp, "C")
    if cp not in src[p]: p = "C"
    count[p] += 1
    out.append(f"== U+{cp:04X} {chr(cp)}\n" + "\n".join(src[p][cp]) + "\n")
open(sys.argv[2], "w", encoding="utf-8").write("\n".join(out))
print(f"{len(out)} glyphs: {count['A']} from A, {count['B']} from B, {count['C']} from C ({len(picks)} picked)")
for cp, n in notes.items(): print(f"note U+{cp:04X} {chr(cp)}: {n}")
