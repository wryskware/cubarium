# Our own dot font (a backup for Gridlite)

Status: a trial behind a switch. The game uses Gridlite PE unless the dev panel's "Dot font" row is set to
Ours (`game/ui/neon/dot_font.gd`; `scripts/install-dot-font.sh` builds the table into
`game/fonts/cubarium-dots.ttf`, which is not committed). Wrysk asked for this on 2026-12-13 in case
Rosetta's licence for Gridlite is a bad deal; which drawing goes forward, and whether it replaces Gridlite, are
their calls.

## What is here

- `hand/glyphs.txt`: the glyph table, the final so far: Wrysk's pick of each glyph from the three passes, and
  15 glyphs they drew themselves in the page (# 4 7 : C D J U Y c e i l q r). One block per character, 13
  rows of 7, `#` lit and `.` unlit; the layout is in the first lines of `hand/sheet.py`. The three passes
  were drawn from scratch by Astra (gpt-6.3-astra), told not to look at any existing font.
- `hand/picks.txt`: Wrysk's picks and drawings as pasted from the page. `apply_picks.py` builds
  `hand/final.txt` from them (no pick takes C). `hand/c-candidates.txt`: six capital Cs by Astra, none
  liked more than the first pass's; Wrysk drew their own.
- `hand/pass1.txt`: the first pass as drawn (rounder). `hand/pass1-u.txt`: the same with its U redrawn (it
  read as a V). `hand/pass2.txt`: the second pass ("more sci-fi": squared, flat roofs, broken crossbars).
- `hand/pass3.txt`: the third pass, kept as it was shown.
- `pick.html` (written by `make_pick_page.py`): the three passes glyph by glyph, with a pick (A, B or C) and
  a note for each, a D tile that opens an editor to draw the glyph by hand, a preview of words in the picked
  mix, and the picks (with the drawn glyphs' dots) as text to copy. Open it in a browser. A browser with
  nothing stored starts from `hand/picks.txt`.
- `hand/sheet.py`: checks a table (`--check`), prints text as dots (`--print "TEXT"`), draws `hand/sheet.png`.
- `build_font.py TABLE OUT.ttf --name NAME`: builds the font file. It has Gridlite's lattice, metrics and four
  axes (`wght`, `BACK`, `RECT`, `ELSH`), so it takes Gridlite's place with no other change:
  `game/ui/neon/gridlite.gd` and the theme's font resources read it as they read Gridlite. The rules for the
  zones and the dot shapes are in the script's first lines. Font files are not committed; a build takes 7 s.
- `game/tests/dot_font_shots.gd`: the neon UI's scenes with a font file in Gridlite's place, for pictures.
- `overlay_sheet.py`, `hand_vs_gridlite.py`: the comparisons with Gridlite and Doto (they need both font files).
- `ours_vs_gridlite.py [OUT.png]`: every glyph of ours beside Gridlite's and the two overlaid, with sample lines.

## Found

- Gridlite and Doto share this lattice: a 5-dot-wide body in a 7-cell advance, 7-dot capitals, 5-dot lower
  case, descenders two rows down.
- The game already draws the unlit dots itself (`game/ui/neon/neon_dot_field.gd`); from the font it reads the
  lit outlines, each cell's zone and a dot's area.
- Of 94 glyphs, the final matches Gridlite dot for dot on 22 and Doto on 27 (the third pass: 23 and 30; the
  second: 12 and 22); Gridlite and Doto match each other on 23. None of the six candidate Cs matches either.

## Left to do if it is adopted

- A name for the font ("Cubarium Dots" is a working name), a home for the table and the generator outside
  `design/`, the built file imported like Gridlite's, and the six `game/ui/neon/fonts/*.tres` pointed at it.
