@tool
class_name StyleBoxNeonBrackets
extends StyleBox
## The bracket frame (design/ui/design-language.md, "Bracket frames sit on an 82 % dark
## backing" and "Bracket frames sit outside the box"): a dark wash inside the box and four
## corner brackets drawn outside it, `gap` px clear of the box. Every bracket frame of the
## colony HUD and the plan view uses it; the map editor's floating pieces are to share it.
##
## Decided values: the frame is a 3 px line 18 px long in accent cyan on rgba(5,3,20,.82);
## the dim frame (the clock, the folded log line) is 14 px long in rgba(66,197,248,.55) on
## rgba(5,3,20,.80); both sit 6 px out. Neighbouring frames need about 30 px between them so
## their brackets don't touch. Each arm is measured from the bracket's outer corner.

## The wash under the box. Transparent draws none.
@export var fill_color := Color(5 / 255.0, 3 / 255.0, 20 / 255.0, 0.82):
	set(v):
		fill_color = v
		emit_changed()

@export_group("Brackets")
@export var bracket_color := Color("#42C5F8"):
	set(v):
		bracket_color = v
		emit_changed()
## The line's thickness in px.
@export_range(1, 16, 1, "suffix:px") var line_width := 3:
	set(v):
		line_width = v
		emit_changed()
## Each arm's length in px, from the outer corner.
@export_range(1, 200, 1, "suffix:px") var arm_length := 18:
	set(v):
		arm_length = v
		emit_changed()
## Clear space between the box and the brackets' inner edge, px (0 draws them on the box's
## own corners, inside it).
@export_range(-32, 64, 1, "suffix:px") var gap := 6:
	set(v):
		gap = v
		emit_changed()


func _draw(to_canvas_item: RID, rect: Rect2) -> void:
	var rs := RenderingServer
	if fill_color.a > 0.0:
		rs.canvas_item_add_rect(to_canvas_item, rect, fill_color)
	if bracket_color.a <= 0.0 or line_width <= 0 or arm_length <= 0:
		return
	var o := _outer(rect)
	var w := float(line_width)
	var a := minf(float(arm_length), minf(o.size.x, o.size.y) * 0.5)
	for corner in [o.position, Vector2(o.end.x, o.position.y), Vector2(o.position.x, o.end.y), o.end]:
		var right: bool = corner.x > o.position.x
		var down: bool = corner.y > o.position.y
		var x0: float = corner.x - (a if right else 0.0)
		var y0: float = corner.y - (w if down else 0.0)
		rs.canvas_item_add_rect(to_canvas_item, Rect2(x0, y0, a, w), bracket_color)
		x0 = corner.x - (w if right else 0.0)
		y0 = corner.y - (a if down else 0.0)
		rs.canvas_item_add_rect(to_canvas_item, Rect2(x0, y0, w, a), bracket_color)


## The rect the brackets' outer corners sit on.
func _outer(rect: Rect2) -> Rect2:
	return rect.grow(gap + line_width)


func _get_draw_rect(rect: Rect2) -> Rect2:
	return _outer(rect).merge(rect)
