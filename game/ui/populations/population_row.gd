@tool
extends NeonButton
## One row of the Populations tab's species list (population_row.tscn): the species' colour
## mark, its name, its count now, its change over the page's span and a small bar chart on its
## own scale. The look is the scene's; the page sets the values. A rise reads in `rise_color`
## (accent), a fall in `fall_color` (warm), as round 5's Populations D draws them.

const FieldGuide := preload("res://ui/field_guide/field_guide.gd")

@export var title := "Lanternjaw":
	set(v):
		title = v
		_sync()
@export var swatch := Color("#9168A1"):
	set(v):
		swatch = v
		_sync()
@export var count := "7":
	set(v):
		count = v
		_sync()
## The change over the span (hidden while `has_change` is off: no history yet).
@export var change := 3.0:
	set(v):
		change = v
		_sync()
@export var rise_color := Color("#42C5F8"):
	set(v):
		rise_color = v
		_sync()
@export var fall_color := Color("#FDA243"):
	set(v):
		fall_color = v
		_sync()

## The sim's name for the species (not shown).
var species := ""
## Whether the change is known (a series long enough to have a start).
var has_change := true


func _ready() -> void:
	super()
	_sync()


func _sync() -> void:
	if not is_node_ready():
		return
	$Content/Swatch.color = swatch
	$Content/Name.text = title
	$Content/Count.text = count
	var ch: Label = $Content/Change
	ch.visible = has_change
	ch.text = ("+" if change >= 0.0 else "-") + FieldGuide.format_count(absf(change))
	ch.add_theme_color_override("font_color", rise_color if change >= 0 else fall_color)


## The small chart: `values` on this species' own scale, as round 5 draws it (the lowest a
## seventh of the height, the highest the full height; -1 bars, before the world began, empty).
func set_series(values: PackedFloat32Array) -> void:
	var spark := $Content/Spark
	var lo := INF
	var hi := -INF
	for v in values:
		if v >= 0.0:
			lo = minf(lo, v)
			hi = maxf(hi, v)
	var h: float = spark.custom_minimum_size.y
	if hi < lo:
		spark.values = values
		return
	var span := maxf(hi - lo, 1.0)
	spark.px_per_unit = 0.86 * h / span
	spark.baseline = lo - 0.14 * h / spark.px_per_unit
	var shown := values.duplicate()
	for i in shown.size():
		if shown[i] < 0.0:
			shown[i] = spark.baseline
	spark.values = shown
