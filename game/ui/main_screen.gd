extends Control
## The main screen: the title on the world (round 5 main screen C, Wrysk 2026-11-26: "yeah C
## looks good"; design/ui/design-language.md, "The main screen is the title on the world").
## The world undimmed behind a large title at the top left, the hub's start-up buttons
## (Continue, Load, New world, Map editor, Settings, Quit) in a dark box under it, and at the
## bottom right a card for the save Continue opens: its picture, name, day, colonists and when
## it was saved. With no save there is no card and Continue is disabled.
##
## SAVE-BACKDROP: behind it all, the picture of the save Continue opens (its backdrop, else its
## thumbnail, decoded off the app's thread: ui/save_picture.gd); the stand-in world picture
## with no save, or until the picture arrives.
##
## The pause menu (ui/pause_menu.gd) shows this in place of its hub while no world runs, and
## owns what each button does: `chosen` carries the item id ("resume" is Continue, "new" is
## New world, "map" is Map editor). The look is main_screen.tscn, laid out in the editor from
## ui/neon/: this script only fills it. Opened in the editor, or by itself, the scene's
## sample card stays until `show_save` is called.

signal chosen(item: String)

const SavePicture := preload("res://ui/save_picture.gd")

## The item ids, in the box's order, and each one's button under Items.
const ITEMS := [["resume", "Continue"], ["load", "Load"], ["new", "NewWorld"], ["map", "MapEditor"], ["settings", "Settings"], ["quit", "Quit"]]

var buttons := {}
## The slot the card shows ({} none): the saves list's entry (name, meta, thumb).
var save := {}
## The picture shown's file and revision (path, modified time, length): a card shown again on
## the same picture keeps its texture rather than decoding it again.
var _thumb_key := []
## The picture behind the screen: Continue's save's (SAVE-BACKDROP).
var backdrop: SavePicture

@onready var _items: Control = $Center/Page/Menu/Margin/Items
@onready var _card: Control = $Center/Page/Card
@onready var _picture: TextureRect = $Center/Page/Card/Margin/Stack/Thumb/Picture
@onready var _name: Label = $Center/Page/Card/Margin/Stack/Head/Name
@onready var _details: Label = $Center/Page/Card/Margin/Stack/Details
@onready var _world: TextureRect = $World


func _ready() -> void:
	backdrop = SavePicture.new(_world)
	for item in ITEMS:
		var b: BaseButton = _items.get_node(String(item[1]))
		b.pressed.connect(chosen.emit.bind(item[0]))
		buttons[item[0]] = b
	_update_button_focus()


## Fill the screen for `slot`, the saves list's entry Continue opens ({} for none): with none
## Continue is disabled and the card is hidden.
func show_save(slot: Dictionary) -> void:
	save = slot
	buttons["resume"].disabled = slot.is_empty()
	_update_button_focus()
	_card.visible = not slot.is_empty()
	backdrop.show_save(_folder_of(slot))
	if slot.is_empty():
		return
	_name.text = str(slot.get("name", ""))
	var thumb := str(slot.get("thumb", ""))
	var key := [thumb, FileAccess.get_modified_time(thumb), _length_of(thumb)] if thumb != "" else []
	if key != _thumb_key:
		_thumb_key = key
		_picture.texture = null
		if thumb != "":
			var img := Image.load_from_file(thumb)
			if img != null and not img.is_empty():
				_picture.texture = ImageTexture.create_from_image(img)
	var meta = slot.get("meta")
	_details.text = details(meta) if meta is Dictionary else "No details."


## The save's folder, from the saves list's picture paths ("" when it lists neither).
static func _folder_of(slot: Dictionary) -> String:
	for key in ["backdrop", "thumb"]:
		var path := str(slot.get(key, ""))
		if path != "":
			return path.get_base_dir()
	return ""


static func _length_of(path: String) -> int:
	var f := FileAccess.open(path, FileAccess.READ)
	return f.get_length() if f != null else -1


## "Day 11, 22:15 · 6 colonists · saved 22:40": the day and time of day, the colonists when
## there are any, and when it was saved (the time alone on the day it was saved, the date too
## before that).
static func details(meta: Dictionary, now_unix_s := -1) -> String:
	var parts := []
	var when := str(meta.get("time_of_day", ""))
	parts.append("Day %d%s" % [int(meta.get("day", 0)), (", " + when) if when != "" else ""])
	var colonists := colonist_count(meta)
	if colonists > 0:
		parts.append("%d colonist%s" % [colonists, "" if colonists == 1 else "s"])
	var saved_s := int(meta.get("saved_unix_s", 0))
	if saved_s > 0:
		parts.append("saved " + saved_at(saved_s, now_unix_s))
	return " · ".join(parts)


## The living colonists the save holds: its `colonist` lineage, 0 without one.
static func colonist_count(meta: Dictionary) -> int:
	for a in meta.get("animals", []):
		if a is Array and a.size() >= 2 and str(a[0]) == "colonist":
			return int(a[1])
	return 0


## The local time a save was written, "22:40" on the day it is read and "2026-10-09 06:12"
## (the Load page's form) before that.
static func saved_at(saved_unix_s: int, now_unix_s := -1) -> String:
	var bias := int(Time.get_time_zone_from_system().get("bias", 0)) * 60
	var now := now_unix_s if now_unix_s >= 0 else int(Time.get_unix_time_from_system())
	var at := Time.get_datetime_string_from_unix_time(saved_unix_s + bias, true)
	var today := Time.get_datetime_string_from_unix_time(now + bias, true)
	if at.left(10) == today.left(10):
		return at.substr(11, 5)
	return at.left(16)


func _update_button_focus() -> void:
	var enabled: Array[BaseButton] = []
	for item in ITEMS:
		var button: BaseButton = buttons[item[0]]
		var can_focus := button.visible and not button.disabled
		button.focus_mode = Control.FOCUS_ALL if can_focus else Control.FOCUS_NONE
		if can_focus:
			enabled.append(button)
	# Point the ends at themselves so directional focus stays in the menu.
	for i in enabled.size():
		var button := enabled[i]
		button.focus_neighbor_top = button.get_path_to(enabled[maxi(i - 1, 0)])
		button.focus_neighbor_bottom = button.get_path_to(enabled[mini(i + 1, enabled.size() - 1)])
		button.focus_neighbor_left = NodePath(".")
		button.focus_neighbor_right = NodePath(".")


func focus_first() -> void:
	for item in ITEMS:
		var b: BaseButton = buttons[item[0]]
		if b.is_visible_in_tree() and not b.disabled:
			b.grab_focus()
			return
