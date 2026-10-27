class_name ColonyHud
extends Control
## **The colony HUD** (ORDERS-UI-SHELL, the Godot half of the orders brief of 2026-10-22): the
## brush and its ring, each order's mark with its line on hover and its card (kind, targets,
## priority dots, cancel), drones en route, the AI log, the colonist bar and a dev menu.
## Every visual is interim, made from the neon kit as it is (colony_look.gd names them);
## bindings are colony_bindings.gd's, words colony_words.gd's.
##
## Wiring (main.gd): `setup(session, view)` with the WorldView (or a test's fake: it needs
## `free_pick()`, `world_screen(Vector3 voxels) -> Vector2`, `animal_screen(id)`,
## `set_focus(Vector3 voxels)`, `follow(id)`, `free_focus()`), then `set_active(on)`. The
## WorldView routes pointer and key input here first (`tool_input`, `tool_key`); Esc goes
## through `escape()`. Positions it hands over are its own (viewport) pixels.
##
## Polling: `query("colony")` every REFRESH_S on main.gd's refresh pattern (inspect panel,
## `_on_show_in_world`): a timer in `_process`, one query per tick of it, nothing waits.
##
## Nothing waits on the sim (HUD-NONBLOCK): the colony read and every edit go out with the
## session's `query_send` / `edit_send` and their replies are taken on later frames
## (`take_reply`). The HUD shows its last colony reply until the next one lands, and sends a
## new read only when the last has been answered. A refusal hint shows only for a reply that
## says refused (`ok: false`); while a stroke's reply is pending its footprint stays drawn as
## the AI's pending intent (the stroke's own amber), and nothing else shows. A reply that
## never comes is told in the AI log ("lost_*" lines), never as a refusal.

signal follow_requested(id: int)

const Bindings := preload("res://ui/colony/colony_bindings.gd")
const Words := preload("res://ui/colony/colony_words.gd")
const Look := preload("res://ui/colony/colony_look.gd")
const Log := preload("res://ui/colony/colony_log.gd")
const Brush := preload("res://ui/colony/colony_brush.gd")
const Dev := preload("res://ui/colony/colony_dev.gd")
const Kit := preload("res://ui/colony/colony_kit.gd")
const THEME := preload("res://ui/neon/neon_theme.tres")

const REFRESH_S := 0.5
const TICK_HZ := 20.0
const LOG_MAX := 40
const LOG_ROWS := 7
const LOG_WIDTH := 660
const HINT_S := 2.5
## A colonist's mark sits this far (px) above its body's screen point.
const COLONIST_MARK_LIFT := 26.0
## The colonist bar's interim fit: its top and right margins, its clearance from the tools
## column, the gap between chips, and how many rows show before it scrolls.
const BAR_TOP := 40.0
const BAR_MARGIN := 40.0
const BAR_CLEAR := 24.0
const BAR_SEPARATION := 12
const BAR_ROWS := 3

var session = null
var view = null
var active := false
var brush := Brush.new()
## The latest and previous `query("colony")` replies ({} before the first).
var reply := {}
var orders_knobs := {"levels": 5, "normal": 3}
var voxel_m := 0.125
var ring_width := 512
## The world's depth and whether z wraps (a torus world, the summary's `topology`; WRAP-APP).
var world_depth := 512
var wrap_z := false
var entries: Array = []
## Orders this HUD cancelled (so the log says called off, not done).
var cancelled := {}
## The pointer, HUD pixels; (−1, −1) when it is not over the world.
var pointer := Vector2(-1, -1)
## The mark under the pointer: {"designation": id} or {"colonist": id}, or {}.
var hovered := {}
## The order whose card is pinned open (−1: the card follows the hover).
var pinned := -1
## Dev: the box tool's kind ("" off) and its press cell.
var dev_box := ""
var dev_box_from = null
var dev_box_face := [0, 1, 0]

var _since := REFRESH_S
var _status := {}
var _status_wall := 0.0
var _right_at := Vector2.ZERO
var _right_moved := false
var _hint_left := 0.0
var _log_scroll_frames := 0

var overlay: Control
var marks: Control
var ring: Control
var brush_button: BaseButton
## STATIONS-A: place a hunter's rack blueprint (one click on the ground's top).
var rack_button: BaseButton
## LATRINE: place a latrine blueprint, as the rack's (one click on the ground's top).
var latrine_button: BaseButton
var radius_label: Label
## The colonist bar: chips in a wrapping row inside a scroll (see `_layout_bar`).
var bar: HFlowContainer
var bar_scroll: ScrollContainer
var tools: VBoxContainer
var log_box: PanelContainer
var log_scroll: ScrollContainer
var log_rows: VBoxContainer
var card: PanelContainer
var card_title: Label
var card_count: Label
var card_state: Label
var card_dots: Control
var card_cancel: BaseButton
var card_id := -1
var tip: PanelContainer
var tip_label: Label
var hint_box: PanelContainer
var hint_label: Label
var dev_menu: PanelContainer
var dev_instant: BaseButton
var _glyphs := {}  # "d<id>" or "c<id>" -> Label
var _chips := {}   # colonist id -> chip
var _ring_chips: Array = []
## The colony read in flight (−1 none), and edits in flight: ticket -> {"on_ok", "on_refused"}.
var _colony_ticket := -1
var _colony_read := 0
var _edits := {}
## ORDERS-UI-LIVE-5: one log line per edit. Order id -> its edit (the first of a landed
## stroke's `ids`), and what the log said for each edit (`Log.group`).
var _edit_of := {}
var _said := {}
## The last read sent when each edit's reply landed; only a later read can forget it.
var _edit_read := {}
## Unknown mark lines wait for the stroke tickets out when they were first seen.
var _held_log: Array = []


func _ready() -> void:
	theme = THEME
	mouse_filter = Control.MOUSE_FILTER_IGNORE
	set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	_build()
	visible = active


# --- the contract ---------------------------------------------------------------------------

