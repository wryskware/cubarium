extends RefCounted
## **The colony HUD's interim look, named in one place** (ORDERS-UI-SHELL). The look is
## Wrysk's: everything here is a stand-in made from the neon kit as it is. The only colours
## he has called are amber glow = pending and white glow = highlighted
## (design/art-direction/cyber-model.md, 2026-10-22); nothing else is coloured.
##
## Each entry's name is what the report lists for him.

## His two calls. The exact amber is not his (no value was given): an interim pick.
const AMBER := Color(1.0, 0.71, 0.28)
const WHITE := Color(1.0, 1.0, 1.0)

## The marks: one per state, a kit Keycap label holding one of these.
const GLYPHS := {
	"open": "+",            # an order with nothing wrong (pending: amber)
	"not_delivered": "...", # its drone en route, or failed
	"impossible": "!",
	"interrupted": "||",
	"refused": "X",
}
## Theme variation of a mark (the kit's keycap label).
const GLYPH_VARIATION := &"Keycap"

## The brush's intent footprint: amber circles at the stroke's projected samples, this wide
## (screen px) and this opaque.
const FOOTPRINT_WIDTH := 2.0
const FOOTPRINT_ALPHA := 0.55
## The cursor's brush ring while armed (the footprint the next press would paint).
const CURSOR_ALPHA := 0.35
## The drone en route: a dot this big (screen px), amber, and its straight path faint.
const DRONE_DOT_PX := 5.0
const DRONE_PATH_ALPHA := 0.25

## The ring: kit chips on a circle this far (px) round the press point; moving the pointer
## further than PICK_PX from the press picks the segment it went through.
const RING_RADIUS_PX := 78.0
const RING_PICK_PX := 46.0

## How close (px) the pointer must be to a mark to hover it.
const GLYPH_HOVER_PX := 16.0
