class_name NeonGlyphs
extends RefCounted
## Pixel glyphs by name, for NeonPixels icons: the tool rows' 9 × 9 glyphs and the marks.
##
## The tool glyphs are round 5's, drawn for its mockup (design/ui/round5/index.html, `G9`)
## and tagged there as placeholders: the tool row is decided ("A tool button is a list row
## with a keycap"), these drawings are not. The marks are round 5's too: X refused or
## blocked, ! stuck, || interrupted, + pending, ... waiting (the X and its red are decided,
## "Blocked and refused are a red X").

const TOOLS := {
	"brush": ["......###", ".....###.", "....###..", "...###...", "..##.....", ".###.....", "####.....", "###......", "##......."],
	"plan": ["..#######", ".#.....##", "#######.#", "#.....#.#", "#.....#.#", "#.....#.#", "#.....##.", "#######..", "........."],
	"build": ["....#....", "...###...", "..#####..", ".#######.", "#########", ".#.....#.", ".#.###.#.", ".#.#.#.#.", ".#.#.#.#."],
	"beacon": ["....#....", "..#####..", "....#....", ".#..#..#.", "#...#...#", "....#....", "....#....", "...###...", "..#####.."],
	"store": ["#########", "#.......#", "#.#...#.#", "#..#.#..#", "#...#...#", "#..#.#..#", "#.#...#.#", "#.......#", "#########"],
	"rack": ["#.......#", "#########", "#.#.#.#.#", "#.#.#.#.#", "#.......#", "#########", "#.......#", "#.......#", "#.......#"],
	"latrine": [".........", ".#######.", ".#.....#.", ".#######.", "..#...#..", "..#...#..", "..#####..", "..#...#..", "#########"],
	"bench": [".........", ".........", "#########", "#########", ".#.....#.", ".#.....#.", ".#.....#.", ".#.....#.", "........."],
}

const MARKS := {
	"refused": ["#...#", ".#.#.", "..#..", ".#.#.", "#...#"],
	"stuck": ["#", "#", "#", ".", "#"],
	"interrupted": ["#.#", "#.#", "#.#", "#.#", "#.#"],
	"pending": [".#.", "###", ".#."],
	"waiting": ["#.#.#"],
}


## The lit cells of glyph `name` (a tool's or a mark's), as NeonPixels takes them.
static func pixels(name: String) -> PackedVector2Array:
	var rows: Array = TOOLS.get(name, MARKS.get(name, []))
	var out := PackedVector2Array()
	for y in rows.size():
		var row: String = rows[y]
		for x in row.length():
			if row[x] == "#":
				out.append(Vector2(x, y))
	return out