func setup(p_session, p_view) -> void:
	session = p_session
	view = p_view
	brush.session = p_session
	brush.picker = p_view


func set_active(on: bool) -> void:
	if on == active:
		return
	active = on
	visible = on
	if not on:
		brush.disarm()
		dev_box = ""
		pinned = -1
	else:
		_read_world()
		_since = REFRESH_S
	_sync_controls()


## A new world (load or founding): forget the old one's orders and log.
func reset() -> void:
	reply = {}
	entries = []
	cancelled = {}
	pinned = -1
	brush.forget()
	_edit_of = {}
	_said = {}
	_edit_read = {}
	_held_log = []
	# Answers still to come belong to the old world; the session forgets them in time.
	_colony_ticket = -1
	_colony_read = 0
	_edits = {}
	for k in _glyphs.keys():
		_glyphs[k].queue_free()
	_glyphs = {}
	for k in _chips.keys():
		_chips[k].queue_free()
	_chips = {}
	for c in log_rows.get_children():
		c.queue_free()
	if active:
		_read_world()


## Esc: close the ring, else disarm the brush or the dev box, else unpin the card. True when it
## did one of those (the shell's Esc stops there).
func escape() -> bool:
	if not active:
		return false
	if brush.state == Brush.State.RING:
		brush.cancel()
		_sync_controls()
		return true
	if brush.armed or dev_box != "":
		brush.disarm()
		dev_box = ""
		_sync_controls()
		return true
	if pinned >= 0:
		pinned = -1
		return true
	return false


## Pointer input from the WorldView, positions in its pixels. True when the HUD used it (the
## view then does nothing with it).
func tool_input(event: InputEvent) -> bool:
	if not active or not is_visible_in_tree():
		return false
	if event is InputEventMouseMotion:
		pointer = _to_local(event.position)
		if event.button_mask & MOUSE_BUTTON_MASK_RIGHT and pointer.distance_to(_right_at) > Bindings.CLICK_SLOP_PX:
			_right_moved = true
		if brush.state != Brush.State.IDLE:
			brush.motion(pointer)
			_sync_ring()
			return true
		return dev_box != "" and dev_box_from != null
	if not (event is InputEventMouseButton):
		return false
	var at := _to_local(event.position)
	pointer = at
	if event.button_index in [MOUSE_BUTTON_WHEEL_UP, MOUSE_BUTTON_WHEEL_DOWN]:
		if event.pressed and brush.armed and event.shift_pressed:
			brush.resize(1 if event.button_index == MOUSE_BUTTON_WHEEL_UP else -1)
			_sync_controls()
			return true
		return false
	if event.button_index == Bindings.MOUSE["disarm_click"]:
		if event.pressed:
			_right_at = at
			_right_moved = false
		elif brush.armed and not _right_moved:
			brush.disarm()
			_sync_controls()
		# The view keeps its orbit state either way.
		return false
	if event.button_index != Bindings.MOUSE["paint"]:
		return false
	if dev_box != "":
		_dev_box_input(event)
		return true
	if brush.armed:
		if event.pressed:
			brush.press(at)
			_after_brush(at)
		else:
			var sent := brush.release(at)
			_after_release(sent, at)
		_sync_ring()
		return true
	if event.pressed and hovered.has("designation"):
		pinned = int(hovered["designation"])
		return true
	if event.pressed and pinned >= 0:
		pinned = -1
	return false


## Keys from the WorldView (before its own). True when the HUD used it.
func tool_key(event: InputEventKey) -> bool:
	if not active or not event.pressed or event.echo:
		return false
	if Bindings.is_key("arm", event):
		_toggle_brush()
		return true
	if Bindings.is_key("size_down", event) or Bindings.is_key("size_up", event):
		brush.resize(-1 if Bindings.is_key("size_down", event) else 1)
		_sync_controls()
		return true
	if Bindings.is_key("dots_up", event) or Bindings.is_key("dots_down", event):
		var id := _dots_target()
		if id >= 0:
			_bump_priority(id, 1 if Bindings.is_key("dots_up", event) else -1)
			return true
		return false
	if Bindings.is_key("dev_menu", event):
		dev_menu.visible = not dev_menu.visible
		if not dev_menu.visible:
			dev_box = ""
		return true
	return false


## Ask for the colony now, unless a read is already out, and use whatever has landed (the
## timer's work; tests and pictures call it directly). Never waits.
func refresh() -> void:
	if session == null:
		return
	if _colony_ticket < 0:
		_colony_read += 1
		_colony_ticket = session.query_send("colony", null)
	_take_colony()


## The colony read's reply, if it has landed: the log, marks and bar move to it.
func _take_colony() -> void:
	if _colony_ticket < 0 or session == null:
		return
	var t := Brush.take(session, _colony_ticket)
	if t["state"] == "pending":
		return
	_colony_ticket = -1
	if t["state"] != "ready":
		return  # lost: the next tick asks again (a poll, so the log says nothing)
	_apply_colony(t["reply"])


func _apply_colony(r) -> void:
	if not (r is Dictionary) or r.has("error"):
		return
	var s = session.status()
	_status = s if s is Dictionary else {}
	_status_wall = Time.get_ticks_msec() / 1000.0
	if r.get("orders") is Dictionary:
		orders_knobs = r["orders"]
	_log_entries(Log.diff(reply, r, cancelled), r)
	_forget_edits(r)
	reply = r
	_sync_marks()
	_sync_bar()


## A landed stroke's reply: its orders are one edit for the log (`Log.group`).
func _note_edit(r) -> void:
	if not (r is Dictionary) or not (r.get("ids") is Array) or r["ids"].is_empty():
		return
	var ids: Array = r["ids"]
	for id in ids:
		_edit_of[int(id)] = int(ids[0])
	_edit_read[int(ids[0])] = _colony_read


