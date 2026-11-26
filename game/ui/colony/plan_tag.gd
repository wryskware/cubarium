@tool
class_name PlanTag
extends PanelContainer
## **A tag pinned in the plan view** (round 5's `.tag`, design/ui/round5/index.html): a dark
## box with a 3 px bar at its left in its state's colour, its title in Gridlite chrome in that
## colour, and a line of small text with priority dots after it. States: `pend` amber (Wrysk's
## pending), `hi` white (highlighted), `bad` the red of blocked and refused, `ok` cyan (live),
## `unk` the labels' lavender. The scene is plan_tag.tscn; its box is `styles/plan_tag.tres`.

const COLORS := {
	"pend": Color("#FFB547"),
	"hi": Color.WHITE,
	"bad": Color("#FF4F6E"),
	"ok": Color("#42C5F8"),
	"unk": Color("#A595D8"),
}

@export_enum("pend", "hi", "bad", "ok", "unk") var state := "pend":
	set(v):
		state = v
		_sync()
@export var title := "Store":
	set(v):
		title = v
		_sync()
@export var line := "Planned":
	set(v):
		line = v
		_sync()
## Priority dots lit (0: no dots).
@export_range(0, 16, 1) var dots := 3:
	set(v):
		dots = v
		_sync()
@export_range(1, 16, 1) var levels := 5:
	set(v):
		levels = v
		_sync()


func _ready() -> void:
	# Each tag colours its own bar.
	var box := get_theme_stylebox("panel")
	if box is StyleBoxFlat:
		add_theme_stylebox_override("panel", box.duplicate())
	_sync()


func set_tag(p_state: String, p_title: String, p_line: String, p_dots := 0, p_levels := 5) -> void:
	state = p_state
	title = p_title
	line = p_line
	levels = p_levels
	dots = p_dots


func _sync() -> void:
	if not is_node_ready():
		return
	var c: Color = COLORS.get(state, COLORS["pend"])
	var box := get_theme_stylebox("panel")
	if box is StyleBoxFlat:
		(box as StyleBoxFlat).border_color = c
	var t := $List/Title as Label
	t.text = title
	t.add_theme_color_override("font_color", c)
	($List/Row/Text as Label).text = line
	($List/Row/Text as Label).visible = line != ""
	var d := $List/Row/Dots as NeonPriorityDots
	d.visible = dots > 0
	d.levels = maxi(levels, 1)
	d.index = maxi(dots, 1) - 1
	reset_size()
