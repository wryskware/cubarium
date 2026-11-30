@tool
class_name NeonMark
extends Control
## A mark: refused or blocked (a red X), stuck (!), interrupted (||), pending (+) or
## waiting (...), as a pixel glyph (NeonGlyphs.MARKS). In a table or the rail it is the
## glyph alone; over the world it is `boxed`: the glyph in a dark square with a notched ring
## in its colour (round 5's world marks).
##
## Colours are the theme's, type NeonMark: `bad` (#FF4F6E) for blocked and refused X marks
## and for a stuck colonist's !,
## `pending` (amber) for +, `quiet` (the labels lavender) for || and ..., `highlight`
## (white) while `highlighted`, and `backing` behind a boxed mark.

enum Kind { NONE, REFUSED, STUCK, INTERRUPTED, PENDING, WAITING }

const _NAMES := {Kind.REFUSED: "refused", Kind.STUCK: "stuck", Kind.INTERRUPTED: "interrupted",
	Kind.PENDING: "pending", Kind.WAITING: "waiting"}
const _COLOURS := {Kind.REFUSED: &"bad", Kind.STUCK: &"bad", Kind.INTERRUPTED: &"quiet",
	Kind.PENDING: &"pending", Kind.WAITING: &"quiet"}

@export var kind := Kind.REFUSED:
	set(v):
		# The same value again (marks set every frame) changes nothing.
		if v == kind:
			return
		kind = v
		update_minimum_size()
		queue_redraw()
@export_range(1, 16, 1, "suffix:px") var pixel_size := 3:
	set(v):
		pixel_size = v
		update_minimum_size()
		queue_redraw()
## Drawn white (a hovered or pinned mark).
@export var highlighted := false:
	set(v):
		if v == highlighted:
			return
		highlighted = v
		queue_redraw()

@export_group("Box")
## The world mark: the glyph centred in a dark square with a notched ring.
@export var boxed := false:
	set(v):
		boxed = v
		update_minimum_size()
		queue_redraw()
@export_range(8, 128, 1, "suffix:px") var box_size := 36:
	set(v):
		box_size = v
		update_minimum_size()
		queue_redraw()
@export_range(0, 16, 1, "suffix:px") var ring_width := 3:
	set(v):
		ring_width = v
		queue_redraw()


## The kind for a colony mark state (colony_log.gd's: refused, impossible, stuck, interrupted,
## not_delivered, open); NONE for anything else.
static func kind_of(state: String) -> Kind:
	return {"refused": Kind.REFUSED, "impossible": Kind.REFUSED, "stuck": Kind.STUCK, "interrupted": Kind.INTERRUPTED,
		"open": Kind.PENDING, "not_delivered": Kind.WAITING}.get(state, Kind.NONE)


func colour() -> Color:
	if highlighted:
		return get_theme_color(&"highlight", &"NeonMark")
	return get_theme_color(_COLOURS.get(kind, &"quiet"), &"NeonMark")


func _cells() -> Vector2:
	var m := Vector2.ZERO
	for p in NeonGlyphs.pixels(_NAMES.get(kind, "")):
		m = m.max(p + Vector2.ONE)
	return m


func _get_minimum_size() -> Vector2:
	if boxed:
		return Vector2(box_size, box_size)
	return _cells() * pixel_size


func _draw() -> void:
	if kind == Kind.NONE:
		return
	var c := colour()
	if boxed:
		var r := Rect2(((size - Vector2(box_size, box_size)) * 0.5).floor(), Vector2(box_size, box_size))
		draw_rect(r, get_theme_color(&"backing", &"NeonMark"))
		var w := float(ring_width)
		# notched, just outside the square: four sides, the corner squares left empty
		draw_rect(Rect2(r.position.x, r.position.y - w, r.size.x, w), c)
		draw_rect(Rect2(r.position.x, r.end.y, r.size.x, w), c)
		draw_rect(Rect2(r.position.x - w, r.position.y, w, r.size.y), c)
		draw_rect(Rect2(r.end.x, r.position.y, w, r.size.y), c)
	var g := _cells() * pixel_size
	var o := ((size - g) * 0.5).floor()
	for p in NeonGlyphs.pixels(_NAMES[kind]):
		draw_rect(Rect2(o + p * pixel_size, Vector2(pixel_size, pixel_size)), c)