## Hold unknown mark lines until their possible stroke replies settle (including lost
## replies). Newer strokes cannot extend that wait. Other order events pass through.
func _log_entries(new_entries: Array, curr: Dictionary) -> void:
	var pending := {}
	for f in brush.in_flight:
		pending[int(f["ticket"])] = true
	for e in new_entries:
		var unknown: bool = e["key"] in Log.EDIT_KEYS and not _edit_of.has(int(e["designation"]))
		_held_log.append({"entry": e, "tickets": pending.keys() if unknown else []})
	var ready := []
	var keep := []
	for h in _held_log:
		var e: Dictionary = h["entry"]
		if not _edit_of.has(int(e["designation"])) and h["tickets"].any(func(t): return pending.has(t)):
			keep.append(h)
		else:
			ready.append(e)
	_held_log = keep
	for e in Log.group(ready, _edit_of, curr, _said):
		_add_entry(e)
		if e["key"] in ["cancelled", "done"]:
			cancelled.erase(e["designation"])


## Keep the whole edit while any order lives. A read sent before its reply landed cannot
## retire it: that snapshot may simply predate the stroke.
func _forget_edits(r: Dictionary) -> void:
	var live := {}
	for d in r.get("designations", []):
		if d is Dictionary:
			live[int(d.get("id", -1))] = true
	var edits := {}
	for id in _edit_of.keys():
		if live.has(id):
			edits[_edit_of[id]] = true
	for id in _edit_of.keys():
		var edit: int = _edit_of[id]
		if not edits.has(edit) and _colony_read > int(_edit_read.get(edit, _colony_read)):
			_edit_of.erase(id)
	for edit in _edit_read.keys():
		if not edits.has(edit) and _colony_read > int(_edit_read[edit]):
			_edit_read.erase(edit)
	for k in _said.keys():
		if not _edit_read.has(k[0]):
			_said.erase(k)


# --- frames --------------------------------------------------------------------------------

func _process(delta: float) -> void:
	if not active:
		return
	_since += delta
	if brush.state in [Brush.State.PAINTING, Brush.State.ASKING]:
		brush.sample()
	# The brush's replies before the colony read: a landed stroke's edit is known before the
	# read that shows its orders (ORDERS-UI-LIVE-5, one log line per edit).
	brush.poll()
	_brush_outcomes()
	if _since >= REFRESH_S:
		_since = 0.0
		refresh()
	else:
		_take_colony()
	_poll_edits()
	_place_marks()
	_update_hover()
	_place_card()
	if _log_scroll_frames > 0:
		_log_scroll_frames -= 1
		log_scroll.scroll_vertical = int(log_scroll.get_v_scroll_bar().max_value)
	_layout_bar()
	if _hint_left > 0.0:
		_hint_left -= delta
		hint_box.visible = _hint_left > 0.0
	overlay.queue_redraw()


func _draw_overlay() -> void:
	# The stroke so far, and strokes sent whose replies have not landed: the AI's faint
	# intent, amber as pending.
	for f in brush.in_flight:
		_draw_footprint(f["cells"], int(f["radius"]))
	if brush.state in [Brush.State.PAINTING, Brush.State.ASKING]:
		_draw_footprint(brush.cells, brush.radius)
	elif brush.armed and pointer.x >= 0.0 and brush.state == Brush.State.IDLE:
		var pick: Dictionary = view.free_pick() if view != null else {}
		if pick.get("cell") != null:
			var cell: Vector3i = pick["cell"]
			var centre := Vector3(cell.x + 0.5, cell.y + 1.0, cell.z + 0.5)
			var p := _world_local(centre)
			if p.x >= 0.0:
				var c := Look.AMBER
				c.a = Look.CURSOR_ALPHA
				overlay.draw_arc(p, _radius_px(centre, brush.radius), 0.0, TAU, 32, c, Look.FOOTPRINT_WIDTH, true)
	# Drones en route: straight from their origin to the order's place.
	for d in reply.get("designations", []):
		var nd = d.get("not_delivered")
		if not (nd is Dictionary) or str(nd.get("reason", "")) != "en_route":
			continue
		if not (nd.get("from") is Array) or not (d.get("at") is Array):
			continue
		var a := _metres_local(nd["from"])
		var b := _metres_local(d["at"])
		if a.x < 0.0 or b.x < 0.0:
			continue
		var path := Look.AMBER
		path.a = Look.DRONE_PATH_ALPHA
		overlay.draw_line(a, b, path, 1.0, true)
		overlay.draw_circle(a.lerp(b, drone_progress(nd)), Look.DRONE_DOT_PX, Look.AMBER)


func _draw_footprint(cells: Array, radius: int) -> void:
	var c := Look.AMBER
	c.a = Look.FOOTPRINT_ALPHA
	for cell in cells:
		var centre := Vector3(cell[0] + 0.5, cell[1] + 1.0, cell[2] + 0.5)
		var p := _world_local(centre)
		if p.x < 0.0:
			continue
		overlay.draw_arc(p, _radius_px(centre, radius), 0.0, TAU, 32, c, Look.FOOTPRINT_WIDTH, true)


## How far along its flight a drone is, 0 to 1, now.
func drone_progress(nd: Dictionary) -> float:
	var launched := float(nd.get("launched_tick", 0) if nd.get("launched_tick") != null else 0)
	var eta := float(nd.get("eta_tick", 0) if nd.get("eta_tick") != null else 0)
	var total_s := (eta - launched) / TICK_HZ
	if total_s <= 0.0:
		return 1.0
	var left_s := float(nd.get("eta_s", 0.0) if nd.get("eta_s") != null else 0.0)
	if not bool(_status.get("paused", false)):
		left_s -= (Time.get_ticks_msec() / 1000.0 - _status_wall) * float(_status.get("speed", 1.0))
	return clampf(1.0 - left_s / total_s, 0.0, 1.0)


# --- building ------------------------------------------------------------------------------

