extends Control
## **The Colonists page** (MENU-TABS; Wrysk's pick of 2026-11-23, round 5's Colonists page
## option A, "the Colonists page is a table with a detail panel": design/ui/design-language.md).
## The tabbed page's fourth tab. Left, every colonist in a table (id, doing, order, carrying,
## hunger, rest, fear, status) that scrolls under a fixed header; right, the picked colonist's
## panel: its order, what it carries, its needs, its last latrine visit, its lines from the AI
## log and Follow, which closes the page and follows it in the world. The look is
## colonists_page.tscn (rows: colonist_page_row.tscn, log lines: colonist_log_line.tscn); this
## script fills it. Without a shell (the editor, a picture of the scene) it keeps the sample.
##
## Not built (proposals on the mockup): sorting by a column, temperament, Rename, Priorities,
## the scroll track. Not shown, for want of data: the order's progress (the colony reports work
## seconds done on a target, not a fraction of the order).
##
## Where each part comes from:
## - the table and the facts: `query("colony")` (the HUD's read), sent with `query_send` and
##   taken on a later frame, so nothing waits on the sim; one read in flight at a time;
## - the order: the designation the colonist holds (`by`); the status: the HUD's colonist mark
##   (ui/colony/colony_log.gd `colonist_entry`) in colonists_words.gd's short words;
## - the last visit's time of day: its tick against `query("clock")`;
## - the AI log lines: the colony HUD's own log (`shell.colony.entries`), the colonist's.

signal follow(id: int)

const RowScene := preload("res://ui/colonists/colonist_page_row.tscn")
const LineScene := preload("res://ui/colonists/colonist_log_line.tscn")
const PageWords := preload("res://ui/colonists/colonists_words.gd")
const Words := preload("res://ui/colony/colony_words.gd")
const Log := preload("res://ui/colony/colony_log.gd")
const Brush := preload("res://ui/colony/colony_brush.gd")
const REFRESH_S := 0.5
## The newest AI log lines the panel shows.
const LOG_LINES := 2
## Never picked yet: the first open picks the first colonist (as the field guide does).
const UNSET := -2

## The shell (main.gd); null in the editor or a bare picture, which keeps the sample page.
var shell: Node
## The picked colonist's id, -1 for none.
var selected := UNSET
## The last colony reply.
var reply := {}

var _rows := {}  # colonist id -> row
var _ticket := -1
## Opened with no row to focus (the roster still on its way): the focus the page found then,
## by instance id (0: none). The first rows take the focus unless it has moved since.
var _focus_wanted := false
var _focus_found := 0
var _refresh_left := 0.0

@onready var _count: Label = $Columns/Table/Stack/TitleMargin/Title/Count
@onready var _fade: Control = $Columns/Table/Stack/BodyFade
@onready var _scroll: ScrollContainer = $Columns/Table/Stack/BodyFade/BodyScroll
@onready var _list: VBoxContainer = $Columns/Table/Stack/BodyFade/BodyScroll/Pad/Rows
@onready var _detail: Control = $Columns/Detail/Stack
@onready var _name: Label = _detail.get_node("Name")
@onready var _doing: Label = _detail.get_node("Doing")
@onready var _facts: GridContainer = _detail.get_node("Facts")
@onready var _log_head: Control = _detail.get_node("LogHead")
@onready var _log_lines: VBoxContainer = _detail.get_node("LogLines")
@onready var _follow: BaseButton = _detail.get_node("Actions/Follow")


func _ready() -> void:
	_follow.pressed.connect(press_follow)
	get_viewport().gui_focus_changed.connect(_on_focus_changed)
	if shell == null:
		return
	visible = false
	for c in _list.get_children():
		_list.remove_child(c)
		c.queue_free()


func _session():
	return shell.session if shell != null else null


# --- Opening ------------------------------------------------------------------------------

## Show the page, its picked colonist's row focused.
func open() -> void:
	visible = true
	_refresh_left = 0.0
	_poll()
	if selected == UNSET and not _ids().is_empty():
		selected = _ids()[0]
	select(selected)
	focus_selected()
	var owner := get_viewport().gui_get_focus_owner()
	_focus_wanted = owner == null or not is_ancestor_of(owner)
	_focus_found = owner.get_instance_id() if owner != null else 0


