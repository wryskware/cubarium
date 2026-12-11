extends Control
## The moving 440 px scale. The labels are ordinary Gridlite labels so the same
## unlit field runs under compass points as under the other chrome.
const POINTS := ["N", "NE", "E", "SE", "S", "SW", "W", "NW"]
const PX_PER_DEG := 2.5
var heading := -360.0

func set_heading(degrees: float) -> void:
	if is_equal_approx(degrees, heading):
		return
	heading = degrees
	for i in POINTS.size():
		var label := get_child(i) as Label
		var offset := wrapf(i * 45.0 - heading, -180.0, 180.0) * PX_PER_DEG
		label.position = Vector2(roundf(size.x / 2 + offset - label.size.x / 2), -2)
		label.visible = absf(offset) <= size.x / 2
		label.modulate.a = _fade(offset) * (1.0 if absf(offset) <= 22.5 * PX_PER_DEG else 0.68)
	queue_redraw()

func _fade(offset: float) -> float:
	return clampf((size.x / 2 - absf(offset)) / (size.x * 0.22), 0, 1)

func _draw() -> void:
	for tick in range(ceili((heading - 88) / 15), floori((heading + 88) / 15) + 1):
		var offset := (tick * 15 - heading) * PX_PER_DEG
		var major := tick % 3 == 0
		var height := 12 if major else 7
		var alpha := _fade(offset) * (1.0 if major else 0.6)
		draw_rect(Rect2(roundf(220 + offset) - 1, 44 - height, 2, height), Color(Color.WHITE, alpha))
	draw_rect(Rect2(219, 22, 2, 22), Color.WHITE)
	draw_rect(Rect2(215, 22, 10, 2), Color.WHITE)