func _build() -> void:
	overlay = Control.new()
	overlay.name = "Overlay"
	overlay.mouse_filter = Control.MOUSE_FILTER_IGNORE
	overlay.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	overlay.draw.connect(_draw_overlay)
	add_child(overlay)

	marks = Control.new()
	marks.name = "Marks"
	marks.mouse_filter = Control.MOUSE_FILTER_IGNORE
	marks.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	add_child(marks)

	ring = Control.new()
	ring.name = "Ring"
	ring.mouse_filter = Control.MOUSE_FILTER_IGNORE
	ring.visible = false
	add_child(ring)

	# Top left: the brush button and its size.
	tools = VBoxContainer.new()
	tools.name = "Tools"
	tools.position = Vector2(40, 40)
	tools.mouse_filter = Control.MOUSE_FILTER_IGNORE
	tools.add_theme_constant_override("separation", 8)
	add_child(tools)
	brush_button = Kit.button(&"SecondaryButton", Words.HUD["brush"], true)
	brush_button.name = "BrushButton"
	brush_button.focus_mode = Control.FOCUS_NONE
	brush_button.toggled.connect(func(on: bool):
		if on != brush.armed:
			_toggle_brush())
	tools.add_child(brush_button)
	rack_button = Kit.button(&"SecondaryButton", Words.HUD["rack"], true)
	rack_button.name = "RackButton"
	rack_button.focus_mode = Control.FOCUS_NONE
	rack_button.toggled.connect(func(on: bool):
		if on != (dev_box == "rack"):
			_set_dev_box("rack" if on else ""))
	tools.add_child(rack_button)
	latrine_button = Kit.button(&"SecondaryButton", Words.HUD["latrine"], true)
	latrine_button.name = "LatrineButton"
	latrine_button.focus_mode = Control.FOCUS_NONE
	latrine_button.toggled.connect(func(on: bool):
		if on != (dev_box == "latrine"):
			_set_dev_box("latrine" if on else ""))
	tools.add_child(latrine_button)
	radius_label = Kit.label("", &"SmallText")
	radius_label.name = "Radius"
	tools.add_child(radius_label)

	# Dev menu, under the tools (F4).
	dev_menu = Kit.box(&"InnerBox", Vector4i(14, 10, 14, 12))
	dev_menu.name = "DevMenu"
	dev_menu.visible = false
	tools.add_child(dev_menu)
	var dev_list := VBoxContainer.new()
	dev_list.add_theme_constant_override("separation", 6)
	dev_menu.get_node("Margin").add_child(dev_list)
	dev_list.add_child(Kit.label(Words.HUD["dev_title"], &"SmallText"))
	for k in ["dig", "dump", "blueprint"]:
		var b := Kit.button(&"Chip", Words.HUD["dev_box"].format({"kind": k}), true)
		b.name = "Box_" + k
		b.focus_mode = Control.FOCUS_NONE
		b.toggled.connect(func(on: bool):
			_set_dev_box(k if on else ""))
		dev_list.add_child(b)
	var spawn := Kit.button(&"Chip", Words.HUD["dev_spawn"])
	spawn.name = "Spawn"
	spawn.focus_mode = Control.FOCUS_NONE
	spawn.pressed.connect(_dev_spawn)
	dev_list.add_child(spawn)
	dev_instant = Kit.checkbox(Words.HUD["dev_instant"])
	dev_instant.name = "Instant"
	dev_instant.focus_mode = Control.FOCUS_NONE
	dev_instant.toggled.connect(func(on: bool): brush.instant = on)
	dev_list.add_child(dev_instant)

	# Top centre: the colonist bar. Interim fit (HUD-NONBLOCK, 2026-10-22), not a design: the
	# chips wrap into rows between the tools column and the right edge, up to BAR_ROWS rows,
	# then scroll; the bar's real look waits for Wrysk's pass.
	bar_scroll = ScrollContainer.new()
	bar_scroll.name = "ColonistBarScroll"
	bar_scroll.horizontal_scroll_mode = ScrollContainer.SCROLL_MODE_DISABLED
	bar_scroll.mouse_filter = Control.MOUSE_FILTER_PASS
	bar_scroll.visible = false
	add_child(bar_scroll)
	bar = HFlowContainer.new()
	bar.name = "ColonistBar"
	bar.mouse_filter = Control.MOUSE_FILTER_IGNORE
	bar.alignment = FlowContainer.ALIGNMENT_CENTER
	bar.add_theme_constant_override("h_separation", BAR_SEPARATION)
	bar.add_theme_constant_override("v_separation", BAR_SEPARATION)
	bar.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	bar_scroll.add_child(bar)

	# Bottom right: the AI log, newest at the bottom.
	log_box = Kit.box(&"NoticeBox", Vector4i(14, 10, 14, 10))
	log_box.name = "Log"
	log_box.anchor_left = 1.0
	log_box.anchor_right = 1.0
	log_box.anchor_top = 1.0
	log_box.anchor_bottom = 1.0
	log_box.offset_left = -40 - LOG_WIDTH
	log_box.offset_right = -40
	log_box.offset_bottom = -40
	log_box.grow_horizontal = Control.GROW_DIRECTION_BEGIN
	log_box.grow_vertical = Control.GROW_DIRECTION_BEGIN
	add_child(log_box)
	var log_list := VBoxContainer.new()
	log_list.add_theme_constant_override("separation", 6)
	log_box.get_node("Margin").add_child(log_list)
	log_list.add_child(Kit.label(Words.HUD["log_title"], &"ChromeLabel"))
	log_scroll = ScrollContainer.new()
	log_scroll.horizontal_scroll_mode = ScrollContainer.SCROLL_MODE_DISABLED
	log_scroll.custom_minimum_size = Vector2(0, LOG_ROWS * 40)
	log_list.add_child(log_scroll)
	log_rows = VBoxContainer.new()
	log_rows.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	log_rows.add_theme_constant_override("separation", 2)
	log_scroll.add_child(log_rows)

	# The order card.
	card = Kit.box(&"NoticeBox", Vector4i(16, 12, 16, 14))
	card.name = "OrderCard"
	card.visible = false
	add_child(card)
	var card_list := VBoxContainer.new()
	card_list.add_theme_constant_override("separation", 6)
	card.get_node("Margin").add_child(card_list)
	card_title = Kit.label("", &"ChromeLabel")
	card_list.add_child(card_title)
	card_count = Kit.label("", &"SmallText")
	card_list.add_child(card_count)
	card_state = Kit.label("", &"SmallText")
	card_state.autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
	card_state.custom_minimum_size = Vector2(380, 0)
	card_list.add_child(card_state)
	card_list.add_child(Kit.label(Words.CARD["dots"], &"SmallText"))
	card_dots = Kit.dot_slider(_dot_names(), 2)
	card_dots.focus_mode = Control.FOCUS_NONE
	card_dots.changed.connect(func(i: int):
		if card_id >= 0:
			_set_priority(card_id, i + 1))
	card_list.add_child(card_dots)
	card_cancel = Kit.button(&"SecondaryButton", Words.CARD["cancel"])
	card_cancel.focus_mode = Control.FOCUS_NONE
	card_cancel.pressed.connect(func():
		if card_id >= 0:
			_cancel(card_id))
	card_list.add_child(card_cancel)

	# The hover line and the cursor hint, on top.
	tip = Kit.box(&"NoticeBox")
	tip.name = "Tip"
	tip.mouse_filter = Control.MOUSE_FILTER_IGNORE
	tip.visible = false
	tip_label = Kit.label("", &"SmallText")
	tip.get_node("Margin").add_child(tip_label)
	add_child(tip)
	hint_box = Kit.box(&"NoticeBox")
	hint_box.name = "Hint"
	hint_box.mouse_filter = Control.MOUSE_FILTER_IGNORE
	hint_box.visible = false
	hint_label = Kit.label("", &"WarningText")
	hint_box.get_node("Margin").add_child(hint_label)
	add_child(hint_box)
	_sync_controls()


