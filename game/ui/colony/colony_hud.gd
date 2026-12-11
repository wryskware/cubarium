class_name ColonyHud
extends Control
## **The colony HUD** (ORDERS-UI-SHELL; its look is Wrysk's pick of 2026-11-23, round 5's
## option F, "the rail layout, in cyber frames": design/ui/design-language.md). Bracket frames
## over the world: the tools top left, a narrow rail down the right (under the shell's top bar,
## ui/top_bar.gd, TOP-BAR: the clock this HUD once had, now on screen with every world) with
## every colonist's id, job and mark that slides out to the full table when a colonist is
## picked, and the AI log as one line at the bottom right that opens to its last lines. The
## order card shows only while an order is hovered or pinned. Under the frames: the brush and
## its ring, each order's mark with its line on hover, drones en route, and a dev menu.
## The layout is colony_hud.tscn (every frame and its parts, from ui/neon/); this script fills
## it. Bindings are colony_bindings.gd's, words colony_words.gd's.
##
## Wiring (main.gd): `setup(session, view)` with the WorldView (or a test's fake: it needs
## `free_pick()`, `world_screen(Vector3 voxels) -> Vector2`, `animal_screen(id)`,
## `set_focus(Vector3 voxels)`, `follow(id)`, `free_focus()`), then `set_active(on)`. The
## WorldView routes pointer and key input here first (`tool_input`, `tool_key`); Esc goes
## through `escape()`. Positions it hands over are its own (viewport) pixels. main.gd places
## the animal panel under the tools (`inspect_top`) and tells the HUD of a world pick
## (`pick_colonist`).
##
## Polling: `query("colony")` every REFRESH_S on main.gd's refresh pattern (inspect panel,
## `_on_show_in_world`): a timer in `_process`, one query per tick of it, nothing waits. The
## log's time stamps come from the shell's top bar (`set_top_bar`), which reads the clock.
##
## Nothing waits on the sim (HUD-NONBLOCK): the colony read and every edit go out with the
## session's `query_send` / `edit_send` and their replies are taken on later frames
## (`take_reply`). The HUD shows its last colony reply until the next one lands, and sends a
## new read only when the last has been answered. A refusal hint shows only for a reply that
## says refused (`ok: false`); while a stroke's reply is pending its footprint stays drawn as
## the AI's pending intent (the stroke's own amber), and nothing else shows. A reply that
## never comes is told in the AI log ("lost_*" lines), never as a refusal.

signal follow_requested(id: int)
## The rail's shortcut to the Colonists page (a click on the rail's title): the picked
## colonist's id, or −1 with none picked. The rail shows its hint only while something is
## connected here (the page is another package).
signal colonists_page_requested(id: int)

const Bindings := preload("res://ui/colony/colony_bindings.gd")
const Words := preload("res://ui/colony/colony_words.gd")
const Look := preload("res://ui/colony/colony_look.gd")
const Log := preload("res://ui/colony/colony_log.gd")
const Brush := preload("res://ui/colony/colony_brush.gd")
const Dev := preload("res://ui/colony/colony_dev.gd")
const Kit := preload("res://ui/colony/colony_kit.gd")
const PickClicks := preload("res://ui/colony/pick_clicks.gd")
const RowScene := preload("res://ui/colony/colony_table_row.tscn")
const WindowScene := preload("res://ui/colony/colony_window.tscn")

const REFRESH_S := 0.5
const TICK_HZ := 20.0
const LOG_MAX := 40
const HINT_S := 2.5
## A colonist's mark sits this far (px) above its body's screen point.
const COLONIST_MARK_LIFT := 26.0
## Round 5 option F's measures (design/ui/round5/index.html, `hudF`): the frames' margin from
## the screen's edges, the room between neighbouring frames (their brackets sit 6 px outside
## and must not touch: about 30 px), the rail's width at rest and the table's when it is out,
## a row's height, and how long the slide takes.
const EDGE := 24.0
const RAIL_TOP_GAP := 34.0
## TOP-BAR: the top bar's height (ui/top_bar.tscn's row), for a HUD without one.
const BAR_H := 58.0
const FRAME_GAP := 30.0
const RAIL_W := 290.0
const TABLE_W := 600.0
const ROW_H := 30.0
const RAIL_SLIDE_S := 0.15
## The table's inner margins, at rest (the rail) and out (the table): left, top, right, bottom.
const RAIL_MARGINS := [12, 12, 18, 12]
const TABLE_MARGINS := [14, 12, 24, 12]
## The open log's height, and its lines' text width (the frame's 700 less its margins and the
## time column).
const LOG_OPEN_H := 268.0
const LOG_TEXT_W := 580.0
const CARD_STATE_W := 396.0
## The animal panel sits this far under the left column's frames.
const INSPECT_GAP := 38.0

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
## The picked colonist (−1 none): picked, the rail is out as the full table.
var picked := -1
## The AI log open to its last lines (else folded to its newest line).
var log_open := false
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
## The rail's slide, 0 (rail) to 1 (table), and the mode its rows are drawn in.
var _rail_t := 0.0
var _table_mode := false
## The game clock as the log stamps it ("06:24"; "" before the first read): the top bar's.
var _clock_text := ""

