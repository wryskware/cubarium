extends RefCounted
## **What is left of the colony HUD's interim look** (ORDERS-UI-SHELL). The HUD itself is
## Wrysk's round 5 pick (colony_hud.tscn, from the neon kit: bracket frames, tool rows, the
## rail, NeonMark); what stays here is the interim overlay on the world, which no round has
## designed: the brush's footprint and ring, the drones, and the marks' hover reach.
##
## Each entry's name is what the report lists for them.

## Wrysk's call: amber glow = pending (the brush's footprint and the drones). The exact amber is
## not theirs (no value was given): an interim pick, the same as the marks' `pending`.
const AMBER := Color(1.0, 0.71, 0.28)

## The marks' states as characters, one per state: each mark's Label holds one (the hover and
## the tests read it); its NeonMark (ui/neon/neon_mark.gd) draws it.
const GLYPHS := {
	"open": "+",            # an order with nothing wrong (pending: amber)
	"not_delivered": "...", # its drone en route, or failed
	"impossible": "X",
	"stuck": "!",
	"interrupted": "||",
	"refused": "X",
}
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