func _dot_names() -> PackedStringArray:
	var names := PackedStringArray()
	for i in int(orders_knobs.get("levels", 5)):
		names.append(str(i + 1))
	return names


# --- the brush and the ring ----------------------------------------------------------------

func _toggle_brush() -> void:
	if brush.armed:
		brush.disarm()
	else:
		dev_box = ""
		brush.arm()
	_sync_controls()


func _after_brush(at: Vector2) -> void:
	_brush_outcomes(at)
	_sync_ring()


func _after_release(sent: Dictionary, at: Vector2) -> void:
	_brush_outcomes(at)
	if not sent.is_empty():
		_since = REFRESH_S  # ask for the colony on the next frame


## What the brush heard back: hints at the cursor, a landed stroke's orders asked for at
## once, a lost reply told in the log.
func _brush_outcomes(at := Vector2(-1, -1)) -> void:
	for o in brush.take_outcomes():
		match o["key"]:
			"hint":
				show_hint(str(o["text"]), at if at.x >= 0.0 else pointer)
			"landed":
				_since = REFRESH_S
				_note_edit(o.get("reply"))
			"lost":
				_log_lost("lost_" + str(o["what"]), str(o["why"]), str(o.get("kind", "")))
	_log_entries([], reply)


func _sync_ring() -> void:
	var open := brush.state == Brush.State.RING
	ring.visible = open
	if not open:
		return
	if _ring_chips.size() != brush.ring_jobs.size() or ring.get_meta("jobs", []) != brush.ring_jobs:
		for c in _ring_chips:
			c.queue_free()
		_ring_chips = []
		for job in brush.ring_jobs:
			var chip := Kit.button(&"Chip", Words.verb(str(job)), true)
			chip.mouse_filter = Control.MOUSE_FILTER_IGNORE
			chip.focus_mode = Control.FOCUS_NONE
			ring.add_child(chip)
			_ring_chips.append(chip)
		ring.set_meta("jobs", brush.ring_jobs.duplicate())
	for i in _ring_chips.size():
		var chip: BaseButton = _ring_chips[i]
		chip.reset_size()
		var centre: Vector2 = brush.ring_at + Brush.ring_direction(i, _ring_chips.size()) * Look.RING_RADIUS_PX
		chip.position = centre - chip.get_combined_minimum_size() * 0.5
		# The segment under the pointer is highlighted: the kit's selected chip (white).
		chip.set_pressed_no_signal(i == brush.ring_hot)


func show_hint(text: String, at: Vector2) -> void:
	hint_label.text = text
	hint_box.reset_size()
	hint_box.position = _clamp_box(at + Vector2(18, 18), hint_box.get_combined_minimum_size())
	hint_box.visible = true
	_hint_left = HINT_S


# --- the dev box tool ----------------------------------------------------------------------

func _set_dev_box(kind: String) -> void:
	dev_box = kind
	dev_box_from = null
	if kind != "":
		brush.disarm()
	for k in ["dig", "dump", "blueprint"]:
		var b := dev_menu.find_child("Box_" + k, true, false) as BaseButton
		if b != null:
			b.set_pressed_no_signal(k == kind)
	_sync_controls()


func _dev_box_input(event: InputEventMouseButton) -> void:
	var pick: Dictionary = view.free_pick() if view != null else {}
	if pick.get("cell") == null:
		if not event.pressed:
			dev_box_from = null
		return
	var cell := Brush._cell(pick["cell"])
	var face := Dev.face_normal(int(pick.get("face", 1)))
	if event.pressed:
		dev_box_from = cell
		dev_box_face = face
		return
	if dev_box_from == null:
		return
	var payload: Dictionary
	if dev_box == "blueprint":
		payload = Dev.blueprint_payload("store", cell, face)
	elif dev_box == "rack":
		# STATIONS-A: one rack a click; the tool lets go after it.
		payload = Dev.blueprint_payload("hunters_rack", cell, face)
		dev_box = ""
		_sync_controls()
	elif dev_box == "latrine":
		# LATRINE: one latrine a click, as the rack's.
		payload = Dev.blueprint_payload("latrine", cell, face)
		dev_box = ""
		_sync_controls()
	else:
		var layer := "top" if dev_box_face == [0, 1, 0] and not event.shift_pressed else "slice"
		payload = Dev.box_payload(dev_box, dev_box_from, cell, layer, dev_box_face, ring_width, world_depth, wrap_z)
	if brush.instant and payload["colony"]["op"] == "designate":
		payload["colony"]["instant"] = true
	dev_box_from = null
	_send(payload)