var overlay: Control
var marks: Control
var ring: Control
var tools: Control
## GOAL-LINE: the demo's goal line (ui/colony/goal_line.gd), 30 px under the tools.
var goal_line: Control
var brush_button: BaseButton
## PLAN-VIEW: the plan view (ui/colony/plan_view.tscn), where all building and beacon placing
## happens; its rows here open it (Build and Beacon on their tabs).
var plan: PlanView
var plan_rows := {}
var radius_label: Label
## COLONY-WINDOW: the colony window (ui/colony/colony_window.tscn: Crafting and Inventory) and
## the tools' Crafting row that opens it (key 3).
var window: ColonyWindow
var crafting_row: BaseButton
## TOP-BAR: the shell's top bar (`set_top_bar`; null in a fixture without one). The rail sits
## under it; the HUD neither shows nor hides it.
var clock: Control
var rail: Control
var rail_rows: VBoxContainer
var log_line: Control
var log_box: Control
var log_scroll: ScrollContainer
var log_rows: VBoxContainer
var card: Control
var card_title: Label
var card_count: Label
var card_state: Label
var card_mark: NeonMark
var card_dots: Control
var card_cancel: BaseButton
var card_id := -1
## Frame work done only on change (APP-UI-FRAME): the shown camera this frame (_camera_key),
## what the overlay was last drawn from, and what the order marks were last placed from.
var _frame_camera: Variant = null
var _unknown_camera := 0
var _overlay_key: Array = []
var _overlay_reply = null
var _overlay_live := false
var _drones_out := false
var _marks_key: Array = []
var _marks_reply = null
## Overlay redraws asked for (tests count them).
var overlay_redraws := 0
## The order (and priority levels) the card's words were last written from (_place_card).
var _card_order := {}
var _card_knobs := {}
var tip: Control
var tip_label: Label
var hint_box: Control
var hint_label: Label
## SHADE-LIVE: the plan shading slider's steps (0 to 100 % in fives).
const SHADING_STEPS := 20
var dev_menu: Control
var dev_instant: BaseButton
## SHADE-LIVE: the dev menu's plan shading row: its slider (21 stops, 0 to 100 % in fives) and
## the share shown; the dev menu's world tools, hidden inside the plan view.
var dev_shading: Control
var dev_shading_value: Label
var _dev_world_only: Array = []
var _glyphs := {}  # "d<id>" or "c<id>" -> Label (its NeonMark child draws it)
var _rows := {}    # colonist id -> its table row
var _ring_chips: Array = []
## The brush's and the dev box's presses and releases, each waiting for the renderer's pick at
## its own picture pixel (the review's finding 2, as in the plan view; pick_clicks.gd).
var _picks := PickClicks.new(_on_pick_click)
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
## Other panels the card and the hover line keep off (`avoid`).
var _avoid: Array = []


func _ready() -> void:
	mouse_filter = Control.MOUSE_FILTER_IGNORE
	set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	_bind()
	visible = active


# --- the contract ---------------------------------------------------------------------------

func setup(p_session, p_view) -> void:
	if p_view != view:
		_picks.drop()
	session = p_session
	view = p_view
	_picks.view = p_view
	brush.session = p_session
	brush.picker = p_view
	if plan != null:
		plan.setup(self, p_session, p_view)
	_sync_dev_shading()


func set_active(on: bool) -> void:
	if on == active:
		return
	active = on
	visible = on
	if not on:
		set_plan_open(false)
		set_window_open(false)
		brush.disarm()
		dev_box = ""
		_picks.drop()
		pinned = -1
	else:
		_read_world()
		_since = REFRESH_S
		_sync_clock()
	_sync_controls()


## A new world (load or founding): forget the old one's orders and log.
func reset() -> void:
	set_plan_open(false)
	if window != null:
		window.forget()
	if plan != null:
		plan.forget()
	reply = {}
	entries = []
	cancelled = {}
	pinned = -1
	picked = -1
	log_open = false
	brush.forget()
	_picks.drop()
	_edit_of = {}
	_said = {}
	_edit_read = {}
	_held_log = []
	goal_line.forget()
	# Answers still to come belong to the old world; the session forgets them in time.
	_colony_ticket = -1
	_colony_read = 0
	_edits = {}
	for k in _glyphs.keys():
		_glyphs[k].queue_free()
	_glyphs = {}
	for k in _rows.keys():
		_rows[k].queue_free()
	_rows = {}
	for c in log_rows.get_children():
		c.queue_free()
	_sync_log_line()
	if active:
		_read_world()


## Esc: close the ring, else disarm the brush or the dev box, else unpin the card, else fold
## the open log, else fold the table back to the rail. True when it did one of those (the
## shell's Esc stops there).
func escape() -> bool:
	if not active:
		return false
	# PLAN-VIEW: Esc first closes what is open inside the plan view, then leaves it.
	if plan_open():
		if not plan.escape():
			set_plan_open(false)
		return true
	if window_open():
		set_window_open(false)
		return true
	if brush.state == Brush.State.RING:
		brush.cancel()
		_picks.drop()
		_sync_controls()
		return true
	if brush.armed or dev_box != "":
		brush.disarm()
		dev_box = ""
		_picks.drop()
		_sync_controls()
		return true
	if pinned >= 0:
		pinned = -1
		return true
	if log_open:
		set_log_open(false)
		return true
	if picked >= 0:
		pick_colonist(-1)
		return true
	return false


## The pointer leaves the colony tools for the drone. Keep the equipped tool and
## its settings, and discard a partial drag whose release will go to the camera.
func cancel_pointer_gesture() -> void:
	_picks.drop()
	brush.cancel()
	dev_box_from = null
	_sync_ring()


## Pointer input from the WorldView, positions in its pixels. True when the HUD used it (the
## view then does nothing with it).
func tool_input(event: InputEvent) -> bool:
	if not active or not is_visible_in_tree():
		return false
	if plan_open():
		return plan.tool_input(event)
	if event is InputEventMouseMotion:
		pointer = _to_local(event.position)
		if event.button_mask & MOUSE_BUTTON_MASK_RIGHT and pointer.distance_to(_right_at) > Bindings.CLICK_SLOP_PX:
			_right_moved = true
		if brush.state != Brush.State.IDLE:
			# A release still waiting for its pick ends the stroke where it was let go: the ring
			# takes no motion after it.
			if not _picks.waiting():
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
			_picks.drop()
			_sync_controls()
		# The view keeps its orbit state either way.
		return false
	if event.button_index != Bindings.MOUSE["paint"]:
		return false
	# The renderer's pick is a frame behind the pointer: a press or release waits for the pick at
	# its own picture pixel (`_on_pick_click`), so a quick move and click acts where it was made.
	if dev_box != "":
		_picks.add(event.pressed, event.position, {"tool": "dev_box", "shift": event.shift_pressed})
		return true
	if brush.armed:
		_picks.add(event.pressed, event.position, {"tool": "brush", "at": at})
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
	# PLAN-VIEW: Tab opens and leaves it; inside, its tools' keys come first.
	if Bindings.is_key("plan_view", event):
		set_plan_open(not plan_open())
		return true
	# Inside the plan view only its keys run: the HUD's (a priority key on the order last hovered
	# under it, say) stay out until it is left.
	if plan_open():
		# SHADE-LIVE: the dev menu opens inside the plan view too (its plan shading row is for
		# looking at the plan view); the plan view's keys come first.
		if plan.tool_key(event):
			return true
		if Bindings.is_key("dev_menu", event):
			_toggle_dev_menu()
			return true
		return false
	if Bindings.is_key("colony_window", event):
		set_window_open(not window_open())
		return true
	if Bindings.is_key("build", event) or Bindings.is_key("beacon", event):
		set_plan_open(true, "build" if Bindings.is_key("build", event) else "beacons")
		return true
	if Bindings.is_key("arm", event):
		_toggle_brush()
		return true
	if Bindings.is_key("log", event):
		set_log_open(not log_open)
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
		_toggle_dev_menu()
		return true
	return false