## Show the page on colonist `id` (-1: none picked): the HUD's shortcut.
func open_on(id: int) -> void:
	selected = id
	open()


func close() -> void:
	visible = false
	_focus_wanted = false


## Focus the picked colonist's row, else the first row, else Follow.
func focus_selected() -> void:
	var r = _rows.get(selected)
	if r == null and _list.get_child_count() > 0:
		r = _list.get_child(0)
	if r != null and r.is_visible_in_tree():
		r.grab_focus()
	elif _follow.is_visible_in_tree() and not _follow.disabled:
		_follow.grab_focus()


func _process(delta: float) -> void:
	if not visible or shell == null:
		return
	_refresh_left -= delta
	if _refresh_left <= 0.0:
		_poll()
	elif _ticket >= 0:
		_take()


# --- The colony read ----------------------------------------------------------------------

func _poll() -> void:
	_refresh_left = REFRESH_S
	var s = _session()
	if s == null:
		return
	if _ticket < 0:
		_ticket = s.query_send("colony", null)
	_take()


func _take() -> void:
	var s = _session()
	if _ticket < 0 or s == null:
		return
	var t := Brush.take(s, _ticket)
	if t["state"] == "pending":
		return
	_ticket = -1
	if t["state"] == "ready":
		apply(t["reply"])


## A colony reply: the table and the panel move to it.
func apply(r) -> void:
	if not (r is Dictionary) or r.has("error"):
		return
	reply = r
	# The pick first, so the rows show it as they are filled.
	var ids := _ids()
	if selected >= 0 and not ids.has(selected):
		selected = -1
	elif selected == UNSET and not ids.is_empty():
		selected = ids[0]
	var orders := _orders()
	var seen := {}
	var order := 0
	for c in reply.get("colonists", []):
		var id := int(c.get("id", -1))
		seen[id] = true
		var row: BaseButton = _rows.get(id)
		if row == null:
			row = RowScene.instantiate()
			row.name = "Colonist_%d" % id
			row.pressed.connect(select.bind(id))
			_rows[id] = row
			_list.add_child(row)
		_list.move_child(row, order)
		order += 1
		row.fill(c, orders)
		row.set_pressed_no_signal(id == selected)
	for id in _rows.keys():
		if not seen.has(id):
			_list.remove_child(_rows[id])
			_rows[id].queue_free()
			_rows.erase(id)
	_count.text = PageWords.colonist_count(_rows.size())
	_fill_detail()
	if _focus_wanted and visible and not _rows.is_empty():
		_focus_wanted = false
		var owner := get_viewport().gui_get_focus_owner()
		var moved := owner != null and owner.get_instance_id() != _focus_found and owner.is_visible_in_tree()
		if not moved:
			focus_selected()


func _ids() -> Array:
	var out := []
	for c in reply.get("colonists", []):
		out.append(int(c.get("id", -1)))
	return out


func _orders() -> Dictionary:
	var out := {}
	for d in reply.get("designations", []):
		if d is Dictionary:
			out[int(d.get("id", -1))] = d
	return out


func colonist(id: int) -> Dictionary:
	for c in reply.get("colonists", []):
		if int(c.get("id", -1)) == id:
			return c
	return {}


# --- The panel ----------------------------------------------------------------------------

## Pick colonist `id` (-1: none): its row selected, the panel on it.
func select(id: int) -> void:
	selected = id
	for rid in _rows:
		_rows[rid].set_pressed_no_signal(rid == id)
		_rows[rid].queue_redraw()
	_fill_detail()


func _fill_detail() -> void:
	if shell == null:
		return
	var c := colonist(selected)
	var on := not c.is_empty()
	for n in [_name, _facts, _log_head, _log_lines, _follow]:
		n.visible = on
	_follow.disabled = not on
	if not on:
		_doing.text = PageWords.PAGE["none"]
		return
	_name.title = Words.who(selected).capitalize()
	_doing.text = preload("res://ui/colonists/colonist_page_row.gd").doing(c)
	var o: Dictionary = preload("res://ui/colonists/colonist_page_row.gd").order_of(selected, _orders())
	_fact("Order", PageWords.order(str(o["kind"]), int(o["id"]), true) if not o.is_empty() else "")
	_fact("Carrying", PageWords.carry(c.get("carry")))
	var needs := _facts.get_node("NeedsCell/Needs")
	for need in ["hunger", "rest", "fear"]:
		needs.get_node(need.capitalize()).set("value", clampf(float(c.get(need, 0.0)), 0.0, 1.0))
	_fact("LastWent", relief_text(c.get("relieved"), _clock()))
	_fill_log()


