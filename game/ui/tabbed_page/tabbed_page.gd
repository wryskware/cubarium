extends Control
## **The tabbed page** (design/handoffs/neon-menu-tabs-2026-10-09.md, the hybrid): Field
## guide / Populations / Colonists / Settings in one neon frame. The look is tabbed_page.tscn,
## laid out in the editor: the tab strip and the clock on top, the main panel, the key hints.
## Each tab's content is its own scene instanced into the panel (ui/field_guide/field_guide.tscn,
## ui/populations/populations_page.tscn, ui/colonists/colonists_page.tscn, ui/settings.tscn).
## Field guide and Populations need a world; Colonists needs a colony (the shell's colony mode,
## MENU-TABS: design/ui/design-language.md, "The Colonists page is a table with a detail panel").
##
## The shell (main.gd) opens it on a tab (the pause menu's Field guide and Settings, or G /
## the pad's Y for the field guide) and closes it with back or Esc. LB / RB (Q / E) step
## between the enabled tabs (the shell's input), and a click or A on a tab shows it. Only
## the shown tab's content is visible, and only while the page is open. The page never
## pauses or resumes the world itself; the clock's Paused shows the session's real state.
## Without a shell (the editor, or a picture of the scene) it keeps the sample page.

## Tab ids in strip order.
const TABS := ["guide", "populations", "colonists", "settings"]
const REFRESH_S := 1.0

## The shell (main.gd); null in the editor or a picture, which keeps the sample page.
var shell: Node
## The tab shown (one of TABS).
var tab := "guide"

var _refresh_left := 0.0

@onready var _world_picture: Control = $World
@onready var _clock: Control = $Center/Page/Top/Clock
@onready var _strip: Control = $Center/Page/Top/Tabs/TabStrip
@onready var _hints: Control = $Center/Page/Hints
@onready var guide: Control = $Center/Page/Body/FieldGuide
@onready var populations: Control = $Center/Page/Body/Populations
@onready var colonists: Control = $Center/Page/Body/Colonists
@onready var settings: Control = $Center/Page/Body/Settings
@onready var buttons := {
	"guide": _strip.get_node("FieldguideTab"),
	"populations": _strip.get_node("PopulationsTab"),
	"colonists": _strip.get_node("ColonistsTab"),
	"settings": _strip.get_node("SettingsTab"),
}
## Each tab's content (Settings opens with the motion in force, the others by themselves).
@onready var contents := {"guide": guide, "populations": populations, "colonists": colonists, "settings": settings}


## The contents learn the shell before their own _ready runs (children are ready first).
func _enter_tree() -> void:
	if shell != null:
		$Center/Page/Body/FieldGuide.shell = shell
		$Center/Page/Body/Populations.shell = shell
		$Center/Page/Body/Colonists.shell = shell
		$Center/Page/Body/Settings.shell = shell


func _ready() -> void:
	for id in TABS:
		buttons[id].pressed.connect(_on_tab_pressed.bind(id))
	if shell == null:
		return
	visible = false
	# The live world shows through the scrim; the picture is the editor's stand-in.
	_world_picture.visible = false


## Show the page on tab `id`. Without a world the Field guide and Populations tabs are off,
## without a colony the Colonists tab, and a request for an off tab shows Settings.
func open(id: String, has_world: bool) -> void:
	buttons["guide"].disabled = not has_world
	buttons["populations"].disabled = not has_world
	buttons["colonists"].disabled = not (has_world and has_colony())
	visible = true
	_refresh()
	show_tab(id)


## Whether the running world has a colony (the shell's colony mode); with no shell, yes (the
## editor's sample page shows every tab).
func has_colony() -> bool:
	if shell == null:
		return true
	return shell.has_method("colony_mode") and shell.colony_mode()


func close() -> void:
	visible = false
	for id in contents:
		_close_content(id)


func _close_content(id: String) -> void:
	var c: Control = contents[id]
	if c.has_method("close"):
		c.close()
	else:
		c.visible = false


## Whether tab `id` can be shown now.
func enabled(id: String) -> bool:
	return buttons.has(id) and not buttons[id].disabled


## Show tab `id`'s content (and only it), its first control focused.
func show_tab(id: String) -> void:
	if not enabled(id):
		id = "settings" if id != "settings" else tab
		if not enabled(id):
			return
	tab = id
	# set_pressed_no_signal doesn't release the group's other buttons.
	for other in buttons:
		buttons[other].set_pressed_no_signal(other == id)
		buttons[other].queue_redraw()
	_hints.get_node("SelectHint").visible = id != "settings"
	_hints.get_node("ChangeHint").visible = id == "settings"
	for other in contents:
		if other != id:
			_close_content(other)
	if id == "settings":
		var m: Dictionary = shell.current_motion() if shell != null else {"movement": settings.movement, "subpixel": settings.subpixel}
		settings.open(m["movement"], m["subpixel"])
	else:
		contents[id].open()


## LB / RB: the next enabled tab to the left (-1) or right (+1); none past either end.
func step(dir: int) -> void:
	var i := TABS.find(tab) + dir
	while i >= 0 and i < TABS.size():
		if enabled(TABS[i]):
			show_tab(TABS[i])
			return
		i += dir


func _on_tab_pressed(id: String) -> void:
	if id != tab or not contents[id].visible:
		show_tab(id)


func _process(delta: float) -> void:
	if not visible or shell == null:
		return
	# Paused follows the session every frame (it lags a pause or resume by a frame or so).
	_clock.get_node("Paused").visible = shell.session.status().get("paused", false)
	_refresh_left -= delta
	if _refresh_left <= 0.0:
		_refresh()


## The clock: day and time from `query("clock")` (hidden with no world), Paused from
## `session.status()`.
func _refresh() -> void:
	_refresh_left = REFRESH_S
	var s = shell.session if shell != null else null
	if s == null:
		return
	# A colony founded or lost while the page is open turns its tab on or off (a shown tab
	# stays until left).
	buttons["colonists"].disabled = not (shell.has_world() and has_colony())
	_clock.get_node("Paused").visible = s.status().get("paused", false)
	# No world (the Settings tab before the first one): no day or time.
	var clock = s.query("clock", null) if shell.has_world() else null
	_clock.get_node("DayLabel").visible = clock is Dictionary
	_clock.get_node("Day").visible = clock is Dictionary
	_clock.get_node("Time").visible = clock is Dictionary
	if clock is Dictionary:
		_clock.get_node("Day").text = str(int(clock.get("day", 0)))
		var hour: float = clock.get("hour", 0.0)
		_clock.get_node("Time").text = "%02d:%02d" % [int(hour) % 24, int(fmod(hour, 1.0) * 60.0)]