func _toggle_dev_menu() -> void:
	dev_menu.visible = not dev_menu.visible
	if not dev_menu.visible:
		dev_box = ""
		_picks.drop()
	else:
		_sync_dev_shading()
		_sync_dev_models()
		_sync_hud_frames()


## Pick colonist `id` (−1: none): the rail slides out to the full table with its row
## selected; none folds it back. An id the colony doesn't have picks nothing. True when the
## pick changed.
func pick_colonist(id: int) -> bool:
	if id >= 0 and _colonist(id).is_empty():
		return false
	if id == picked:
		return false
	picked = id
	_sync_rail()
	return true


## PLAN-VIEW: open the plan view on `tab` ("build", "beacons", "orders"; "" the last), or leave
## it. Open, the render core draws the plan mode and the plan view's frames replace the HUD's;
## left, both come back. The brush and the dev box let go on entering.
func set_plan_open(on: bool, tab := "") -> void:
	if plan == null:
		return
	if on and not active:
		return
	if on:
		set_window_open(false)
		brush.disarm()
		dev_box = ""
		_picks.drop()
		pinned = -1
		# The HUD's hover stays behind: nothing under the plan view may act on it.
		hovered = {}
		tip.visible = false
		dev_menu.visible = false
		plan.open(tab)
	else:
		plan.close()
	_sync_hud_frames()
	_sync_controls()


func plan_open() -> bool:
	return plan != null and plan.is_open


## COLONY-WINDOW: open the colony window on `tab` ("crafting", "inventory"; "" the last), or close
## it. It and the plan view are never open together.
func set_window_open(on: bool, tab := "") -> void:
	if window == null:
		return
	if on and not active:
		return
	if on:
		if plan_open():
			set_plan_open(false)
		window.open(tab)
	else:
		window.close()
	_sync_controls()


func window_open() -> bool:
	return window != null and window.is_open()


## COLONY-WINDOW: a world click that picked no animal, at world cell `cell` (main.gd): asks the
## sim for the building there; a crafting building (or a store) opens the window on it.
func pick_building_at(cell: Vector3i) -> void:
	if not active or plan_open() or window == null or cell.x < 0:
		return
	window.ask_building_at(cell)


## The HUD's own frames show only outside the plan view (the drones' paths and the hint stay).
func _sync_hud_frames() -> void:
	var out := not plan_open()
	for f in [tools, marks, ring]:
		f.visible = out and (f != ring or brush.state == Brush.State.RING)
	goal_line.held_back = not out
	goal_line.sync_visible()
	# SHADE-LIVE: inside the plan view the dev menu (opened there) keeps only its plan shading
	# row, under the plan view's menu; the pointer is the plan view's, so its world tools hide.
	for c in _dev_world_only:
		c.visible = out
	if not out:
		for f in [rail, log_line, log_box, card, tip]:
			f.visible = false
		if dev_menu.visible:
			dev_menu.reset_size()
			dev_menu.position = Vector2(tools.position.x, plan.menu_bottom() + FRAME_GAP)
	else:
		log_box.visible = log_open
		log_line.visible = not log_open
		_layout()


## Open or fold the AI log.
func set_log_open(on: bool) -> void:
	log_open = on
	log_box.visible = on
	log_line.visible = not on
	if on:
		_log_scroll_frames = 3
	_layout()


## Where the animal panel's top goes: under the tools, the goal line when it shows (GOAL-LINE,
## placement A) and the dev menu when it shows, HUD pixels.
func inspect_top() -> float:
	if plan_open():
		return plan.menu_bottom() + INSPECT_GAP
	var bottom := _left_bottom()
	if dev_menu.visible:
		bottom = dev_menu.position.y + dev_menu.size.y
	return bottom + INSPECT_GAP


## Ask for the colony now, unless a read is already out, and use whatever has landed (the
## timer's work; tests and pictures call it directly). Never waits.
func refresh() -> void:
	if session == null:
		return
	if _colony_ticket < 0:
		_colony_read += 1
		_colony_ticket = session.query_send("colony", null)
	_take_colony()
	_sync_clock()


## The colony read's reply, if it has landed: the log, marks and rail move to it.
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
	goal_line.show_goal(r.get("goal"))
	if picked >= 0 and _colonist(picked).is_empty():
		picked = -1
	_sync_marks()
	_sync_rail()
	# COLONY-WINDOW: the open window shows the new reply at once.
	if window != null and window.visible:
		window.poll()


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
	_picks.tick(delta)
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
	if window != null:
		window.poll()
	_slide(delta)
	goal_line.advance(delta)
	if _hint_left > 0.0:
		_hint_left -= delta
		hint_box.visible = _hint_left > 0.0
	# Behind the menu or a page (the shell hides the HUD) the reads above go on (the Colonists
	# page shows this log) but nothing is placed or drawn: the first frame shown again does it.
	if not is_visible_in_tree():
		return
	# Read once a frame: the overlay and the order marks follow it.
	_frame_camera = _camera_key()
	if plan_open():
		# The plan view's frames stand in for the HUD's; the log keeps its entries.
		_sync_hud_frames()
		_redraw_overlay()
		return
	_layout()
	_place_marks()
	_update_hover()
	_place_card()
	if _log_scroll_frames > 0:
		_log_scroll_frames -= 1
		log_scroll.scroll_vertical = int(log_scroll.get_v_scroll_bar().max_value)
	_redraw_overlay()


## The overlay is drawn again when what it shows can have changed: while the brush is armed,
## painting or has strokes in flight, while a drone flies (its dot moves with the clock), when
## the shown camera, the HUD's place on screen or the colony read moved, and once more after
## any of those, to clear what it drew. A frame with none of them keeps the last drawing.
func _redraw_overlay() -> void:
	var new_reply := not is_same(reply, _overlay_reply)
	if new_reply:
		_overlay_reply = reply
		_drones_out = false
		for d in reply.get("designations", []):
			var nd = d.get("not_delivered") if d is Dictionary else null
			if nd is Dictionary and str(nd.get("reason", "")) == "en_route":
				_drones_out = true
				break
	var live: bool = brush.armed or not brush.in_flight.is_empty() \
		or brush.state in [Brush.State.PAINTING, Brush.State.ASKING] or _drones_out
	var key := [_frame_camera, get_global_transform_with_canvas(), voxel_m]
	if live or _overlay_live or new_reply or key != _overlay_key:
		overlay.queue_redraw()
		overlay_redraws += 1
	_overlay_live = live
	_overlay_key = key