func _dev_spawn() -> void:
	var focus = view.free_focus() if view != null and view.has_method("free_focus") else null
	if not (focus is Vector3):
		show_hint(Words.hint("no_pick"), pointer)
		return
	_send(Dev.spawn_payload([focus.x * voxel_m, focus.y * voxel_m, focus.z * voxel_m]))


## Send an edit; its reply is taken on a later frame (`_poll_edits`): `on_ok(reply)` when
## it applied, `on_refused(reply)` (after the refusal hint) when the sim refused it.
func _send(payload: Dictionary, on_ok := Callable(), on_refused := Callable()) -> void:
	if session == null:
		return
	_edits[session.edit_send(payload)] = {"on_ok": on_ok, "on_refused": on_refused}
	_poll_edits()


func _poll_edits() -> void:
	if session == null:
		return
	for ticket in _edits.keys():
		var t := Brush.take(session, ticket)
		if t["state"] == "pending":
			continue
		var e: Dictionary = _edits[ticket]
		_edits.erase(ticket)
		_since = REFRESH_S
		if t["state"] != "ready":
			_log_lost("lost_edit", str(t.get("why", "unknown")), "")
			continue
		var r = t["reply"]
		if r is Dictionary and not bool(r.get("ok", false)):
			show_hint(Words.hint("refused", {"why": str(r.get("error", "?"))}), pointer)
			if e["on_refused"].is_valid():
				e["on_refused"].call(r)
		elif e["on_ok"].is_valid():
			e["on_ok"].call(r)


## A reply that will never come, told plainly in the log (never as a refusal).
func _log_lost(key: String, why: String, kind: String) -> void:
	_add_entry({"key": key, "reason": why, "kind": kind, "designation": -1, "colonist": -1, "count": 0,
		"place": null, "eta_s": 0.0})


# --- priority dots and cancel --------------------------------------------------------------

func _dots_target() -> int:
	if hovered.has("designation"):
		return int(hovered["designation"])
	if card.visible and card_id >= 0:
		return card_id
	return -1


func _bump_priority(id: int, by: int) -> void:
	var d := _order(id)
	if d.is_empty():
		return
	_set_priority(id, int(d.get("priority", orders_knobs.get("normal", 3))) + by)


func _set_priority(id: int, dots: int) -> void:
	var levels := int(orders_knobs.get("levels", 5))
	dots = clampi(dots, 1, levels)
	var d := _order(id)
	if not d.is_empty() and int(d.get("priority", -1)) == dots:
		return
	_send(Dev.priority_payload(id, dots), func(_r):
		var now := _order(id)
		if not now.is_empty():
			now["priority"] = dots
			if card_id == id:
				_fill_card(now))


func _cancel(id: int) -> void:
	# Called off at once, so a colony reply that lands before the edit's own still says
	# called off (not done); a refusal takes it back.
	cancelled[id] = true
	if pinned == id:
		pinned = -1
	_send(Dev.cancel_payload(id), Callable(), func(_r): cancelled.erase(id))


func _order(id: int) -> Dictionary:
	for d in reply.get("designations", []):
		if int(d.get("id", -1)) == id:
			return d
	return {}


# --- marks, hover and the card -------------------------------------------------------------

func _sync_marks() -> void:
	var want := {}
	for d in reply.get("designations", []):
		if str(d.get("status", "")) == "done":
			continue
		want["d%d" % int(d["id"])] = Log.order_state(d)
	for c in reply.get("colonists", []):
		var s := Log.colonist_state(c)
		if s != "":
			want["c%d" % int(c["id"])] = s
	for k in _glyphs.keys():
		if not want.has(k):
			_glyphs[k].queue_free()
			_glyphs.erase(k)
	for k in want:
		var l: Label = _glyphs.get(k)
		if l == null:
			l = Kit.label("", Look.GLYPH_VARIATION)
			l.name = "Mark_" + k
			marks.add_child(l)
			_glyphs[k] = l
		l.text = Look.GLYPHS.get(want[k], "+")
		l.set_meta("state", want[k])
		l.reset_size()


## Each mark where its order or colonist is now.
func _place_marks() -> void:
	var orders := {}
	for d in reply.get("designations", []):
		orders["d%d" % int(d["id"])] = d
	for k in _glyphs:
		var l: Label = _glyphs[k]
		var p := Vector2(-1, -1)
		if k.begins_with("d"):
			var d: Dictionary = orders.get(k, {})
			if d.get("at") is Array:
				p = _metres_local(d["at"])
		else:
			var q: Vector2 = view.animal_screen(int(k.substr(1))) if view != null else Vector2(-1, -1)
			if q.x >= 0.0:
				p = _to_local(q) - Vector2(0, COLONIST_MARK_LIFT)
		l.visible = p.x >= 0.0
		if l.visible:
			l.position = (p - l.size * 0.5).round()
		var hot: bool = hovered.get("key", "") == k or (k == "d%d" % pinned)
		var pending: bool = k.begins_with("d")
		# His two calls: white = highlighted, amber = pending (an order not yet done).
		if hot:
			l.add_theme_color_override("font_color", Look.WHITE)
		elif pending:
			l.add_theme_color_override("font_color", Look.AMBER)
		else:
			l.remove_theme_color_override("font_color")


