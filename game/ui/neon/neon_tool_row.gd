@tool
class_name NeonToolRow
extends NeonButton
## A tool button (design/ui/design-language.md, "A tool button is a list row with a
## keycap"): a list row holding the tool's 9 × 9 glyph, its name and its key in a keycap at
## the right. Selected (toggled on) is the decided selected-row look: the hot bar at the left
## and the dotted row, with the glyph and name in white. A locked tool is dimmed (the kit's
## 40 % disabled) and shows no keycap. The keycap stays full size wherever a tool is listed.
##
## The scene is tool_row.tscn (theme variation ListRow); set glyph, text and key here. Used
## by the colony HUD's tools, and meant for the plan view's buildings and plan pieces.

## A NeonGlyphs.TOOLS name ("brush", "plan", "build", "beacon", ...).
@export var glyph := "brush":
	set(v):
		glyph = v
		_sync()
@export var text := "Brush":
	set(v):
		text = v
		_sync()
## The key as it reads in the keycap ("B", "Tab", "1"); empty shows no keycap.
@export var key := "B":
	set(v):
		key = v
		_sync()
## Dimmed, no keycap, not pressable.
@export var locked := false:
	set(v):
		locked = v
		disabled = v
		_sync()

@export_group("Glyph colours")
@export var glyph_color := Color("#A595D8"):
	set(v):
		glyph_color = v
		_sync()
@export var glyph_selected_color := Color.WHITE:
	set(v):
		glyph_selected_color = v
		_sync()


func _ready() -> void:
	super()
	_sync()


func _apply_state() -> void:
	super()
	_sync()


func _sync() -> void:
	if not is_node_ready():
		return
	var g := get_node_or_null("Content/Glyph") as NeonPixels
	if g != null:
		g.pixels = NeonGlyphs.pixels(glyph)
		g.color = glyph_selected_color if is_pressed() and not disabled else glyph_color
	var n := get_node_or_null("Content/Name") as Label
	if n != null and n.text != text:
		n.text = text
	var k := get_node_or_null("Content/Keycap") as Label
	if k != null:
		k.text = " %s " % key
		k.visible = key != "" and not locked