## What the newest frame was drawn from (WorldView.shown_camera_key), or a value never seen
## before when the view can't say, so that whatever follows the camera is redone every frame.
func _camera_key() -> Variant:
	var k = view.shown_camera_key() if view != null and view.has_method("shown_camera_key") else null
	if k == null:
		_unknown_camera += 1
		return ["unknown", _unknown_camera]
	return k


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


# --- the scene's parts ---------------------------------------------------------------------

func _bind() -> void:
	overlay = $Overlay
	overlay.draw.connect(_draw_overlay)
	marks = $Marks
	ring = $Ring

	# Top left: the tools, round 5's Brush, Plan view, Build and Beacon. The last three open the
	# plan view (PLAN-VIEW), Build and Beacon on their tabs; Hunter's rack and Latrine are in
	# its Build tab.
	tools = $Tools
	goal_line = $GoalLine
	brush_button = $Tools/Margin/List/Brush
	brush_button.toggled.connect(func(on: bool):
		if on != brush.armed:
			_toggle_brush())
	plan_rows = {"": $Tools/Margin/List/PlanView, "build": $Tools/Margin/List/Build, "beacons": $Tools/Margin/List/Beacon}
	for tab in plan_rows:
		plan_rows[tab].toggled.connect(func(_on: bool): set_plan_open(true, tab))
	crafting_row = $Tools/Margin/List/Crafting
	crafting_row.toggled.connect(func(on: bool): set_window_open(on))
	for row in [[brush_button, "brush", "arm"], [plan_rows[""], "plan_view", "plan_view"],
			[plan_rows["build"], "build", "build"], [plan_rows["beacons"], "beacon", "beacon"],
			[crafting_row, "crafting", "colony_window"]]:
		row[0].set("text", Words.TOOLS[row[1]])
		row[0].set("key", Bindings.key_label(row[2]))
	plan = $PlanView
	plan.setup(self, session, view)
	# The brush's size, in its row while it is armed (so the frame keeps its height).
	radius_label = Kit.label("", &"SmallTextLabel")
	radius_label.name = "Radius"
	var brush_row := brush_button.get_node("Content")
	brush_row.add_child(radius_label)
	brush_row.move_child(radius_label, brush_row.get_node("Name").get_index() + 1)

	dev_menu = $DevMenu
	_build_dev_menu()

	rail = $Rail
	rail_rows = $Rail/Margin/Clip/Table/Scroll/Rows
	var title: Control = $Rail/Margin/Clip/Table/Title
	(title.get_node("Label") as Label).text = Words.TABLE["title"]
	(title.get_node("PageHint") as Label).text = Words.TABLE["page"]
	title.gui_input.connect(func(e: InputEvent):
		if e is InputEventMouseButton and e.pressed and e.button_index == MOUSE_BUTTON_LEFT:
			_request_page())
	var head: Control = $Rail/Margin/Clip/Table/Header
	for k in ["id", "hunger", "rest", "fear"]:
		(head.get_node(k.capitalize()) as Label).text = Words.TABLE[k]

	log_line = $LogLine
	(log_line.get_node("Margin/Row/Title") as Label).text = Words.HUD["log_short"]
	(log_line.get_node("Margin/Row/Keycap") as Label).text = " %s " % Bindings.key_label("log")
	log_line.gui_input.connect(func(e: InputEvent):
		if e is InputEventMouseButton and e.pressed and e.button_index == MOUSE_BUTTON_LEFT:
			set_log_open(true))
	log_box = $Log
	(log_box.get_node("Margin/List/Title") as Label).text = Words.HUD["log_title"]
	log_scroll = $Log/Margin/List/Scroll
	log_rows = $Log/Margin/List/Scroll/Rows

	card = $OrderCard
	card_title = $OrderCard/Margin/List/Head/Title
	card_count = $OrderCard/Margin/List/Head/Count
	card_state = $OrderCard/Margin/List/StateLine/State
	card_mark = $OrderCard/Margin/List/StateLine/Mark
	($OrderCard/Margin/List/Priority/Label as Label).text = Words.CARD["dots"]
	($OrderCard/Margin/List/Priority/Down as Label).text = " %s " % Bindings.key_label("dots_down")
	($OrderCard/Margin/List/Priority/Up as Label).text = " %s " % Bindings.key_label("dots_up")
	card_dots = $OrderCard/Margin/List/Priority/Dots
	card_dots.changed.connect(func(i: int):
		if card_id >= 0:
			_set_priority(card_id, i + 1))
	card_cancel = $OrderCard/Margin/List/Actions/Cancel
	Kit.button_text(card_cancel).text = Words.CARD["cancel"]
	card_cancel.pressed.connect(func():
		if card_id >= 0:
			_cancel(card_id))

	# The hover line and the cursor hint, on top.
	tip = $Tip
	tip_label = $Tip/Margin/Text
	hint_box = $Hint
	hint_label = $Hint/Margin/Text
	# COLONY-WINDOW: over the frames, under the hover line and the hint.
	window = WindowScene.instantiate()
	add_child(window)
	move_child(window, tip.get_index())
	window.setup(self)
	avoid(window.get_node("Frame"))
	_sync_log_line()
	_sync_controls()


## Dev menu, under the tools (backquote): not the player's interface.
func _build_dev_menu() -> void:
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
	_dev_world_only = [dev_list.get_node("Box_dig"), dev_list.get_node("Box_dump"),
		dev_list.get_node("Box_blueprint"), spawn, dev_instant]
	dev_list.add_child(_build_dev_shading())
	dev_list.add_child(_build_dev_models())