func _update_hover() -> void:
	var best := ""
	var best_d := Look.GLYPH_HOVER_PX
	if pointer.x >= 0.0 and brush.state == Brush.State.IDLE:
		for k in _glyphs:
			var l: Label = _glyphs[k]
			if not l.visible:
				continue
			var d := (l.position + l.size * 0.5).distance_to(pointer)
			if d < best_d:
				best_d = d
				best = k
	if best == "":
		hovered = {}
		tip.visible = false
		return
	hovered = {"key": best}
	var id := int(best.substr(1))
	var e: Dictionary
	if best.begins_with("d"):
		hovered["designation"] = id
		e = Log.mark_entry(_order(id))
	else:
		hovered["colonist"] = id
		var orders := {}
		for d in reply.get("designations", []):
			orders[int(d["id"])] = d
		for c in reply.get("colonists", []):
			if int(c["id"]) == id:
				e = Log.colonist_entry(c, orders)
	if e.is_empty():
		tip.visible = false
		return
	tip_label.text = Words.line(e)
	tip.reset_size()
	var l: Label = _glyphs[best]
	# Above the mark; the card (if any) opens below it.
	var tip_size := tip.get_combined_minimum_size()
	tip.position = _off_log(_clamp_box(l.position + Vector2(0, -tip_size.y - 10), tip_size), tip_size)
	tip.visible = true


func _place_card() -> void:
	var id := pinned
	if id < 0 and hovered.has("designation"):
		id = int(hovered["designation"])
	# The card stays while the pointer is on it.
	if id < 0 and card.visible and card.get_global_rect().has_point(card.get_global_mouse_position()):
		id = card_id
	var d := _order(id) if id >= 0 else {}
	if d.is_empty():
		card.visible = false
		card_id = -1
		return
	if id != card_id or not card.visible:
		card_id = id
		_fill_card(d)
		var l: Label = _glyphs.get("d%d" % id)
		var at := (l.position + Vector2(0, l.size.y + 12)) if l != null else pointer
		card.reset_size()
		var card_size := card.get_combined_minimum_size()
		card.position = _off_log(_clamp_box(at, card_size), card_size)
	else:
		# The same order's card follows its state (open → waiting → impossible) where it stands.
		_fill_card(d)
	card.visible = true


func _fill_card(d: Dictionary) -> void:
	card_title.text = Words.CARD["title"].format({"kind": Words.verb(str(d.get("kind", ""))), "id": int(d.get("id", -1))})
	var n := int(d.get("cells", 0))
	card_count.text = Words.CARD["target"] if n == 1 else Words.CARD["targets"].format({"count": n})
	card_state.text = Words.line(Log.mark_entry(d))
	var names := _dot_names()
	if card_dots.get("stops") != names:
		card_dots.set("stops", names)
	card_dots.set("index", int(d.get("priority", orders_knobs.get("normal", 3))) - 1)


# --- the log -------------------------------------------------------------------------------

func _add_entry(e: Dictionary) -> void:
	entries.append(e)
	var row := Kit.button(&"ListRow", Words.line(e))
	row.focus_mode = Control.FOCUS_NONE
	row.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	row.set_meta("entry", e)
	var text := Kit.button_text(row)
	text.autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
	text.custom_minimum_size = Vector2(LOG_WIDTH - 60, 0)
	row.pressed.connect(_on_log_row.bind(e))
	log_rows.add_child(row)
	while entries.size() > LOG_MAX:
		entries.pop_front()
		var first := log_rows.get_child(0)
		log_rows.remove_child(first)
		first.queue_free()
	# Newest at the bottom: scroll there once the new rows are laid out.
	_log_scroll_frames = 3


## A log line clicked: a colonist's line follows the colonist; any other moves the camera to
## the order's place.
func _on_log_row(e: Dictionary) -> void:
	if view == null:
		return
	var who := int(e.get("colonist", -1))
	if who >= 0 and e.get("key", "") in ["taken", Log.INTERRUPTED, Log.REFUSED]:
		view.follow(who)
		follow_requested.emit(who)
		return
	var at = e.get("place")
	if at is Array:
		view.set_focus(Vector3(at[0], at[1], at[2]) / voxel_m)


# --- the colonist bar ----------------------------------------------------------------------

func _sync_bar() -> void:
	var seen := {}
	for c in reply.get("colonists", []):
		var id := int(c.get("id", -1))
		seen[id] = true
		var chip: BaseButton = _chips.get(id)
		if chip == null:
			chip = _make_chip(id)
			_chips[id] = chip
			bar.add_child(chip)
		_fill_chip(chip, c)
	for id in _chips.keys():
		if not seen.has(id):
			bar.remove_child(_chips[id])
			_chips[id].queue_free()
			_chips.erase(id)
	_layout_bar()


## Place the bar (interim fit): centred on the screen as before when its chips fit on one row
## clear of the tools column, else wrapped into rows across the room between that column and
## the right margin, at most BAR_ROWS rows tall, scrolling past that. Sized to its chips, so
## the world under the rest of the top edge stays clickable.
func _layout_bar() -> void:
	if bar_scroll == null:
		return
	var chips: Array = bar.get_children().filter(func(c): return c.visible and not c.is_queued_for_deletion())
	bar_scroll.visible = not chips.is_empty()
	if chips.is_empty():
		return
	var left := tools.position.x + tools.get_combined_minimum_size().x + BAR_CLEAR
	var right := size.x - BAR_MARGIN
	var room := maxf(right - left, 1.0)
	var widths: Array = chips.map(func(c): return c.get_combined_minimum_size().x)
	var chip_h: float = chips.map(func(c): return c.get_combined_minimum_size().y).max()
	var one_row: float = widths.reduce(func(a, w): return a + w, 0.0) + BAR_SEPARATION * (chips.size() - 1)
	var rows := _rows(widths, room)
	var scroll_w := 0.0
	if rows > BAR_ROWS:
		scroll_w = bar_scroll.get_v_scroll_bar().get_combined_minimum_size().x
		rows = _rows(widths, room - scroll_w)
	var w := minf(one_row, room) if rows == 1 else room
	var shown := mini(rows, BAR_ROWS)
	var h := chip_h * shown + BAR_SEPARATION * (shown - 1)
	var x := clampf(size.x * 0.5 - w * 0.5, left, maxf(left, right - w))
	bar_scroll.position = Vector2(x, BAR_TOP)
	bar_scroll.size = Vector2(w, h)
	bar.custom_minimum_size = Vector2(w - scroll_w, 0)


