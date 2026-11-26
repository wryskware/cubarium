@tool
class_name NeonNeedDots
extends Control
## A need as a short row of lit dots (round 5's colonist table: hunger, rest and fear, six
## 3 × 6 px dots on a 6 px pitch, lit cyan up to the value). The same cyan and unlit
## lavender as the dot-row progress; there is no white edge dot. The Colonists page's
## table uses it too.

@export_range(0.0, 1.0, 0.001) var value := 0.5:
	set(v):
		value = clampf(v, 0.0, 1.0)
		queue_redraw()
@export_range(1, 32, 1) var count := 6:
	set(v):
		count = v
		update_minimum_size()
		queue_redraw()

@export_group("Dots")
@export var dot_size := Vector2i(3, 6):
	set(v):
		dot_size = v
		update_minimum_size()
		queue_redraw()
@export_range(1, 64, 1, "suffix:px") var pitch := 6:
	set(v):
		pitch = v
		update_minimum_size()
		queue_redraw()
@export var lit_color := Color("#42C5F8"):
	set(v):
		lit_color = v
		queue_redraw()
@export var unlit_color := Color(165 / 255.0, 149 / 255.0, 216 / 255.0, 0.22):
	set(v):
		unlit_color = v
		queue_redraw()


## How many dots are lit for `v` (0–1) of `n`.
static func lit_of(v: float, n: int) -> int:
	return clampi(roundi(clampf(v, 0.0, 1.0) * n), 0, n)


func _get_minimum_size() -> Vector2:
	return Vector2((count - 1) * pitch + dot_size.x, dot_size.y)


func _draw() -> void:
	var lit := lit_of(value, count)
	var w := (count - 1) * pitch + dot_size.x
	var o := ((size - Vector2(w, dot_size.y)) * 0.5).floor()
	for i in count:
		draw_rect(Rect2(o + Vector2(i * pitch, 0), Vector2(dot_size)), lit_color if i < lit else unlit_color)