## SHADE-LIVE: "Plan shading", the share in use, and the kit's dot slider under them; it drives
## the renderer's solid treatment share for this session (the tooltip says so).
func _build_dev_shading() -> Control:
	var row := VBoxContainer.new()
	row.name = "PlanShading"
	row.add_theme_constant_override("separation", 0)
	row.tooltip_text = Words.HUD["dev_shading_hint"]
	var head := HBoxContainer.new()
	head.mouse_filter = Control.MOUSE_FILTER_IGNORE
	var name_label := Kit.label(Words.HUD["dev_shading"], &"SmallText")
	name_label.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	head.add_child(name_label)
	dev_shading_value = Kit.label("", &"SmallText")
	dev_shading_value.name = "Value"
	head.add_child(dev_shading_value)
	row.add_child(head)
	var stops := PackedStringArray()
	for i in SHADING_STEPS + 1:
		stops.append(Words.HUD["dev_shading_value"].format({"pct": i * 100 / SHADING_STEPS}))
	dev_shading = Kit.dot_slider(stops, 0)
	dev_shading.name = "Slider"
	# The value is shown in the head: 21 names would not fit under the track.
	dev_shading.set("stop_font", null)
	# One track dot per stop, as the kit's slider draws them (padding, dots on its pitch).
	var pad: Vector2i = dev_shading.get("padding")
	dev_shading.custom_minimum_size.x = 2 * pad.x + SHADING_STEPS * int(dev_shading.get("pitch")) + int(dev_shading.get("dot_size"))
	dev_shading.size_flags_horizontal = Control.SIZE_SHRINK_BEGIN
	dev_shading.tooltip_text = Words.HUD["dev_shading_hint"]
	dev_shading.changed.connect(_set_dev_shading)
	row.add_child(dev_shading)
	_sync_dev_shading()
	return row


## MODELS-WORLD: "Building models", then one chip a subject showing its candidate; a click
## steps it to the subject's next candidate (round to the first) for this session.
const DEV_MODEL_SUBJECTS := ["store", "workbench", "rack", "latrine", "beacon", "grill"]
var dev_models := {}  # subject -> its chip


func _build_dev_models() -> Control:
	var col := VBoxContainer.new()
	col.name = "BuildingModels"
	col.add_theme_constant_override("separation", 2)
	col.add_child(Kit.label(Words.HUD["dev_models"], &"SmallText"))
	for subject in DEV_MODEL_SUBJECTS:
		var b := Kit.button(&"Chip", "–")
		b.name = "Model_" + subject
		b.focus_mode = Control.FOCUS_NONE
		b.tooltip_text = Words.HUD["dev_model_hint"]
		b.pressed.connect(step_dev_model.bind(subject))
		col.add_child(b)
		dev_models[subject] = b
	_sync_dev_models()
	return col


## Each chip's text: the subject and the candidate it draws ("–" with no renderer yet).
func _sync_dev_models() -> void:
	for subject in dev_models:
		var model := ""
		if view != null and view.has_method("building_model"):
			model = String(view.building_model(subject))
		var title: String = Words.HUD["dev_model_" + subject]
		Kit.button_text(dev_models[subject]).text = Words.HUD["dev_model"].format({"subject": title, "name": model}) \
			if model != "" else Words.HUD["dev_model_none"].format({"subject": title})


## Step `subject` to its next candidate (the first after the last, or when its own is unknown).
func step_dev_model(subject: String) -> void:
	if view == null or not view.has_method("building_candidates"):
		return
	var names: PackedStringArray = view.building_candidates(subject)
	if names.is_empty():
		return
	var i := names.find(String(view.building_model(subject)))
	view.set_building_model(subject, names[(i + 1) % names.size()])
	_sync_dev_models()


## The slider and the shown share from the view's renderer; greyed with "–" when it has none
## (no renderer yet, or an extension without the setting).
func _sync_dev_shading() -> void:
	if dev_shading == null:
		return
	var share := -1.0
	if view != null and view.has_method("plan_solid_shading"):
		share = float(view.plan_solid_shading())
	var known := share >= 0.0
	dev_shading.set("disabled", not known)
	if known:
		dev_shading.set("index", roundi(share * SHADING_STEPS))
	dev_shading_value.text = Words.HUD["dev_shading_value"].format({"pct": roundi(share * 100.0)}) \
		if known else Words.HUD["dev_shading_none"]


func _set_dev_shading(index: int) -> void:
	var share := float(index) / SHADING_STEPS
	if view != null and view.has_method("set_plan_solid_shading"):
		view.set_plan_solid_shading(share)
	_sync_dev_shading()
	# The arrow keys go back to the camera.
	dev_shading.release_focus()


func _dot_names() -> PackedStringArray:
	var names := PackedStringArray()
	for i in int(orders_knobs.get("levels", 5)):
		names.append(str(i + 1))
	return names


## Where the frames go this frame: the dev menu under the tools, the rail (its width as it
## slides, its height to its rows, short of whichever log frame shows), and the log frames.
func _layout() -> void:
	if rail == null:
		return
	# GOAL-LINE: the goal line 30 px under the tools frame as laid out now (its rows can change),
	# and the dev menu under whichever is lowest.
	goal_line.position = Vector2(tools.position.x, tools.position.y + tools.size.y + FRAME_GAP)
	dev_menu.position = Vector2(tools.position.x, _left_bottom() + FRAME_GAP)
	var full := _rail_t > 0.0 or picked >= 0
	if full != _table_mode:
		_table_mode = full
		_fill_rows()
	var m: Array = TABLE_MARGINS if full else RAIL_MARGINS
	var margin: MarginContainer = rail.get_node("Margin")
	# Only when the margins change (rail <-> table): every override call is a theme change on
	# the rail's frame, its layout and its redraw.
	for i in 4:
		var side: StringName = [&"margin_left", &"margin_top", &"margin_right", &"margin_bottom"][i]
		if not margin.has_theme_constant_override(side) or margin.get_theme_constant(side) != m[i]:
			margin.add_theme_constant_override(side, m[i])
	var t := smoothstep(0.0, 1.0, _rail_t)
	var w := roundf(lerpf(RAIL_W, TABLE_W, t))
	var top := _bar_bottom() + RAIL_TOP_GAP
	var low: Control = log_box if log_box.visible else log_line
	var bottom := (low.position.y if low.visible else size.y - EDGE) - FRAME_GAP
	var table: Control = rail.get_node("Margin/Clip/Table")
	var head_h: float = table.get_node("Title").get_combined_minimum_size().y + table.get_node("Header").get_combined_minimum_size().y
	var n := _rows.size()
	var room := maxf(bottom - top - m[1] - m[3] - head_h, ROW_H)
	var shown := mini(n, maxi(1, int(floorf(room / ROW_H))))
	var table_h := head_h + shown * ROW_H
	var clip: Control = rail.get_node("Margin/Clip")
	clip.custom_minimum_size = Vector2(0, table_h)
	table.position = Vector2.ZERO
	table.size = Vector2((TABLE_W if full else RAIL_W) - m[0] - m[2], table_h)
	rail.visible = n > 0
	rail.offset_left = -EDGE - w
	rail.offset_right = -EDGE
	rail.offset_top = top
	rail.offset_bottom = top + table_h + m[1] + m[3]
	rail.size = Vector2(w, table_h + m[1] + m[3])
	log_box.offset_top = -EDGE - LOG_OPEN_H