## A fact row: shown with `value`, hidden without one.
func _fact(row: String, value: String) -> void:
	_facts.get_node(row + "LabelCell").visible = value != ""
	_facts.get_node(row + "Cell").visible = value != ""
	_facts.get_node(row + "Cell/Value").text = value


func _clock() -> Dictionary:
	var s = _session()
	var c = s.query("clock", null) if s != null else null
	return c if c is Dictionary else {}


## The last visit `r` (`{how, tick}`) as "latrine · 05:51", from `clock` (the snapshot's): its
## time of day, and its day when that was not today. "" with no visit or no clock.
static func relief_text(r, clock: Dictionary) -> String:
	if not (r is Dictionary) or clock.is_empty():
		return ""
	var tick := float(clock.get("tick", 0))
	var per_tick := float(clock.get("sim_elapsed_s", 0.0)) / tick if tick > 0.0 else 0.05
	var day_s := float(clock.get("day_length_s", 86400.0))
	if day_s <= 0.0:
		day_s = 86400.0
	var hours_ago := (tick - float(r.get("tick", 0))) * per_tick / day_s * 24.0
	# To the nearest minute of the 24 h dial.
	var minute := roundi((float(clock.get("hour", 0.0)) - hours_ago) * 60.0)
	var day := int(clock.get("day", 1)) + int(floorf(minute / 1440.0))
	minute = posmod(minute, 1440)
	var time := "%02d:%02d" % [minute / 60, minute % 60]
	var how: String = PageWords.RELIEF_HOW.get(str(r.get("how", "")), str(r.get("how", "")))
	if day == int(clock.get("day", 1)):
		return PageWords.RELIEF.format({"how": how, "time": time})
	return PageWords.RELIEF_DAY.format({"how": how, "day": day, "time": time})


## The colony HUD's log lines about the picked colonist, the newest last.
func log_entries(id: int) -> Array:
	var hud = shell.get("colony") if shell != null else null
	var all = hud.get("entries") if hud != null else null
	var out := []
	if all is Array:
		for e in all:
			if e is Dictionary and int(e.get("colonist", -1)) == id:
				out.append(e)
	return out.slice(maxi(out.size() - LOG_LINES, 0))


func _fill_log() -> void:
	for l in _log_lines.get_children():
		_log_lines.remove_child(l)
		l.queue_free()
	var lines := log_entries(selected)
	_log_head.visible = not lines.is_empty()
	for i in lines.size():
		var e: Dictionary = lines[i]
		var l := LineScene.instantiate()
		l.get_node("Row/Time").text = str(e.get("time", ""))
		l.get_node("Row/Time").visible = str(e.get("time", "")) != ""
		var text: Label = l.get_node("Row/Text")
		text.text = Words.line(e)
		if i == lines.size() - 1:
			text.theme_type_variation = &"SmallTextInk"
		_log_lines.add_child(l)


## Follow (A on the panel): close the page and follow the picked colonist in the world.
func press_follow() -> void:
	if _follow.disabled or colonist(selected).is_empty():
		return
	follow.emit(selected)


# --- Focus --------------------------------------------------------------------------------

func _on_focus_changed(c: Control) -> void:
	if c == null or not visible or not _list.is_ancestor_of(c):
		return
	# Keep the focused row clear of the fades, its focus glow included.
	var margin := float(maxi(_fade.fade, _fade.fade_top))
	var content: Control = _list.get_parent()
	var top := c.get_global_rect().position.y - content.get_global_rect().position.y
	var bottom := top + c.size.y
	var v := float(_scroll.scroll_vertical)
	var h := _scroll.size.y
	if top - margin < v:
		v = top - margin
	elif bottom + margin > v + h:
		v = bottom + margin - h
	_scroll.scroll_vertical = int(clampf(v, 0.0, maxf(content.size.y - h, 0.0)))
