@tool
class_name NeonPriorityDots
extends Control
## Priority dots (round 5's order card and plan view): one square per level, lit up to the
## priority. The order card's are #FFD6F6 (the mockup's `pri hot`); the plan view's pending
## ones are amber. A click on a dot sets the priority to that dot.
##
## Same index API as the dot slider (`changed(index)`, `index` set quietly, `choose(i)` as a
## viewer): index 0 is one dot.

signal changed(index: int)

@export_range(1, 16, 1) var levels := 5:
	set(v):
		v = maxi(v, 1)
		# The same value again (a card set every frame it shows) changes nothing.
		if v == levels:
			return
		levels = v
		update_minimum_size()
		queue_redraw()
## The lit dots minus one (0: one dot lit).
@export var index := 2:
	set(v):
		v = clampi(v, 0, levels - 1)
		if v == index:
			return
		index = v
		queue_redraw()

@export_group("Dots")
@export_range(1, 32, 1, "suffix:px") var dot_size := 9:
	set(v):
		dot_size = v
		update_minimum_size()
		queue_redraw()
@export_range(0, 32, 1, "suffix:px") var gap := 3:
	set(v):
		gap = v
		update_minimum_size()
		queue_redraw()
@export var lit_color := Color("#FFD6F6"):
	set(v):
		lit_color = v
		queue_redraw()
@export var unlit_color := Color(165 / 255.0, 149 / 255.0, 216 / 255.0, 0.25):
	set(v):
		unlit_color = v
		queue_redraw()


func choose(i: int) -> void:
	i = clampi(i, 0, levels - 1)
	if i == index:
		return
	index = i
	changed.emit(i)


func _get_minimum_size() -> Vector2:
	return Vector2(levels * dot_size + (levels - 1) * gap, dot_size)


func _origin() -> Vector2:
	return Vector2(0, floorf((size.y - dot_size) * 0.5))


func _draw() -> void:
	var o := _origin()
	for i in levels:
		draw_rect(Rect2(o + Vector2(i * (dot_size + gap), 0), Vector2(dot_size, dot_size)),
			lit_color if i <= index else unlit_color)


func _gui_input(event: InputEvent) -> void:
	if event is InputEventMouseButton and event.pressed and event.button_index == MOUSE_BUTTON_LEFT:
		var i := int(floorf(event.position.x / float(dot_size + gap)))
		if i >= 0 and i < levels:
			choose(i)
			accept_event()