## The left column's bottom edge: the tools frame's, or the goal line's while it shows.
func _left_bottom() -> float:
	var bottom := tools.position.y + tools.size.y
	if goal_line.visible:
		bottom = goal_line.position.y + goal_line.size.y
	return bottom


## The rail's slide toward the table (a colonist picked) or back.
func _slide(delta: float) -> void:
	var target := 1.0 if picked >= 0 else 0.0
	_rail_t = move_toward(_rail_t, target, delta / RAIL_SLIDE_S) if RAIL_SLIDE_S > 0.0 else target


## Finish the rail's slide now (pictures and tests).
func settle() -> void:
	_rail_t = 1.0 if picked >= 0 else 0.0
	_layout()


## The rail is out as the full table.
func table_open() -> bool:
	return _table_mode


func _request_page() -> void:
	colonists_page_requested.emit(picked)


# --- the brush and the ring ----------------------------------------------------------------

func _toggle_brush() -> void:
	_picks.drop()
	if brush.armed:
		brush.disarm()
	else:
		dev_box = ""
		brush.arm()
	_sync_controls()


## A brush or dev box press or release whose pick has come (`_picks`; `pick` is `free_pick`'s).
## The tool that made it is still the armed one: a tool change drops the waiting clicks.
func _on_pick_click(pressed: bool, pick: Dictionary, data: Dictionary) -> void:
	if data["tool"] == "dev_box":
		if dev_box != "":
			_dev_box_input(pressed, pick, bool(data["shift"]))
		return
	if not brush.armed:
		return
	var at: Vector2 = data["at"]
	if pressed:
		brush.press(at, pick)
		_after_brush(at)
	else:
		_after_release(brush.release(at, pick), at)
	_sync_ring()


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
	_picks.drop()
	if kind != "":
		brush.disarm()
	for k in ["dig", "dump", "blueprint"]:
		var b := dev_menu.find_child("Box_" + k, true, false) as BaseButton
		if b != null:
			b.set_pressed_no_signal(k == kind)
	_sync_controls()


## A dev box press (`pressed`) or release on `pick` (`free_pick`'s); `shift`: a slice.
func _dev_box_input(pressed: bool, pick: Dictionary, shift: bool) -> void:
	if pick.get("cell") == null:
		if not pressed:
			dev_box_from = null
		return
	var cell := Brush._cell(pick["cell"])
	var face := Dev.face_normal(int(pick.get("face", 1)))
	if pressed:
		dev_box_from = cell
		dev_box_face = face
		return
	if dev_box_from == null:
		return
	var payload: Dictionary
	if dev_box == "blueprint":
		payload = Dev.blueprint_payload("store", cell, face)
	else:
		var layer := "top" if dev_box_face == [0, 1, 0] and not shift else "slice"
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
## it applied, `on_refused(reply)` (after the refusal hint, unless `quiet`: the plan view says
## its own) when the sim refused it.
func _send(payload: Dictionary, on_ok := Callable(), on_refused := Callable(), quiet := false) -> void:
	if session == null:
		return
	_edits[session.edit_send(payload)] = {"on_ok": on_ok, "on_refused": on_refused, "quiet": quiet}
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
			if not bool(e.get("quiet", false)):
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


func _colonist(id: int) -> Dictionary:
	for c in reply.get("colonists", []):
		if int(c.get("id", -1)) == id:
			return c
	return {}


# --- marks, hover and the card -------------------------------------------------------------

## Each mark is a Label holding its glyph's character (for the hover and the tests), drawn by
## its NeonMark child: round 5's world mark, a dark square with the glyph and a ring in its
## colour.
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
			l = Kit.label("", &"SmallText")
			l.name = "Mark_" + k
			l.horizontal_alignment = HORIZONTAL_ALIGNMENT_CENTER
			l.self_modulate = Color(1, 1, 1, 0)
			var m := NeonMark.new()
			m.name = "Glyph"
			m.boxed = true
			m.pixel_size = 4
			m.mouse_filter = Control.MOUSE_FILTER_IGNORE
			m.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
			l.add_child(m)
			l.custom_minimum_size = m.get_combined_minimum_size()
			marks.add_child(l)
			_glyphs[k] = l
		l.text = Look.GLYPHS.get(want[k], "+")
		l.set_meta("state", want[k])
		(l.get_node("Glyph") as NeonMark).kind = NeonMark.kind_of(want[k])
		l.reset_size()


## Each mark where its order or colonist is now. An order's mark sits at a fixed place in the
## world: it moves only when the shown camera, the HUD's place on screen or the colony read
## (its orders, their marks) does. A colonist's moves with the colonist: placed every frame.
func _place_marks() -> void:
	var key := [_frame_camera, get_global_transform_with_canvas(), voxel_m]
	var orders_moved: bool = _frame_camera == null or key != _marks_key or not is_same(reply, _marks_reply)
	_marks_key = key
	_marks_reply = reply
	var orders := {}
	if orders_moved:
		for d in reply.get("designations", []):
			orders["d%d" % int(d["id"])] = d
	for k in _glyphs:
		var l: Label = _glyphs[k]
		var p := Vector2(-1, -1)
		if k.begins_with("d"):
			if orders_moved:
				var d: Dictionary = orders.get(k, {})
				if d.get("at") is Array:
					p = _metres_local(d["at"])
			else:
				# Where it was put last: only its highlight can change.
				(l.get_node("Glyph") as NeonMark).highlighted = hovered.get("key", "") == k or (k == "d%d" % pinned)
				continue
		else:
			var q: Vector2 = view.animal_screen(int(k.substr(1))) if view != null else Vector2(-1, -1)
			if q.x >= 0.0:
				p = _to_local(q) - Vector2(0, COLONIST_MARK_LIFT)
		l.visible = p.x >= 0.0
		if l.visible:
			l.position = (p - l.size * 0.5).round()
		# Wrysk's calls: white = highlighted; amber = pending; the red X for refused.
		var hot: bool = hovered.get("key", "") == k or (k == "d%d" % pinned)
		(l.get_node("Glyph") as NeonMark).highlighted = hot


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
	# Beside the mark, to its right (round 5's hover line); the card (if any) opens below it.
	var tip_size := tip.get_combined_minimum_size()
	var at := l.position + Vector2(l.size.x + 12, (l.size.y - tip_size.y) * 0.5)
	# The reason must always be readable: with no spot clear of every frame (a window too
	# small for one), the line still shows, kept on screen.
	var spot := _off_frames(at, tip, card)
	tip.visible = true
	tip.position = spot if spot != Vector2.INF else _clamp_box(at, tip_size)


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
		_card_order = {}
		return
	var at := card.position
	if id != card_id or not card.visible:
		var l: Label = _glyphs.get("d%d" % id)
		at = l.position + Vector2(0, l.size.y + 24) if l != null else pointer
	card_id = id
	# The card's words follow its order and the priority levels alone: written again only when
	# either is a new one (a new read, another order), not every frame it shows. Its dots are
	# set every frame, as before: a clicked dot shows the order's priority until the edit lands.
	if not (is_same(d, _card_order) and is_same(orders_knobs, _card_knobs)):
		_card_order = d
		_card_knobs = orders_knobs
		_fill_card(d)
	else:
		_fill_card_dots(d)
	card.reset_size()
	var card_size := card.get_combined_minimum_size()
	var spot := _off_frames(at, card, tip)
	if spot == Vector2.INF:
		tip.hide()
		spot = _off_frames(at, card, null)
	card.position = spot if spot != Vector2.INF else _clamp_box(at, card_size)
	card.visible = true


