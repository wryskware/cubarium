#!/usr/bin/env bash
# Build our own dot font from its glyph table and put it where the game's dot-font switch
# reads it (game/fonts/cubarium-dots.ttf; game/ui/neon/dot_font.gd, the dev panel's
# "Dot font" row). The font file is not committed, like every font file: run this after a
# fresh checkout, and again whenever the table changes. About 7 s; it needs python3 with
# fontTools.
#
#   scripts/install-dot-font.sh [TABLE]      TABLE: design/ui/dot-font/hand/glyphs.txt
#
# The new file replaces the old one in one step, so it is safe while the app runs; the app
# reads it the next time the row is set to Ours.
set -euo pipefail
repo=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
table=${1:-$repo/design/ui/dot-font/hand/glyphs.txt}
out=$repo/game/fonts/cubarium-dots.ttf
tmp=$repo/game/fonts/.cubarium-dots.building.ttf
trap 'rm -f "$tmp"' EXIT
python3 "$repo/design/ui/dot-font/build_font.py" "$table" "$tmp" --name "Cubarium Dots"
mv -f "$tmp" "$out"
echo "installed $out from $table"