## **Interim** (cubarium-b7: a bug, not a look call): where the app's paused badge of
## `badge_size` goes while the HUD shows — at the tools column's left edge, just under it (and
## under the dev menu, which sits in it), and under the colonist bar too when it would touch
## it — so it never covers the brush button. HUD-local, as main's `ui` is full-rect too.
func badge_at(badge_size: Vector2) -> Vector2:
	var at := Vector2(tools.position.x, tools.position.y + tools.get_combined_minimum_size().y + BAR_CLEAR)
	if bar_scroll != null and bar_scroll.visible and Rect2(at, badge_size).intersects(Rect2(bar_scroll.position, bar_scroll.size)):
		at.y = bar_scroll.position.y + bar_scroll.size.y + BAR_CLEAR
	return at


## How many rows chips of `widths` take, greedily, in `room` px (as the flow lays them out).
static func _rows(widths: Array, room: float) -> int:
	var rows := 1
	var x := 0.0
	for w in widths:
		var need: float = w if x == 0.0 else x + BAR_SEPARATION + w
		if need > room and x > 0.0:
			rows += 1
			x = w
		else:
			x = need
	return rows


func _make_chip(id: int) -> BaseButton:
	var chip := Kit.button(&"Chip", Words.who(id))
	chip.name = "Colonist_%d" % id
	chip.focus_mode = Control.FOCUS_NONE
	# Wheel over a chip scrolls the bar (interim fit); clicks still follow.
	chip.mouse_filter = Control.MOUSE_FILTER_PASS
	var row := Kit.content(chip)
	row.add_theme_constant_override("separation", 8)
	var job := Kit.label("", &"SmallText")
	job.name = "Job"
	row.add_child(job)
	for need in ["hunger", "rest", "fear"]:
		row.add_child(Kit.label(Words.BAR[need], &"SmallText"))
		var dots := Kit.dot_row(0.0)
		dots.name = "Need_" + need
		row.add_child(dots)
	var mark := Kit.label("", Look.GLYPH_VARIATION)
	mark.name = "Mark"
	row.add_child(mark)
	chip.pressed.connect(func():
		if view != null:
			view.follow(id)
		follow_requested.emit(id))
	return chip


func _fill_chip(chip: BaseButton, c: Dictionary) -> void:
	var row := Kit.content(chip)
	# DIRT-PILE: at a pile, what it does there stands for its phase.
	var phase := str(c.get("phase", "")).replace("_", " ")
	if c.get("doing") != null:
		phase = Words.DOING.get(str(c["doing"]), str(c["doing"]))
	(row.get_node("Job") as Label).text = Words.BAR["job"].format({"job": str(c.get("job", "")).replace("_", " "),
		"phase": phase})
	for need in ["hunger", "rest", "fear"]:
		row.get_node("Need_" + need).set("value", clampf(float(c.get(need, 0.0)), 0.0, 1.0))
	(row.get_node("Mark") as Label).text = Look.GLYPHS.get(Log.colonist_state(c), "")


func _sync_controls() -> void:
	if brush_button == null:
		return
	brush_button.set_pressed_no_signal(brush.armed)
	if rack_button != null:
		rack_button.set_pressed_no_signal(dev_box == "rack")
	if latrine_button != null:
		latrine_button.set_pressed_no_signal(dev_box == "latrine")
	var t := Kit.button_text(brush_button)
	if t != null:
		t.text = Words.HUD["brush_armed"] if brush.armed else Words.HUD["brush"]
	radius_label.text = Words.HUD["radius"].format({"r": brush.radius})
	radius_label.visible = brush.armed
	_sync_ring()


# --- coordinates ---------------------------------------------------------------------------

func _read_world() -> void:
	if session == null:
		return
	var s = session.query("summary", null)
	if s is Dictionary and not s.has("error"):
		voxel_m = maxf(float(s.get("voxel_m", voxel_m)), 1e-6)
		ring_width = maxi(int(s.get("width", ring_width)), 1)
		world_depth = maxi(int(s.get("depth", world_depth)), 1)
		wrap_z = str(s.get("topology", "ring")) == "torus"


## A WorldView pixel as a HUD pixel (the HUD sits under the shell's scaled UI).
func _to_local(p: Vector2) -> Vector2:
	return get_global_transform_with_canvas().affine_inverse() * p


func _world_local(voxels: Vector3) -> Vector2:
	if view == null:
		return Vector2(-1, -1)
	var q: Vector2 = view.world_screen(voxels)
	return Vector2(-1, -1) if q.x < 0.0 else _to_local(q)


func _metres_local(at: Array) -> Vector2:
	return _world_local(Vector3(at[0], at[1], at[2]) / voxel_m)


## The brush radius on screen at `centre`: the projected distance of `cells` voxels along x.
func _radius_px(centre: Vector3, cells: int) -> float:
	var a := _world_local(centre)
	var b := _world_local(centre + Vector3(maxf(float(cells), 0.5), 0, 0))
	return maxf(a.distance_to(b), 4.0) if b.x >= 0.0 else 4.0 + 6.0 * cells


# A box that would land on the log moves just left of it, or above it when there's no room on the
# left, so the translucent card and tip never sit over the log's text.
func _off_log(at: Vector2, box_size: Vector2) -> Vector2:
	if log_box == null or not log_box.visible:
		return at
	var log_rect := Rect2(log_box.position, log_box.size)
	if not Rect2(at, box_size).intersects(log_rect):
		return at
	var left := log_rect.position.x - box_size.x - 12.0
	if left >= 8.0:
		return Vector2(left, at.y)
	return Vector2(at.x, maxf(8.0, log_rect.position.y - box_size.y - 12.0))


func _clamp_box(at: Vector2, box_size: Vector2) -> Vector2:
	return Vector2(clampf(at.x, 8.0, maxf(8.0, size.x - box_size.x - 8.0)),
		clampf(at.y, 8.0, maxf(8.0, size.y - box_size.y - 8.0)))