func _fill_card(d: Dictionary) -> void:
	card_title.text = Words.CARD["title"].format({"kind": Words.verb(str(d.get("kind", ""))), "id": int(d.get("id", -1))})
	var n := int(d.get("cells", 0))
	card_count.text = Words.CARD["target"] if n == 1 else Words.CARD["targets"].format({"count": n})
	var entry := Log.mark_entry(d)
	card_state.text = Words.line(entry)
	card_mark.kind = _line_mark(entry)
	card_mark.visible = card_mark.kind != NeonMark.Kind.NONE
	var mark_width: float = card_mark.get_combined_minimum_size().x + card_mark.get_parent().get_theme_constant("separation")
	card_state.custom_minimum_size.x = CARD_STATE_W - mark_width if card_mark.visible else CARD_STATE_W
	_fill_card_dots(d)


func _fill_card_dots(d: Dictionary) -> void:
	card_dots.set("levels", int(orders_knobs.get("levels", 5)))
	card_dots.set("index", int(d.get("priority", orders_knobs.get("normal", 3))) - 1)


# --- the log -------------------------------------------------------------------------------

## The red X accompanies the explanation on a card or in a log line.
func _line_mark(entry: Dictionary) -> NeonMark.Kind:
	var key: String = entry.get("key", "")
	return NeonMark.kind_of(key) if key in [Log.IMPOSSIBLE, Log.REFUSED] else NeonMark.Kind.NONE


func _add_entry(e: Dictionary) -> void:
	e["time"] = _clock_text
	entries.append(e)
	var row := Kit.button(&"LogRow", Words.line(e))
	row.focus_mode = Control.FOCUS_NONE
	row.mouse_filter = Control.MOUSE_FILTER_PASS
	row.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	row.set_meta("entry", e)
	var content := Kit.content(row)
	content.add_theme_constant_override("separation", 10)
	var time := Kit.label(_clock_text, &"SmallTextLabel")
	time.name = "Time"
	time.vertical_alignment = VERTICAL_ALIGNMENT_TOP
	time.size_flags_vertical = Control.SIZE_SHRINK_BEGIN
	content.add_child(time)
	content.move_child(time, 0)
	var text_width := LOG_TEXT_W
	var kind := _line_mark(e)
	if kind != NeonMark.Kind.NONE:
		var mark := NeonMark.new()
		mark.name = "Mark"
		mark.kind = kind
		mark.mouse_filter = Control.MOUSE_FILTER_IGNORE
		mark.size_flags_vertical = Control.SIZE_SHRINK_CENTER
		content.add_child(mark)
		content.move_child(mark, 1)
		text_width -= mark.get_combined_minimum_size().x + content.get_theme_constant("separation")
	var text := Kit.button_text(row)
	text.autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
	text.size_flags_vertical = Control.SIZE_SHRINK_BEGIN
	text.custom_minimum_size = Vector2(text_width, 0)
	row.pressed.connect(_on_log_row.bind(e))
	log_rows.add_child(row)
	while entries.size() > LOG_MAX:
		entries.pop_front()
		var first := log_rows.get_child(0)
		log_rows.remove_child(first)
		first.queue_free()
	_sync_log_line()
	# Newest at the bottom: scroll there once the new rows are laid out.
	_log_scroll_frames = 3


## The folded log's line is the newest entry; in the open log the newest line is in ink.
func _sync_log_line() -> void:
	if log_line == null:
		return
	var e: Dictionary = entries.back() if not entries.is_empty() else {}
	(log_line.get_node("Margin/Row/Time") as Label).text = str(e.get("time", ""))
	(log_line.get_node("Margin/Row/Text") as Label).text = Words.line(e) if not e.is_empty() else ""
	var mark: NeonMark = log_line.get_node("Margin/Row/Mark")
	mark.kind = _line_mark(e)
	mark.visible = mark.kind != NeonMark.Kind.NONE
	var rows := log_rows.get_children().filter(func(r): return not r.is_queued_for_deletion())
	for i in rows.size():
		var t := Kit.button_text(rows[i])
		if t != null:
			t.set("look", &"SmallTextInk" if i == rows.size() - 1 else &"SmallText")


## A log line clicked: a colonist's line follows the colonist (and picks it: the table opens
## on it); any other moves the camera to the order's place.
func _on_log_row(e: Dictionary) -> void:
	if view == null:
		return
	var who := int(e.get("colonist", -1))
	if who >= 0 and e.get("key", "") in ["taken", Log.INTERRUPTED, Log.REFUSED]:
		view.follow(who)
		follow_requested.emit(who)
		pick_colonist(who)
		return
	var at = e.get("place")
	if at is Array:
		view.set_focus(Vector3(at[0], at[1], at[2]) / voxel_m)


# --- the rail and the table ----------------------------------------------------------------

## A row per colonist, in the colony's order; rows of colonists gone are dropped.
func _sync_rail() -> void:
	if rail_rows == null:
		return
	var seen := {}
	var order := 0
	for c in reply.get("colonists", []):
		var id := int(c.get("id", -1))
		seen[id] = true
		var row: BaseButton = _rows.get(id)
		if row == null:
			row = RowScene.instantiate()
			row.name = "Colonist_%d" % id
			row.pressed.connect(_on_row.bind(id))
			_rows[id] = row
			rail_rows.add_child(row)
		rail_rows.move_child(row, order)
		order += 1
	for id in _rows.keys():
		if not seen.has(id):
			rail_rows.remove_child(_rows[id])
			_rows[id].queue_free()
			_rows.erase(id)
	(rail.get_node("Margin/Clip/Table/Title/Count") as Label).text = str(_rows.size())
	_fill_rows()
	_layout()


## Fill every row for the table's mode: at rest id, job and mark; out, id, what it's doing,
## hunger, rest, fear and mark, with the picked colonist's row selected.
func _fill_rows() -> void:
	var head: Control = rail.get_node("Margin/Clip/Table/Header")
	(head.get_node("Doing") as Label).text = Words.TABLE["doing" if _table_mode else "job"]
	for k in ["Hunger", "Rest", "Fear"]:
		head.get_node(k).visible = _table_mode
	var hint: Control = rail.get_node("Margin/Clip/Table/Title/PageHint")
	hint.visible = not colonists_page_requested.get_connections().is_empty()
	for c in reply.get("colonists", []):
		var row: BaseButton = _rows.get(int(c.get("id", -1)))
		if row != null:
			_fill_row(row, c)


func _fill_row(row: BaseButton, c: Dictionary) -> void:
	var id := int(c.get("id", -1))
	var content := row.get_node("Content")
	(content.get_node("Id") as Label).text = str(id)
	var job := str(c.get("job", "")).replace("_", " ")
	# DIRT-PILE: at a pile, what it does there stands for its phase.
	var phase := str(c.get("phase", "")).replace("_", " ")
	if c.get("doing") != null:
		phase = Words.DOING.get(str(c["doing"]), str(c["doing"]))
	var doing := job
	if _table_mode and phase != "":
		doing = Words.BAR["job"].format({"job": job, "phase": phase})
	(content.get_node("Doing") as Label).text = doing
	for need in ["hunger", "rest", "fear"]:
		var dots: Control = content.get_node(need.capitalize())
		dots.visible = _table_mode
		dots.set("value", clampf(float(c.get(need, 0.0)), 0.0, 1.0))
	(content.get_node("Mark") as NeonMark).kind = NeonMark.kind_of(Log.colonist_state(c))
	row.set_pressed_no_signal(id == picked)


## A row clicked: follow the colonist (as the bar's chips did) and pick it; the picked row
## again folds the table.
func _on_row(id: int) -> void:
	if id == picked:
		pick_colonist(-1)
		return
	if view != null:
		view.follow(id)
	follow_requested.emit(id)
	pick_colonist(id)


func _sync_controls() -> void:
	if brush_button == null:
		return
	brush_button.set_pressed_no_signal(brush.armed)
	for tab in plan_rows:
		plan_rows[tab].set_pressed_no_signal(false)
	crafting_row.set_pressed_no_signal(window_open())
	brush_button.set("text", Words.HUD["brush_armed"] if brush.armed else Words.HUD["brush"])
	radius_label.text = Words.HUD["radius"].format({"r": brush.radius})
	radius_label.visible = brush.armed
	_sync_ring()


## TOP-BAR: the shell's top bar, whose foot the rail keeps under.
func set_top_bar(bar: Control) -> void:
	clock = bar
	_sync_clock()
	if is_inside_tree():
		_layout()


## The log's time stamp from the top bar's clock (kept when it has none yet).
func _sync_clock() -> void:
	if clock != null and is_instance_valid(clock) and str(clock.get("clock_text")) != "":
		_clock_text = clock.get("clock_text")


## The top bar's foot in HUD pixels; with no bar, where the bar's foot sits (EDGE + BAR_H).
func _bar_bottom() -> float:
	if clock == null or not is_instance_valid(clock) or not clock.is_inside_tree():
		return EDGE + BAR_H
	var r := clock.get_global_rect()
	return (get_global_transform().affine_inverse() * Vector2(r.position.x, r.end.y)).y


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


## Find the closest on-screen position clear of all visible frames and their brackets.
func _off_frames(at: Vector2, panel: Control, extra: Control) -> Vector2:
	var footprint := _frame_footprint(panel, panel.get_combined_minimum_size())
	var box_size := footprint.size
	var first := Vector2(8, 8)
	var last := size - box_size - first
	if last.x < first.x or last.y < first.y:
		return Vector2.INF
	var preferred := (at + footprint.position).clamp(first, last)
	var to_local := get_global_transform().affine_inverse()
	var obstacles: Array[Rect2] = []
	var xs: Array[float] = [preferred.x]
	var ys: Array[float] = [preferred.y]
	for f in [tools, clock, rail, log_box, log_line, dev_menu, extra] + _avoid:
		if f == null or not is_instance_valid(f) or not f.is_visible_in_tree():
			continue
		var r: Rect2 = to_local * f.get_global_transform() * _frame_footprint(f, f.size)
		r = r.grow(FRAME_GAP * 0.5)
		obstacles.append(r)
		xs.append(clampf(r.position.x - box_size.x, first.x, last.x))
		xs.append(clampf(r.end.x, first.x, last.x))
		ys.append(clampf(r.position.y - box_size.y, first.y, last.y))
		ys.append(clampf(r.end.y, first.y, last.y))
	# Any move away from the preferred point needs to clear an edge on one or both axes.
	var best := Vector2.INF
	var best_dist := INF
	for x in xs:
		for y in ys:
			var spot := Vector2(x, y)
			var distance := spot.distance_squared_to(preferred)
			if distance >= best_dist:
				continue
			var box := Rect2(spot, box_size)
			if obstacles.any(func(r: Rect2) -> bool: return r.intersects(box)):
				continue
			if distance == 0.0:
				return spot - footprint.position
			best = spot
			best_dist = distance
	return best - footprint.position


func _frame_footprint(panel: Control, panel_size: Vector2) -> Rect2:
	var rect := Rect2(Vector2.ZERO, panel_size)
	var skin := panel.get_theme_stylebox("panel")
	return skin._get_draw_rect(rect) if skin is StyleBoxNeonBrackets else rect


## Keep the card and the hover line off `panel` too (main.gd: the animal panel).
func avoid(panel: Control) -> void:
	if not _avoid.has(panel):
		_avoid.append(panel)


func _clamp_box(at: Vector2, box_size: Vector2) -> Vector2:
	return Vector2(clampf(at.x, 8.0, maxf(8.0, size.x - box_size.x - 8.0)),
		clampf(at.y, 8.0, maxf(8.0, size.y - box_size.y - 8.0)))
