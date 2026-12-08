extends Control
## The floating map editor (round 5, layout K).
## Session calls follow design/handoffs/map-editor-1a-contract-2026-10-24.md,
## design/handoffs/map-editor-2-contract-2026-10-24.md (water, life and checks) and
## design/handoffs/map-editor-3-contract-2026-10-24.md (brushes, undo, hand life, top-down).
## The development fake is selected only when the binding lacks any of METHODS.

signal back

const Kit := preload("res://ui/colony/colony_kit.gd")
const ToolRow := preload("res://ui/neon/tool_row.tscn")
const Arrows := preload("res://ui/neon/neon_arrows.gd")
const Progress := preload("res://ui/neon/neon_dot_progress.gd")
const NewWorld := preload("res://ui/new_world.gd")
const Fake := preload("res://tests/map_session_fake.gd")
const Brush := preload("res://ui/map_brush.gd")
const Bindings := preload("res://ui/colony/colony_bindings.gd")
const METHODS := ["map_blank", "map_generate", "map_save", "map_load", "map_state", "map_info", "map_list", "take_reply",
	"cancel", "map_add_water", "map_rebuild_water", "map_edit", "map_populate", "map_life_apply", "map_checks_run",
	"map_checks_cancel", "map_checks", "map_heightmap", "map_life_catalog", "map_life_entries", "map_life_pick"]
const TABS := ["Terrain", "Water", "Life", "Checks", "Map"]
const TOOLS := {"Terrain": ["Raise", "Lower", "Flatten", "Smooth", "Paint"],
	"Water": ["Hose", "Drain", "Spring"], "Life": ["Place", "Move", "Remove", "Den", "Cover"]}
## Water keys are from option K. The other stages use the plan view's number row.
const TOOL_KEYS := {"Terrain": "12345", "Water": "HJK", "Life": "12345"}
const TOOL_GLYPHS := {"Raise": "pile", "Lower": "dig", "Flatten": "floor", "Smooth": "fill",
	"Paint": "brush", "Hose": "hose", "Drain": "drain", "Spring": "spring", "Place": "build",
	"Move": "plan", "Remove": "blocked", "Den": "shelter", "Cover": "brush"}
## Held brush tools (map_brush.gd) and the sculpt kind each sends.
const BRUSH_TOOLS := {"Raise": "raise", "Lower": "lower", "Flatten": "flatten", "Smooth": "smooth", "Paint": "paint",
	"Cover": "cover"}
## Brush sizes offered (cells, sent as the step's radius), capped by sculpt.limits.radius_max.
const BRUSH_SIZES := [1, 2, 4, 8, 16]
## Strength multiples of sculpt.limits.strength_cells_s, as the hose offers multiples of hose_m3_s.
const STRENGTH_SCALES := [0.25, 0.5, 1.0, 2.0, 4.0]
const MATERIALS := ["soil", "rock"]
## Cover painted per stroke (life_cover's amount): a placeholder until the session gives a range.
const COVER_AMOUNT := 1.0
## The Life tab's entry list: rows per page, and the kind filters (map_life_entries' kind).
const LIFE_PAGE := 8
const LIFE_KINDS := [["", "All"], ["plant", "Plants"], ["animal", "Animals"], ["den", "Dens"], ["cover", "Cover"],
	["extra", "Extras"]]
## Water speeds and hose multiples offered (the hose's 1× is the session's hose_m3_s).
const SPEEDS := [0.25, 0.5, 1.0, 2.0, 4.0]
const HOSE_SCALES := [0.25, 0.5, 1.0, 2.0, 4.0]
const SUPPLIES := ["aquifer", "atmosphere", "core"]
const MODES := ["none", "automatic", "authored"]
## Face index (free_pick().face) → its outward normal, voxels.
const FACE_NORMALS := [Vector3i(0, 0, -1), Vector3i(0, 1, 0), Vector3i(0, 0, 1), Vector3i(-1, 0, 0),
	Vector3i(1, 0, 0), Vector3i(0, -1, 0)]
## Operations the shared Cancel stops (the binding's cancel()). A chunked undo or redo is
## committing from its start and has no Cancel (contract §3.5).
const CANCELLABLE := ["blank", "generate", "load", "add_water", "rebuild_water", "populate", "fill", "apply_life"]
const INPUTS_CHANGED := "Water inputs changed · Rebuild to apply them."
## The first line of every question before unsaved map work is dropped (ask_unsaved), the app
## Quit prompt's own first line (main.gd request_quit).
const UNSAVED_FIRST_LINE := "This map has unsaved changes.\n\n"
const GROUPS := [["errors", "Errors"], ["expectations", "Expectations"], ["removed", "Removed by edits"]]
## The unseen notices kept for the status line when the panel opens (the newest; the count
## still counts every one).
const NOTICE_KEEP := 10
## Check and lake rows wrap their text at this width (px) inside the panel.
const ROW_TEXT_WIDTH := 510
const THUMB := Vector2i(320, 180)
const FRAME_GAP := 34.0
const PAGE_HEIGHTS := {"Terrain": 560.0, "Water": 366.0, "Life": 560.0}
## The top-down view's largest picture (px) and its fetch interval floor (contract §6: a few a second).
const TOPDOWN_BOX := Vector2(820, 580)
const TOPDOWN_MIN_MS := 250
## The heatmap's gradient, low → high, in the game's palette (Wrysk 2026-10-25, "sure go ahead"):
## mid violet, electric cyan, magenta, the warm accent (design/art-direction/species-dossiers).
const HEATMAP_STOPS := [[0.0, Color("#3A1A7A")], [0.34, Color("#42C5F8")], [0.67, Color("#FF2AFC")],
	[1.0, Color("#FF9B50")]]
## Height bytes (u16 LE in RG8) → relief or heatmap colour; 0xFFFF (no solid) is transparent.
const TOPDOWN_SHADER := """
shader_type canvas_item;
uniform sampler2D heights : filter_nearest, repeat_enable;
uniform sampler2D heat : filter_linear, repeat_disable;
uniform float lo = 0.0;
uniform float hi = 1.0;
uniform bool heatmap = false;
float height_at(vec2 uv) {
	vec4 t = texture(heights, uv);
	return floor(t.r * 255.0 + 0.5) + 256.0 * floor(t.g * 255.0 + 0.5);
}
void fragment() {
	float h = height_at(UV);
	if (h >= 65535.0) {
		COLOR = vec4(0.0);
	} else {
		float k = clamp((h - lo) / max(hi - lo, 1.0), 0.0, 1.0);
		if (heatmap) {
			COLOR = vec4(texture(heat, vec2(k, 0.5)).rgb, 1.0);
		} else {
			vec2 px = 1.0 / vec2(textureSize(heights, 0));
			float dx = height_at(UV + vec2(px.x, 0.0)) - height_at(UV - vec2(px.x, 0.0));
			float dz = height_at(UV + vec2(0.0, px.y)) - height_at(UV - vec2(0.0, px.y));
			float shade = clamp(0.75 - 0.08 * (dx + dz), 0.35, 1.15);
			COLOR = vec4(vec3(0.18 + 0.62 * k) * shade, 1.0);
		}
	}
}
"""

var shell
var session
var view
var using_fake := false
var maps_root := ""
var tab := "Terrain"
var stage := "Terrain"
var sizes: Array = []
var terrains: Array = []  # the presets offered with the chosen size
var _all_terrains: Array = []  # every preset the catalog and the session offer
var ticket := -1
var operation := ""
var state := {}
var _previous_frame = null
var _message := ""
@onready var panel: PanelContainer = %Panel
@onready var pieces: HBoxContainer = %Pieces
@onready var stage_frame: PanelContainer = %StageFrame
@onready var brush_frame: PanelContainer = %BrushFrame
@onready var fold_frame: PanelContainer = %FoldFrame
var pages := {}
var _page_fades := {}
var _layout_queued := false
var tabs := {}
var panel_toggle: BaseButton
var size_choice: Control
var preset_choice: Control
var ground: LineEdit
var seed: LineEdit
var map_name: LineEdit
var blank_button: BaseButton
var generate_button: BaseButton
var save_button: BaseButton
var refresh_button: BaseButton
var load_rows: VBoxContainer
var progress: Control
var status_label: Label
var map_report: Label
var size_note: Label
@onready var stage_label: Label = %StageName
@onready var tool_row: VBoxContainer = %Tools
var preview: TextureRect
var preview_note: Control
@onready var canvas: Control = %Canvas
## The unseen notices the panel holds, oldest first: {text, kind, seen}, at most NOTICE_KEEP;
## a notice is retired once seen. 1a adds refusals of saves, loads and generations; the Checks
## work appends its errors with add_notice().
var notices: Array = []
## How many notices arrived unseen since the panel was last open (kept as they arrive).
var _unseen := 0
@onready var notice_badge: Label = %NoticeCount
@onready var notice_count: Label = %NoticeCount
var cancel_button: BaseButton
## The latest map_checks() (checkpoint 2).
var checks := {}
## What the rows in `checks` were fetched at (checks.rev and the revisions); "" fetches again.
var _checks_key := ""
## Edit and checks tickets awaiting their replies: ticket → op name.
var edit_tickets := {}
## The armed stage tool ("" none), whether the left button is down with it, the
## stroke number (contract: reserved for checkpoint 3's undo), and hose volume not yet sent.
var armed_tool := ""
var pouring := false
var stroke := 0
var _accrued_m3 := 0.0
## The run id the last "Run checks" reply named (-1 none yet): which background run it started.
var checks_run_id := -1
var _rows_key := ""
## The `checks` (and no_map) the Checks page last showed, so an unchanged frame skips it.
var _checks_drawn = null
var _checks_drawn_no_map := false
# Water tab
@onready var water_stage_label: Label = %WaterStage
@onready var water_tick_label: Label = %Tick
var add_water_button: BaseButton
var rebuild_button: BaseButton
@onready var rebuild_note: Label = %RebuildNote
var run_button: BaseButton
var speed_choice: Control
@onready var books_label: Label = %BooksText
var hose_choice: Control
var outlet_box: BaseButton
var spring_label: Label
var spring_rate: LineEdit
var supply_choice: Control
var spring_set_button: BaseButton
var spring_remove_button: BaseButton
var table_field: LineEdit
var table_button: BaseButton
var lake_field: LineEdit
var lake_button: BaseButton
var lake_rows: VBoxContainer
var lake_at: LineEdit
var lake_level: LineEdit
var lake_feed: LineEdit
var lake_sealed: BaseButton
var lake_add_button: BaseButton
var _lakes_key := ""
# Life tab
var life_stage_label: Label
var mode_choice: Control
var populate_button: BaseButton
var life_label: Label
# Life tab, checkpoint 3: the catalog picker, the selection, the entry list, Fill around / Replace
var catalog := {}
var picker_choice: Control
## The picker's rows in order: {code, display, kind ("animal" | "plant"), pack, flyer}.
var picker_rows: Array = []
var fill_button: BaseButton
var replace_button: BaseButton
var cover_clear_box: BaseButton
var selection_label: Label
## The entry picked for Move or a den move ({} none): map_life_pick's {id, kind, code, display, face}.
var selected := {}
var entry_kind_choice: Control
var entry_rows: VBoxContainer
var entry_page_label: Label
var entry_prev: BaseButton
var entry_next: BaseButton
var entry_offset := 0
var entry_total := 0
var _entries_key := ""
# Terrain tab, checkpoint 3: brush strength, paint material and depth, the top-down view
var strength_choice: Control
var material_choice: Control
var depth_choice: Control
@onready var brush_water_label: Label = %BrushWater
## Whether the developer lines show ([method set_dev_lines]).
var dev_lines := false
@onready var size_slider: Control = %SizeSlider
var brush := Brush.new()
var topdown_box: BaseButton
var heatmap_box: BaseButton
var topdown: PanelContainer
var topdown_rect: TextureRect
var topdown_note: Label
var topdown_image: Image
var topdown_ms := TOPDOWN_MIN_MS
var _topdown_t := -1
var _topdown_next_ms := 0
# Undo and redo in the brush frame
var undo_button: BaseButton
var redo_button: BaseButton
@onready var undo_note: Label = %UndoNote
# Checks tab
var checks_run_button: BaseButton
var checks_cancel_button: BaseButton
var checks_progress: Control
var checks_label: Label
var quick_label: Label
var check_rows: VBoxContainer


func _ready() -> void:
	_build()
	canvas.resized.connect(_queue_layout)
	for frame in [pieces, fold_frame]:
		frame.resized.connect(_queue_layout)
	%PanelStack.minimum_size_changed.connect(_queue_layout)
	visible = false


func setup(p_session, p_view) -> void:
	session = p_session
	view = p_view
	using_fake = not METHODS.all(func(method): return session.has_method(method))
	if using_fake:
		session = Fake.new()
	if maps_root == "":
		maps_root = ProjectSettings.globalize_path("user://maps")
	var catalog: Dictionary = NewWorld.read_catalog()
	# The contract accepts catalog ids; Custom needs dimensions and is a later checkpoint.
	sizes = catalog.get("sizes", []).filter(func(s): return not s.get("custom", false))
	var listed = p_session.query("presets", null)
	_all_terrains = NewWorld._offered(catalog.get("terrain", []), listed.get("terrain", []) if listed is Dictionary else [])
	size_choice.options = PackedStringArray(sizes.map(func(s): return s["label"]))
	for i in sizes.size():
		if sizes[i]["id"] == "w512":
			size_choice.index = i
	_fit_presets()
	preview.visible = using_fake
	preview_note.visible = using_fake
	brush.session = session
	brush.picker = view
	_load_catalog()
	_size_note()
	refresh()


func open() -> void:
	visible = true
	panel.visible = true
	%DevMenu.hide()
	dev_lines = false
	_message = ""
	notices.clear()
	_unseen = 0
	edit_tickets.clear()
	_rows_key = ""
	_checks_key = ""
	_lakes_key = ""
	_entries_key = ""
	_topdown_t = -1
	selected = {}
	if catalog.is_empty():
		_load_catalog()
	show_tab("Terrain")
	_sync_toggle()
	if view.has_method("set_free_camera"):
		view.set_free_camera(true)
	blank_button.grab_focus()
	refresh()


func leave() -> void:
	disarm()
	visible = false
	ticket = -1
	operation = ""
	edit_tickets.clear()
	if using_fake:
		session.close()


## Whether quitting now would lose map work (APP-QUIT): the session says the map has
## unsaved changes, or an edit, a brush step or a request that changes the map is still in
## flight (its result would be unsaved). Read fresh, not from the last frame's state.
func unsaved() -> bool:
	if session == null:
		return false
	var read = session.map_state_try() if session.has_method("map_state_try") else session.map_state()
	if read is Dictionary and not read.is_empty():
		state = read
	if state.get("dirty", false) or brush.working():
		return true
	if edit_tickets.values().any(func(op): return op != "checks_run"):
		return true
	return ticket >= 0 and not operation in ["save", "load"]


## Ask before an action drops unsaved map work (Wrysk 2026-11-30, design/ui/design-language.md, "Layout notes": "Map Editor
## unsaved-changes prompt"), in the app Quit prompt's words and dialog (main.gd request_quit).
## True when the action must not run now: the question is asked and confirming runs `action`, or
## a question is already open (one at a time, never stacked). False when nothing is unsaved, or
## without a shell (the editor scene by itself has no dialog): the action runs as before.
## Cancel leaves everything as it was and gives the focus back to the control that had it.
func ask_unsaved(question: String, ok_text: String, action: Callable) -> bool:
	if shell == null or shell.dialog == null:
		return false
	var dialog = shell.dialog
	if dialog.has_method("is_open") and dialog.is_open():
		return true
	if not unsaved():
		return false
	var focus := get_viewport().gui_get_focus_owner()
	dialog.ask(UNSAVED_FIRST_LINE + question, ok_text, func(_text): action.call(); return "")
	if focus != null and dialog.has_signal("visibility_changed"):
		dialog.visibility_changed.connect(func():
			if not dialog.visible and is_instance_valid(focus) and focus.is_visible_in_tree():
				focus.grab_focus(), CONNECT_ONE_SHOT)
	return true


func show_tab(which: String) -> void:
	if not which in TABS:
		return
	tab = which
	if TOOLS.has(which):
		if which != stage:
			disarm()
		stage = which
		_sync_tools()
	for key in pages:
		pages[key].visible = key == which
		tabs[key].set_pressed_no_signal(key == which)
	if which == "Map":
		list_maps()
	_queue_layout()


func toggle_panel() -> void:
	panel.visible = not panel.visible
	if panel.visible:
		_show_notices()
		refresh()
	_sync_toggle()
	_queue_layout()
	if panel.visible:
		tabs[tab].grab_focus()
	else:
		panel_toggle.grab_focus()


## The badge counts unseen notices plus the session's current check errors
## (map_state().checks.errors), which stay counted until the checks clear them.
func _sync_toggle() -> void:
	Kit.button_text(panel_toggle).text = " Hide panel " if panel.visible else " Show panel "
	var unseen := unseen_notices()
	var errors := check_errors()
	var stale := int(_water_state().get("stage") == "stale")
	var count := unseen + errors + stale
	notice_count.visible = count > 0 or not panel.visible
	%FoldRow.get_node("Divider").visible = notice_count.visible
	notice_count.text = "%d warning%s" % [count, "" if count == 1 else "s"]
	notice_badge.tooltip_text = "%d notice%s · %d check error%s" % [unseen, "" if unseen == 1 else "s",
		errors, "" if errors == 1 else "s"]
	if stale:
		notice_badge.tooltip_text += " · " + rebuild_note.text


func check_errors() -> int:
	var c = state.get("checks")
	return _int(c.get("errors", 0)) if c is Dictionary else 0


## Add a notice to the panel's list. Shown at once while the panel is open; otherwise
## the hide/show button carries a badge until the panel opens.
func add_notice(text: String, kind := "refusal") -> void:
	if not panel.visible:
		_unseen += 1
		notices.append({"text": text, "kind": kind, "seen": false})
		if notices.size() > NOTICE_KEEP:
			notices.pop_front()
	_sync_toggle()


func unseen_notices() -> int:
	return _unseen


## Opening the panel shows what it held unseen in the status line, retires it and clears the badge.
func _show_notices() -> void:
	if not notices.is_empty():
		_message = "\n".join(notices.map(func(n): return n["text"]))
	notices.clear()
	_unseen = 0


func _process(delta: float) -> void:
	if visible and session != null:
		if using_fake:
			session.advance(delta)
		pour(delta)
		brush_tick(delta)
		refresh()


func _shortcut_press(event: InputEvent) -> bool:
	if not is_visible_in_tree() or not event is InputEventKey or not event.pressed or event.echo:
		return false
	var focus := get_viewport().gui_get_focus_owner()
	if focus is LineEdit or focus is TextEdit:
		return false
	if shell != null and shell.dialog != null and shell.dialog.has_method("is_open") and shell.dialog.is_open():
		return false
	return true


## Handle plain Tab before Godot uses it for focus traversal, unless a text field owns focus.
func _input(event: InputEvent) -> void:
	if not _shortcut_press(event):
		return
	if event.is_command_or_control_pressed() or event.alt_pressed or event.shift_pressed or event.meta_pressed:
		return
	if event.keycode == KEY_TAB:
		toggle_panel()
	elif event.keycode == KEY_Z and not undo_button.disabled:
		undo()
	elif event.keycode == KEY_Y and not redo_button.disabled:
		redo()
	elif stage == "Water" and event.keycode == KEY_R and not rebuild_button.disabled:
		rebuild_water()
	elif stage == "Water" and event.keycode == KEY_P and not run_button.disabled:
		toggle_run()
	else:
		var key := OS.get_keycode_string(event.keycode)
		var index: int = TOOL_KEYS[stage].find(key)
		if key.length() != 1 or index < 0 or not tools_enabled():
			return
		var tool: String = TOOLS[stage][index]
		if armed_tool == tool:
			disarm()
		else:
			arm(tool)
	get_viewport().set_input_as_handled()


## Ctrl+Z undoes, Ctrl+Shift+Z redoes (contract §6; default keys, Wrysk's to veto). A focused
## text field keeps its own undo: it takes the keys before they are unhandled.
func _unhandled_key_input(event: InputEvent) -> void:
	if not _shortcut_press(event):
		return
	if history_key(event):
		get_viewport().set_input_as_handled()
	elif Bindings.is_key("dev_menu", event):
		set_dev_lines(not dev_lines)
		get_viewport().set_input_as_handled()


## The developer lines (the water's tick and file, the brush-water mode): hidden unless the dev
## key (the colony dev menu's, backquote) shows them (Wrysk 2026-10-25: dev text only in dev mode).
func set_dev_lines(on: bool) -> void:
	dev_lines = on
	%DevMenu.visible = on
	refresh()


func history_key(event: InputEvent) -> bool:
	if not (event is InputEventKey and event.pressed and not event.echo):
		return false
	if event.keycode != KEY_Z or not event.is_command_or_control_pressed():
		return false
	if event.shift_pressed:
		redo()
	else:
		undo()
	return true


func refresh() -> void:
	if session == null:
		return
	_read_session()
	if ticket >= 0:
		var answer: Dictionary = session.take_reply(ticket)
		if answer.get("state") != "pending":
			ticket = -1
			var reply: Dictionary = answer.get("reply", {})
			if answer.get("state") == "lost":
				_message = "Map request lost: " + str(answer.get("why", "unknown"))
				add_notice(_message, "lost")
			elif reply.has("error") or not reply.get("ok", false):
				_message = _refusal_text(reply)
				add_notice(_message)
			else:
				_message = _done_text(operation, reply)
				if operation in ["blank", "generate", "load"]:
					selected = {}
					entry_offset = 0
					var info: Dictionary = reply.get("map", {})
					map_name.text = str(info.get("name", ""))
					if view.has_method("set_free_camera"):
						view.set_free_camera(true)
					if view.has_method("frame_map"):
						view.frame_map(info)
					else:
						view.reset_framing()
				if tab == "Map":
					list_maps()
			operation = ""
	_take_edits()
	var working := _working()
	progress.get_parent().visible = working
	progress.visible = working
	progress.value = float(state.get("progress", 0.0))
	cancel_button.visible = working and (operation in CANCELLABLE or str(state.get("op", "")) in CANCELLABLE)
	status_label.text = str(state.get("label", "Working…")) if working else _message
	if state.get("state") == "failed" and _message == "":
		var error = state.get("error")
		status_label.text = str(error) if error is String and error != "" else "Map request failed."
	var info := _current_map()
	if status_label.text == "":
		status_label.text = "Create or load a dry map." if info.is_empty() else _summary()
	# The Water page already shows its normal state and the stale-input warning.
	var repeats_water_state: bool = _message.is_empty() or (_message == INPUTS_CHANGED
		and _water_state().get("stage") == "stale")
	status_label.get_parent().visible = tab != "Water" or working or not repeats_water_state or state.get("state") == "failed"
	map_report.text = "No map yet."
	if not info.is_empty():
		map_report.text = "%d × %d × %d cells · %s\n%s" % [info.get("width", 0), info.get("height", 0),
			info.get("depth", 0), info.get("topology", ""), "Unsaved changes" if state.get("dirty", false) else "Saved"]
	blank_button.disabled = working or sizes.is_empty()
	generate_button.disabled = working or sizes.is_empty() or terrains.is_empty()
	save_button.disabled = working or info.is_empty() or not _view_ready()
	refresh_button.disabled = working
	size_choice.disabled = working
	preset_choice.disabled = working
	ground.editable = not working
	seed.editable = not working
	map_name.editable = not working
	for row in load_rows.get_children():
		row.disabled = working or row.has_meta("error")
	_refresh_water(working, info.is_empty())
	_refresh_life(working, info.is_empty())
	_refresh_checks(info.is_empty())
	_refresh_brush(working, info.is_empty())
	_refresh_undo(working, info.is_empty())
	_refresh_topdown(info.is_empty())
	_sync_tool_state()
	_sync_toggle()


## The frame's reads never wait for the sim (review 2026-11-26, finding 5): while its command
## point holds the editor (the heightmap rebuild, a chunked undo) map_state_try gives nothing
## and the last state stands until a later frame reads again. The check rows are fetched only
## while the Checks page shows, and then only when checks.rev or the revisions moved.
func _read_session() -> void:
	var read = session.map_state_try() if session.has_method("map_state_try") else session.map_state()
	if read is Dictionary and not read.is_empty():
		state = read
	if not session.has_method("map_checks"):
		checks = {}
		return
	if not (panel.visible and tab == "Checks"):
		_checks_key = ""
		return
	var summary = state.get("checks")
	var rev = summary.get("rev") if summary is Dictionary else null
	var key := "" if rev == null else "%s|%s" % [str(rev), str(state.get("revisions"))]
	if key != "" and key == _checks_key:
		return
	var got = session.map_checks_try() if session.has_method("map_checks_try") else session.map_checks()
	if got is Dictionary and not got.is_empty():
		checks = got
		_checks_key = key


func _refusal_text(reply: Dictionary) -> String:
	var text := str(reply.get("error", "Map request refused."))
	var refused = reply.get("refused")
	if refused is Array and not refused.is_empty():
		text += "\n" + "\n".join(refused.map(func(r): return str(r)))
	return text


func _done_text(op: String, reply: Dictionary) -> String:
	match op:
		"save":
			return "Saved."
		"add_water":
			return "Water added."
		"rebuild_water":
			return "Water rebuilt."
		"populate", "fill":
			var placed: Dictionary = reply.get("placed", {})
			return "%s: %d plants · %d animals · %d dens." % ["Filled around" if op == "fill" else "Populated",
				placed.get("plants", 0), placed.get("animals", 0), placed.get("dens", 0)]
		"apply_life":
			return "Life re-applied: %d placed." % _int(reply.get("applied", 0))
	return "Dry map ready."


## The status line when nothing is working: the water's stage and run state.
func _summary() -> String:
	var water := _water_state()
	match str(water.get("stage", "dry")):
		"live":
			return "Water live · " + ("running %s×" % _num(water.get("speed", 1.0)) if water.get("running", false) else "paused")
		"stale":
			return "Water out of date · Rebuild offered · " + ("running" if water.get("running", false) else "paused")
		"preparing":
			return "Preparing water…"
	return "Dry map · paused"


## The installed map's summary; the session reports none as null.
func _current_map() -> Dictionary:
	var info = state.get("map")
	return info if info is Dictionary else {}


func _working() -> bool:
	return ticket >= 0 or state.get("state") == "working"


func _begin(method: String, args: Array, op: String) -> void:
	if _working():
		return
	if op in ["blank", "generate", "load"]:
		_previous_frame = view.get("frame_generation") if not using_fake else null
	_message = ""
	operation = op
	ticket = int(session.callv(method, args))
	if ticket < 0:
		_message = "Map request could not be sent."
	refresh()


## Blank and Generate replace the map: with unsaved work they ask first (ask_unsaved), after the
## form is checked, so a refused form never asks and a cancelled question changes nothing.
func blank(confirmed := false) -> void:
	if _working() or sizes.is_empty():
		return
	var spec := {"size": sizes[size_choice.index]["id"], "kind": "flat"}
	if ground.text.strip_edges() != "":
		if not ground.text.is_valid_float() or not is_finite(ground.text.to_float()):
			_message = "Ground height must be a number in metres."
			refresh()
			return
		spec["ground_m"] = ground.text.to_float()
	if not confirmed and ask_unsaved("Start a blank map without saving?", "Blank without saving", blank.bind(true)):
		return
	_begin("map_blank", [spec], "blank")


func generate(confirmed := false) -> void:
	if _working() or sizes.is_empty() or terrains.is_empty():
		return
	var text := seed.text.strip_edges()
	if text != "" and (not text.is_valid_int() or text.begins_with("-") or text.to_int() < 0 or str(text.to_int()) != text):
		_message = "Seed must be a whole number from 0 to 9223372036854775807."
		refresh()
		return
	# Asked before an empty seed is filled in, so Cancel leaves the field as it was.
	if not confirmed and ask_unsaved("Generate a new map without saving?", "Generate without saving", generate.bind(true)):
		return
	if text == "":
		text = str(randi())
		seed.text = text
	_begin("map_generate", [{"size": sizes[size_choice.index]["id"],
		"preset": terrains[preset_choice.index]["name"], "seed": text.to_int()}], "generate")


## Load replaces the map (the one already open too, back to its saved state): with unsaved work
## it asks first.
func load_map(dir: String, title: String, confirmed := false) -> void:
	if _working():
		return
	if not confirmed and ask_unsaved("Load \"%s\" without saving?" % title, "Load without saving",
			load_map.bind(dir, title, true)):
		return
	_begin("map_load", [dir], "load")


func save_map(confirmed := false) -> void:
	if _working() or _current_map().is_empty():
		return
	var name_text := map_name.text.strip_edges()
	var paths := preload("res://ui/saves.gd").new(maps_root)
	var problem: String = paths.name_problem(name_text)
	if problem != "":
		_message = problem
		refresh()
		return
	var dir: String = maps_root.path_join(name_text)
	if not confirmed and shell != null and (DirAccess.dir_exists_absolute(dir) or session.map_list(maps_root).any(
			func(info): return info.get("name") == name_text)):
		shell.dialog.ask("Replace map \"%s\"?" % name_text, "Replace", func(_text): save_map(true); return "")
		return
	if not _view_ready():
		_message = "Waiting for the map view before saving."
		refresh()
		return
	var image: Image = view.capture(THUMB)
	if image == null or image.is_empty():
		_message = "The map view could not be captured."
		refresh()
		return
	_begin("map_save", [dir, name_text, image.save_png_to_buffer()], "save")


func _view_ready() -> bool:
	if using_fake:
		return true
	if view.has_method("map_framing_ready") and not view.map_framing_ready():
		return false
	var generation = view.get("frame_generation")
	return bool(view.get("lighting_ready")) and generation != null and int(generation) >= 0 \
		and (_previous_frame == null or generation != _previous_frame)


# --- Checkpoint 2: water, life and checks ---------------------------------------------------

func _water_state() -> Dictionary:
	var w = state.get("water")
	return w if w is Dictionary else {"stage": "dry"}


func _life_state() -> Dictionary:
	var l = state.get("life")
	return l if l is Dictionary else {"mode": "none"}


func _wet() -> bool:
	return str(_water_state().get("stage", "dry")) in ["live", "stale"]


## Send one map_edit; its reply is taken by _take_edits().
func edit(cmd: Dictionary) -> void:
	if session == null or _current_map().is_empty():
		return
	var t := int(session.map_edit(cmd))
	if t < 0:
		_message = "Map edit could not be sent."
		return
	edit_tickets[t] = str(cmd.get("op", ""))


func _take_edits() -> void:
	for t in edit_tickets.keys():
		var answer: Dictionary = session.take_reply(t)
		if answer.get("state") == "pending":
			continue
		var op: String = edit_tickets[t]
		edit_tickets.erase(t)
		var reply: Dictionary = answer.get("reply", {})
		if answer.get("state") == "lost":
			_message = "Map edit lost: " + str(answer.get("why", "unknown"))
			add_notice(_message, "lost")
		elif reply.has("error") or not reply.get("ok", false):
			_message = _refusal_text(reply)
			add_notice(_message)
			if op in ["hose", "drain"]:
				pouring = false
		elif op in ["water_table", "lake_level", "raised_lake"] and reply.get("stale", false):
			_message = INPUTS_CHANGED
		elif op == "checks_run":
			checks_run_id = _int(reply.get("run", -1))
		elif op in ["undo", "redo", "life_place", "life_remove", "life_move", "life_den"]:
			_message = life_done_text(op, reply)
			if op in ["life_remove", "life_move", "life_den", "undo", "redo"]:
				selected = {}


## The status line after a hand-life op or an undo (checkpoint 3). Names come from the
## replies' display fields, never their codes.
static func life_done_text(op: String, reply: Dictionary) -> String:
	match op:
		"undo", "redo":
			var text := "%s %s." % ["Undid" if op == "undo" else "Redid", str(reply.get("label", ""))]
			var refused: Array = reply.get("refused", []) if reply.get("refused") is Array else []
			if not refused.is_empty():
				text += " %d could not be restored." % refused.size()
			var removed: Array = reply.get("removed", []) if reply.get("removed") is Array else []
			if not removed.is_empty():
				text += " %d removed." % removed.size()
			return text
		"life_place":
			var entry: Dictionary = reply.get("entry", {}) if reply.get("entry") is Dictionary else {}
			return "Placed #%d %s · mode %s." % [_int(reply.get("id", 0)), str(entry.get("display", "")), str(reply.get("mode", ""))]
		"life_remove":
			var gone: Array = reply.get("removed", []) if reply.get("removed") is Array else []
			return "Removed %s." % (", ".join(gone.map(func(g): return "#%d %s" % [_int(g.get("id", 0)), str(g.get("display", ""))]))
				if gone.size() <= 3 else "%d entries" % gone.size())
		"life_move":
			return "Moved #%d." % _int(reply.get("id", 0))
		"life_den":
			var den: Dictionary = reply.get("den", {}) if reply.get("den") is Dictionary else {}
			var members: Array = reply.get("members", []) if reply.get("members") is Array else []
			return "Den #%d at %s · %d members." % [_int(den.get("id", 0)), _at_text(den.get("face", [])), members.size()]
	return ""


static func _at_text(at) -> String:
	return ", ".join(at.map(func(v): return str(v))) if at is Array else ""


func add_water() -> void:
	if _current_map().is_empty() or _wet():
		return
	_begin("map_add_water", [{}], "add_water")


func rebuild_water() -> void:
	if not _wet():
		return
	_begin("map_rebuild_water", [], "rebuild_water")


func toggle_run() -> void:
	var water := _water_state()
	edit({"op": "water_run", "running": not water.get("running", false), "speed": SPEEDS[speed_choice.index]})


func _speed_changed(_index: int) -> void:
	var water := _water_state()
	if water.get("running", false):
		edit({"op": "water_run", "running": true, "speed": SPEEDS[speed_choice.index]})


func set_outlet(open_now: bool) -> void:
	var outlet = _water_state().get("outlet")
	if outlet is Dictionary and bool(outlet.get("open", false)) == open_now:
		return  # MAP-2-FIX: no edit that can change nothing
	edit({"op": "outlet", "open": open_now})


func set_water_table() -> void:
	var text := table_field.text.strip_edges()
	if not text.is_valid_float() or not is_finite(text.to_float()):
		_message = "Water table must be a head in metres."
		return
	edit({"op": "water_table", "head_m": text.to_float()})


func set_lake_level() -> void:
	var text := lake_field.text.strip_edges()
	if text == "":
		edit({"op": "lake_level", "y": null})
	elif text.is_valid_int():
		edit({"op": "lake_level", "y": text.to_int()})
	else:
		_message = "Lake level must be a whole cell height, or empty for none."


## "x, y, z" (commas or spaces) → [x, y, z], or [] when malformed.
static func parse_cell(text: String) -> Array:
	var parts := text.replace(",", " ").split(" ", false)
	if parts.size() != 3:
		return []
	var out: Array = []
	for part in parts:
		if not part.is_valid_int():
			return []
		out.append(part.to_int())
	return out


func add_raised_lake() -> void:
	var at := parse_cell(lake_at.text)
	if at.is_empty():
		_message = "Raised lake needs a cell: x, y, z."
		return
	if not lake_level.text.strip_edges().is_valid_int():
		_message = "Raised lake level must be a whole cell height."
		return
	var feed := 0.0
	if lake_feed.text.strip_edges() != "":
		if not lake_feed.text.strip_edges().is_valid_float():
			_message = "Raised lake feed must be m³/s."
			return
		feed = lake_feed.text.strip_edges().to_float()
	edit({"op": "raised_lake", "action": "add", "at": at, "level_y": lake_level.text.strip_edges().to_int(),
		"sealed": lake_sealed.button_pressed, "feed_m3_per_s": feed})


func remove_raised_lake(at: Array) -> void:
	edit({"op": "raised_lake", "action": "remove", "at": at})


## The spring's rate and supply as the Water tab's fields hold them; {} for a bad rate.
func _spring_fields() -> Dictionary:
	var out := {"supply": SUPPLIES[supply_choice.index]}
	var text := spring_rate.text.strip_edges()
	if text != "":
		if not text.is_valid_float() or text.to_float() < 0.0:
			_message = "Spring rate must be m³/s, zero or more."
			return {}
		out["rate_m3_s"] = text.to_float()
	return out


func set_spring_params() -> void:
	var spring = _water_state().get("spring")
	if not spring is Dictionary:
		return
	var fields := _spring_fields()
	if fields.is_empty():
		return
	if str(fields["supply"]) == str(spring.get("supply", "")) and (not fields.has("rate_m3_s")
			or is_equal_approx(float(fields["rate_m3_s"]), float(spring.get("rate_m3_s", -1.0)))):
		return  # MAP-2-FIX: the spring as it stands; no edit that can change nothing
	fields.merge({"op": "spring", "at": spring["at"]}, true)
	edit(fields)


func remove_spring() -> void:
	edit({"op": "spring", "at": null})


## Populate on a lifeless map; with life already here the Life tab offers Fill around (the
## entries kept, the table filled round them) and Replace, which asks first (contract §4.2).
func populate(confirmed := false) -> void:
	if _working() or not _wet():
		return
	var count := entry_count()
	if count > 0 and not confirmed:
		if shell == null:
			_message = "Populate replaces the life already here; no dialog is available to confirm it."
		else:
			shell.dialog.ask("This map already has life (%d entries). Replace removes all of it." % count, "Replace",
				func(_text): populate(true); return "")
		return
	_begin("map_populate", [{"replace": true} if count > 0 else {}], "populate")


func fill_around() -> void:
	if _working() or not _wet() or entry_count() == 0:
		return
	_begin("map_populate", [{"fill": true}], "fill")


func entry_count() -> int:
	var entries = _life_state().get("entries", {})
	var count := 0
	if entries is Dictionary:
		for key in entries:
			count += _int(entries[key])
	return count


func _mode_changed(index: int) -> void:
	edit({"op": "life_mode", "mode": MODES[index]})


func run_checks() -> void:
	if _current_map().is_empty() or not session.has_method("map_checks_run"):
		return
	var t := int(session.map_checks_run())
	if t >= 0:
		edit_tickets[t] = "checks_run"


func cancel_checks() -> void:
	if session.has_method("map_checks_cancel"):
		session.map_checks_cancel()


func cancel_operation() -> void:
	if _working() and session.has_method("cancel"):
		session.cancel()


## Fly the free camera to a check row's place (voxels).
func fly_to(at: Array) -> void:
	if at.size() != 3:
		return
	var p := Vector3(float(at[0]), float(at[1]), float(at[2]))
	if view.has_method("set_focus"):
		view.set_focus(p)
	elif view.has_method("free_set_focus"):
		view.free_set_focus(p)


# --- stage tools ----------------------------------------------------------------

## Whether the tool row's tools act, per stage: Terrain needs a map not preparing its water
## (sculpting a dry map is the main case); Water and Life need water. Nothing acts while an
## operation or a chunked undo works.
func tools_enabled() -> bool:
	return stage_tools_enabled(stage)


func stage_tools_enabled(which: String) -> bool:
	if _working() or _current_map().is_empty() or _undo_state().get("working", false):
		return false
	match which:
		"Terrain":
			return str(_water_state().get("stage", "dry")) != "preparing"
		"Water", "Life":
			return _wet()
	return false


## Why a stage's tools are off, for their tooltips.
func _tools_off_why(which: String) -> String:
	if _current_map().is_empty():
		return "create or load a map first"
	if _working() or _undo_state().get("working", false):
		return "the map is busy"
	return "add water first" if which != "Terrain" else "the water is being prepared"


func arm(title: String) -> void:
	if not title in TOOLS[stage] or not tools_enabled():
		disarm()
		return
	brush.cancel()
	armed_tool = title
	pouring = false
	_accrued_m3 = 0.0
	if not title in ["Move", "Den"]:
		selected = {}
	if view != null:
		view.set("tool", self)
	_sync_tool_state()


func disarm() -> void:
	armed_tool = ""
	pouring = false
	_accrued_m3 = 0.0
	brush.cancel()
	selected = {}
	if view != null and view.get("tool") == self:
		view.set("tool", null)
	_sync_tool_state()


## The world view's tool contract: an armed tool takes the left button.
func tool_input(event: InputEvent) -> bool:
	if armed_tool == "" or not tools_enabled():
		return false
	if event is InputEventMouseButton and event.button_index == MOUSE_BUTTON_LEFT:
		if event.pressed:
			stroke += 1
			if BRUSH_TOOLS.has(armed_tool):
				press_brush()
			else:
				match armed_tool:
					"Spring":
						place_spring()
					"Place":
						place_at_pick()
					"Remove":
						remove_at_pick()
					"Move":
						move_at_pick()
					"Den":
						den_at_pick()
					_:
						pouring = true
						_accrued_m3 = 0.0
		else:
			pouring = false
			if BRUSH_TOOLS.has(armed_tool):
				brush.release()
				_take_brush()
		return true
	return false


func tool_key(_event: InputEventKey) -> bool:
	return false


# --- checkpoint 3: the held brush --------------------------------------------------------------

## The stroke's op as the Terrain and Life tabs set it now (map_brush.gd's `spec`).
func brush_spec(tool: String) -> Dictionary:
	match BRUSH_TOOLS.get(tool, ""):
		"paint":
			return {"op": "paint", "material": MATERIALS[material_choice.index], "depth": depth_choice.index + 1}
		"cover":
			var row := picked_row()
			return {"op": "life_cover", "code": str(row.get("code", "")), "amount": COVER_AMOUNT,
				"clear": cover_clear_box.button_pressed}
		"":
			return {}
	return {"op": "sculpt", "kind": BRUSH_TOOLS[tool], "strength": brush_strength()}


## Cells per second: the session's strength_cells_s times the chosen multiple.
func brush_strength() -> float:
	return float(_limits().get("strength_cells_s", 0.0)) * STRENGTH_SCALES[strength_choice.index]


func brush_radius() -> int:
	return int(_sizes_offered()[clampi(size_slider.index, 0, _sizes_offered().size() - 1)])


func _sizes_offered() -> Array:
	var cap := _int(_limits().get("radius_max", BRUSH_SIZES[-1]))
	var sizes: Array = BRUSH_SIZES.filter(func(r): return r <= cap)
	return sizes if not sizes.is_empty() else [BRUSH_SIZES[0]]


func press_brush() -> void:
	var spec := brush_spec(armed_tool)
	if spec.get("op") == "life_cover" and str(spec.get("code", "")) == "":
		_message = "Choose a plant in the Life tab to paint cover with."
		return
	var limits := _limits()
	brush.radius = brush_radius()
	if limits.has("max_dt_s"):
		brush.max_dt_s = float(limits["max_dt_s"])
	if limits.has("max_samples_per_step"):
		brush.max_samples = _int(limits["max_samples_per_step"])
	brush.press(spec, stroke)


## Each poll while a brush tool is armed: sample the cursor while held, send the next step
## when none is in flight, and take what landed (contract §1.3).
func brush_tick(delta: float) -> void:
	if not BRUSH_TOOLS.has(armed_tool):
		return
	if not tools_enabled():
		brush.cancel()
	brush.sample()
	brush.poll(delta)
	_take_brush()


func _take_brush() -> void:
	for o in brush.take_outcomes():
		match o["key"]:
			"refused":
				_message = _refusal_text(o["reply"] if o["reply"] is Dictionary else {})
				add_notice(_message)
			"lost":
				_message = "Brush step lost: " + str(o["why"])
				add_notice(_message, "lost")
			"landed":
				var reply: Dictionary = o["reply"]
				var removed: Array = reply.get("removed", []) if reply.get("removed") is Array else []
				if not removed.is_empty():
					_message = "The %s stroke removed %d: %s" % [str(o["cmd"].get("kind", o["cmd"].get("op", ""))),
						removed.size(), ", ".join(removed.slice(0, 3).map(func(r): return str(r.get("display", ""))))]


# --- checkpoint 3: hand life ----------------------------------------------------------------

## The picker's row: {code, display, kind, pack, flyer} ({} without a catalog).
func picked_row() -> Dictionary:
	if picker_rows.is_empty():
		return {}
	return picker_rows[clampi(picker_choice.index, 0, picker_rows.size() - 1)]


func _load_catalog() -> void:
	catalog = session.map_life_catalog() if session != null and session.has_method("map_life_catalog") else {}
	picker_rows = []
	for row in catalog.get("lineages", []):
		picker_rows.append({"code": str(row.get("code", "")), "display": str(row.get("display", "")), "kind": "animal",
			"pack": bool(row.get("pack", false)), "flyer": bool(row.get("flyer", false))})
	for row in catalog.get("species", []):
		picker_rows.append({"code": str(row.get("code", "")), "display": str(row.get("display", "")), "kind": "plant",
			"pack": false, "flyer": false})
	if picker_choice != null:
		# Display names only: the code identifier never reaches the screen.
		picker_choice.options = PackedStringArray(picker_rows.map(func(r): return "%s · %s" % [r["display"],
			"plant" if r["kind"] == "plant" else ("pack" if r["pack"] else "animal")])) if not picker_rows.is_empty() \
			else PackedStringArray(["No catalog"])


## The support face under the cursor ([] at the sky): free_pick().cell.
func _face_cell() -> Array:
	if view == null or not view.has_method("free_pick"):
		return []
	var pick: Dictionary = view.free_pick()
	if not pick.has("cell") or pick.get("sky", false):
		return []
	var cell: Vector3i = pick["cell"]
	return [cell.x, cell.y, cell.z]


func _picked_entry() -> Dictionary:
	if view == null or not view.has_method("free_pick") or not session.has_method("map_life_pick"):
		return {}
	var found = session.map_life_pick(view.free_pick())
	return found if found is Dictionary else {}


func place_at_pick() -> void:
	var row := picked_row()
	var face := _face_cell()
	if row.is_empty() or face.is_empty():
		_message = "Choose a species and point at the ground to place it."
		return
	edit({"op": "life_place", "kind": row["kind"], "code": row["code"], "at": {"face": face}})


func remove_at_pick() -> void:
	var found := _picked_entry()
	if found.is_empty():
		_message = "Nothing placed here to remove."
		return
	edit({"op": "life_remove", "id": _int(found.get("id"))})


## Move: the first click picks an entry (or the list's selection stands), the next places it.
func move_at_pick() -> void:
	if selected.is_empty():
		var found := _picked_entry()
		if found.is_empty():
			_message = "Pick something placed to move it."
			return
		select_entry(found)
		return
	var face := _face_cell()
	if face.is_empty():
		_message = "Point at the ground to move #%d there." % _int(selected.get("id"))
		return
	if str(selected.get("kind", "")) == "den":
		edit({"op": "life_den", "pack": _int(selected.get("id")), "face": face})
	else:
		edit({"op": "life_move", "id": _int(selected.get("id")), "at": {"face": face}})


## Den: a click on a den picks it to move; with a den picked the next click moves it;
## otherwise the click designates a new den for the picker's pack lineage (or the catalog's
## first pack lineage when a non-pack one is chosen).
func den_at_pick() -> void:
	var face := _face_cell()
	if face.is_empty():
		_message = "Point at the ground to designate a den."
		return
	if not selected.is_empty() and str(selected.get("kind", "")) == "den":
		edit({"op": "life_den", "pack": _int(selected.get("id")), "face": face})
		return
	var found := _picked_entry()
	if str(found.get("kind", "")) == "den":
		select_entry(found)
		return
	var row := picked_row()
	if not row.get("pack", false):
		var packs: Array = picker_rows.filter(func(r): return r["pack"])
		row = packs[0] if not packs.is_empty() else {}
	if row.is_empty():
		_message = "The catalog has no pack lineage to found a den for."
		return
	edit({"op": "life_den", "code": row["code"], "face": face})


func select_entry(entry: Dictionary) -> void:
	selected = entry.duplicate(true)
	_message = "Picked #%d %s · click a new spot to move it." % [_int(selected.get("id")), str(selected.get("display", ""))]


# --- checkpoint 3: undo and redo ------------------------------------------------------------

func _undo_state() -> Dictionary:
	var u = state.get("undo")
	return u if u is Dictionary else {}


func _sculpt_state() -> Dictionary:
	var c = state.get("sculpt")
	return c if c is Dictionary else {}


func _limits() -> Dictionary:
	var l = _sculpt_state().get("limits")
	return l if l is Dictionary else {}


func undo() -> void:
	var u := _undo_state()
	if _working() or u.get("working", false) or not u.get("can_undo", false):
		return
	edit({"op": "undo"})


func redo() -> void:
	var u := _undo_state()
	if _working() or u.get("working", false) or not u.get("can_redo", false):
		return
	edit({"op": "redo"})


## The history note under Undo and Redo: what Undo would undo, why the history is empty,
## the trimmed count, or a chunked undo's progress.
static func undo_text(u: Dictionary, progress: float) -> String:
	if u.get("working", false):
		return "Undoing · %d%%" % int(round(progress * 100.0))
	var parts: Array = []
	if u.get("can_undo", false):
		parts.append("Undo %s" % str(u.get("undo_label", "")))
	elif str(u.get("undo_label", "")) != "":
		parts.append(str(u["undo_label"]))
	else:
		parts.append("Nothing to undo")
	if u.get("can_redo", false):
		parts.append("redo %s" % str(u.get("redo_label", "")))
	var trimmed := _int(u.get("trimmed", 0))
	if trimmed > 0:
		parts.append("%d oldest dropped" % trimmed)
	return " · ".join(parts)


## The hose or drain rate, m³/s: the session's hose_m3_s times the chosen multiple.
func hose_rate() -> float:
	return float(_water_state().get("hose_m3_s", 0.0)) * HOSE_SCALES[hose_choice.index]


## Whether a hose or drain send is still waiting for its reply.
func pour_in_flight() -> bool:
	return edit_tickets.values().any(func(op): return op in ["hose", "drain"])


## Each poll while the hose or drain is held: send the volume accrued since the last send at
## the void cell under the cursor (free_pick().cell plus the normal of its face). One send
## waits for its reply before the next goes, the volume accruing meanwhile (MAP-2-FIX: a
## send a frame outran the session on a 512² map, which then never stepped the water).
func pour(delta: float) -> void:
	if not pouring or not armed_tool in ["Hose", "Drain"]:
		return
	if not tools_enabled():
		pouring = false
		return
	_accrued_m3 += hose_rate() * delta
	var at := _void_cell()
	if at.is_empty():
		_accrued_m3 = 0.0
		return
	if _accrued_m3 <= 0.0 or pour_in_flight():
		return
	edit({"op": "hose" if armed_tool == "Hose" else "drain", "at": at, "volume_m3": _accrued_m3, "stroke": stroke})
	_accrued_m3 = 0.0


func place_spring() -> void:
	var at := _void_cell()
	if at.is_empty():
		_message = "Point at the ground to place the spring."
		return
	var fields := _spring_fields()
	if fields.is_empty():
		return
	fields.merge({"op": "spring", "at": at}, true)
	edit(fields)


func _void_cell() -> Array:
	if view == null or not view.has_method("free_pick"):
		return []
	var pick: Dictionary = view.free_pick()
	if not pick.has("cell") or pick.get("sky", false):
		return []
	var cell: Vector3i = pick["cell"]
	var face := _int(pick.get("face", 1))
	var n: Vector3i = FACE_NORMALS[face] if face >= 0 and face < FACE_NORMALS.size() else Vector3i.ZERO
	var v := cell + n
	return [v.x, v.y, v.z]


func _sync_tool_state() -> void:
	if tool_row == null:
		return
	var enabled := tools_enabled()
	if armed_tool != "" and not enabled:
		armed_tool = ""
		pouring = false
		brush.cancel()
		if view != null and view.get("tool") == self:
			view.set("tool", null)
	for chip in tool_row.get_children():
		var title: String = chip.get_meta("tool", "")
		if chip.locked == enabled:
			chip.locked = not enabled
		chip.set_pressed_no_signal(title == armed_tool)
		chip.tooltip_text = title if enabled else "%s · %s" % [title, _tools_off_why(stage)]
	if size_slider != null:
		# The hose keeps its own rate row; the size is for the brush tools and cover.
		size_slider.disabled = not enabled or stage == "Water"


# --- the tabs' readouts --------------------------------------------------------------------

## A whole number from the session's JSON: null (a value not yet known, such as a check
## tier that has not run) and anything not a number read as 0. `int(null)` is an error.
static func _int(v) -> int:
	return int(v) if v is int or v is float else 0


static func _num(v) -> String:
	var f := float(v)
	return str(int(f)) if f == floorf(f) and absf(f) < 1e9 else ("%.3f" % f).rstrip("0")


static func _m3(v, signed := false) -> String:
	return ("%+.3f m³" if signed else "%.3f m³") % float(v)


## The books as the readout shows them: total, authored net, residual, displaced_out and
## the last action's closure, as of a tick.
static func books_text(books: Dictionary) -> String:
	var lines := ["Total %s · authored net %s" % [_m3(books.get("total_m3", 0.0)), _m3(books.get("authored_net_m3", 0.0), true)],
		"Residual %s · displaced out %s" % [_m3(books.get("residual_m3", 0.0), true), _m3(books.get("displaced_out_m3", 0.0))]]
	var last = books.get("last")
	if last is Dictionary:
		lines.append("Last %s: %s %s = %s · %s" % [last.get("action", ""), _m3(last.get("before_m3", 0.0)),
			_m3(last.get("authored_m3", 0.0), true), _m3(last.get("after_m3", 0.0)),
			"closed" if last.get("closed", false) else "NOT CLOSED"])
	lines.append("As of tick %d" % _int(books.get("as_of_tick", 0)))
	return "\n".join(lines)


static func _whole_m3(value: float) -> String:
	var digits := str(roundi(value))
	for i in range(digits.length() - 3, 0, -3):
		digits = digits.insert(i, " ")
	return digits


static func spring_text(spring) -> String:
	if not spring is Dictionary:
		return "No spring · place one with the Spring tool"
	var at: Array = spring.get("at", [])
	var lines := ["At %s · %s m³/s · %s" % [", ".join(at.map(func(v): return str(v))), _num(spring.get("rate_m3_s", 0.0)),
		str(spring.get("supply", ""))],
		"Supply left %s%s" % [_m3(spring.get("supply_left_m3", 0.0)), " · EMPTY" if spring.get("empty", false) else ""],
		"Seep %s m³/s · stream %s m³/s" % [_num(spring.get("seep_m3_s", 0.0)), _num(spring.get("stream_m3_s", 0.0))]]
	return "\n".join(lines)


func _refresh_water(working: bool, no_map: bool) -> void:
	var water := _water_state()
	var stage_name := str(water.get("stage", "dry"))
	var wet := _wet()
	water_stage_label.text = "no map" if no_map else stage_name
	water_stage_label.modulate = notice_count.get_theme_color("font_color") if stage_name == "stale" else Color.WHITE
	%WaterRun.visible = wet
	if wet:
		%WaterRun.text = "Running %s×" % _num(water.get("speed", 1.0)) if water.get("running", false) else "Paused"
	var books = water.get("books")
	var total = books.get("total_m3") if books is Dictionary else null
	%WorldWater.text = _whole_m3(total) if wet and total != null else "—"
	%Unit.visible = wet and total != null
	water_tick_label.text = "" if no_map else "Tick %d · water.bin %s" % [_int(water.get("tick", 0)), water.get("water_bin", "none")]
	add_water_button.disabled = working or no_map or stage_name != "dry"
	rebuild_button.disabled = working or not wet
	# Rebuild stays an ordinary button (Wrysk 2026-10-25); the note says when it is needed.
	var stale := stage_name == "stale"
	%Warning.visible = stale
	var why: Array = water.get("stale_why", []) if water.get("stale_why") is Array else []
	if "faded" in why:
		rebuild_note.text = "Brushes faded %s of water · Rebuild to restore it" % _m3(_sculpt_state().get("faded_m3", 0.0))
		if "inputs" in why:
			rebuild_note.text += " · inputs changed too"
	else:
		rebuild_note.text = "Inputs changed · Rebuild"
	brush_water_label.text = "Dev · brush water: %s" % str(_sculpt_state().get("brush_water", "unknown"))
	run_button.disabled = working or not wet
	Kit.button_text(run_button).text = " Pause " if water.get("running", false) else " Run "
	speed_choice.disabled = working or not wet
	if wet and water.get("running", false) and not "water_run" in edit_tickets.values():
		var speed_index := SPEEDS.find(float(water.get("speed", 1.0)))
		if speed_index >= 0 and speed_choice.index != speed_index:
			speed_choice.index = speed_index
	books_label.text = books_text(books) if wet and books is Dictionary and not books.is_empty() else "No water yet."
	hose_choice.disabled = not wet
	var hose_options := PackedStringArray(HOSE_SCALES.map(func(k): return "%s× · %s m³/s" % [_num(k),
		_num(float(water.get("hose_m3_s", 0.0)) * k)]))
	if hose_choice.options != hose_options:
		hose_choice.options = hose_options
	var outlet = water.get("outlet")
	outlet_box.disabled = working or no_map
	outlet_box.set_pressed_no_signal(outlet is Dictionary and outlet.get("open", false))
	var spring = water.get("spring")
	spring_label.text = spring_text(spring)
	spring_set_button.disabled = working or not spring is Dictionary
	spring_remove_button.disabled = working or not spring is Dictionary
	supply_choice.disabled = working or not wet
	var inputs: Dictionary = water.get("inputs", {}) if water.get("inputs") is Dictionary else {}
	for control in [table_button, lake_button, lake_add_button]:
		control.disabled = working or no_map
	if not table_field.has_focus() and inputs.has("water_table_head_m"):
		table_field.placeholder_text = "Water table head · now %s m" % _num(inputs["water_table_head_m"])
	if not lake_field.has_focus():
		var y = inputs.get("lake_level_y")
		lake_field.placeholder_text = "Lake level y · now " + ("none" if y == null else str(int(y)))
	var lakes: Array = inputs.get("raised_lakes", [])
	var key := JSON.stringify(lakes)
	if key != _lakes_key:
		_lakes_key = key
		for row in lake_rows.get_children():
			lake_rows.remove_child(row)
			row.queue_free()
		for lake in lakes:
			var at: Array = lake.get("at", [])
			var text := "%s · level %d · feed %s m³/s%s · %s" % [", ".join(at.map(func(v): return str(v))),
				_int(lake.get("level_y", 0)), _num(lake.get("feed_m3_per_s", 0.0)),
				" · sealed" if lake.get("sealed", false) else "",
				"valid" if lake.get("valid", true) else "INVALID: " + str(lake.get("why", ""))]
			var row := Kit.button(&"ListRow", text)
			Kit.button_text(row).autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
			Kit.button_text(row).custom_minimum_size.x = ROW_TEXT_WIDTH
			row.tooltip_text = "Remove this raised lake"
			row.pressed.connect(remove_raised_lake.bind(at))
			lake_rows.add_child(row)
		if lakes.is_empty():
			lake_rows.add_child(Kit.label("No raised lakes", &"SmallText"))


func _refresh_life(working: bool, no_map: bool) -> void:
	var life := _life_state()
	var mode := str(life.get("mode", "none"))
	life_stage_label.text = "Life · " + ("no map" if no_map else mode)
	if MODES.has(mode):
		mode_choice.index = MODES.find(mode)
	mode_choice.disabled = working or no_map
	var has_life := entry_count() > 0
	populate_button.disabled = working or not _wet()
	populate_button.visible = not has_life
	fill_button.visible = has_life
	replace_button.visible = has_life
	fill_button.disabled = working or not _wet()
	replace_button.disabled = working or not _wet()
	picker_choice.disabled = picker_rows.is_empty()
	cover_clear_box.disabled = working or no_map
	selection_label.text = "Picked · #%d %s at %s" % [_int(selected.get("id")), str(selected.get("display", "")),
		_at_text(selected.get("face", []))] if not selected.is_empty() else "Picked · nothing (Move and Den pick first)"
	var route = life.get("route_cache")
	var e: Dictionary = life.get("entries", {}) if life.get("entries") is Dictionary else {}
	var lines := ["Plants %d · animals %d · dens %d" % [e.get("plants", 0), e.get("animals", 0), e.get("dens", 0)],
		"Cover %d · extras %d" % [e.get("cover", 0), e.get("extras", 0)],
		"Refused %d · approximate %d" % [_int(life.get("refused", 0)), _int(life.get("approximate", 0))]]
	var total := 0
	for k in e:
		total += int(e[k])
	if total > 0:
		lines.append("Applied" if life.get("applied", false) else (
			"Not applied until water is added" if not _wet() else "Not applied"))
	if route is Dictionary and str(route.get("state", "none")) != "none":
		lines.append("Route checks %s · as of tick %d" % [str(route.get("state", "")).replace("_", " "),
			_int(route.get("as_of_tick", 0))])
	life_label.text = "No map yet." if no_map else "\n".join(lines)
	_refresh_entries(no_map)


## The paged entry list (map_life_entries), refetched when the population revision, the page
## or the filter changes. Refused entries show their reason; a row flies there and picks it.
func _refresh_entries(no_map: bool) -> void:
	var revs = state.get("revisions")
	var p := _int(revs.get("p", 0)) if revs is Dictionary else 0
	var kind: String = LIFE_KINDS[entry_kind_choice.index][0]
	var key := "%s|%d|%d|%s|%s" % [no_map, p, entry_offset, kind, _current_map().get("name", "")]
	if key == _entries_key:
		return
	var listed := {}
	if not no_map and session.has_method("map_life_entries"):
		# Never waits (as _read_session): while the sim's command point holds the editor the try
		# gives nothing, the rows shown stand, and a later frame asks again.
		var filter := {"kind": kind, "offset": entry_offset, "limit": LIFE_PAGE} if kind != "" \
			else {"offset": entry_offset, "limit": LIFE_PAGE}
		var got = session.map_life_entries_try(filter) if session.has_method("map_life_entries_try") \
			else session.map_life_entries(filter)
		if not got is Dictionary or got.is_empty():
			return
		listed = got
	_entries_key = key
	for row in entry_rows.get_children():
		entry_rows.remove_child(row)
		row.queue_free()
	entry_total = _int(listed.get("total", 0))
	if entry_offset > 0 and entry_offset >= entry_total:
		entry_offset = maxi(0, entry_total - LIFE_PAGE)
		_entries_key = ""
		return
	var entries: Array = listed.get("entries", []) if listed.get("entries") is Array else []
	for e in entries:
		var row := Kit.button(&"ListRow", entry_text(e))
		var text := Kit.button_text(row)
		text.autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
		text.custom_minimum_size.x = ROW_TEXT_WIDTH
		row.set_meta("entry_id", _int(e.get("id")))
		row.set_meta("refused", e.get("refused") != null)
		var face = e.get("face")
		row.tooltip_text = "Fly to %s and pick it" % _at_text(face) if face is Array else "No place to fly to"
		row.pressed.connect(_entry_pressed.bind(e))
		entry_rows.add_child(row)
	if entries.is_empty():
		entry_rows.add_child(Kit.label("No entries" if not no_map else "No map yet.", &"SmallText"))
	entry_page_label.text = "%d–%d of %d" % [mini(entry_offset + 1, entry_total), mini(entry_offset + LIFE_PAGE, entry_total),
		entry_total] if entry_total > 0 else "0 of 0"
	entry_prev.disabled = entry_offset <= 0
	entry_next.disabled = entry_offset + LIFE_PAGE >= entry_total


## One entry row: its editor ID, display name, kind and stage, its face, and why it is
## refused or not placed.
static func entry_text(e: Dictionary) -> String:
	var text := "#%d %s · %s" % [_int(e.get("id")), str(e.get("display", "")), str(e.get("kind", ""))]
	if str(e.get("stage", "")) != "" and e.get("stage") != null:
		text += " · " + str(e["stage"])
	text += " · " + _at_text(e.get("face", []))
	if e.get("refused") != null:
		text += " · REFUSED: " + str(e["refused"])
	elif not e.get("placed", true):
		text += " · not placed"
	return text


func _entry_pressed(e: Dictionary) -> void:
	fly_to(e.get("face", []) if e.get("face") is Array else [])
	select_entry({"id": e.get("id"), "kind": e.get("kind"), "code": e.get("code"), "display": e.get("display"),
		"face": e.get("face")})


func page_entries(steps: int) -> void:
	entry_offset = clampi(entry_offset + steps * LIFE_PAGE, 0, maxi(0, entry_total - 1))
	_entries_key = ""
	refresh()


func _refresh_brush(working: bool, no_map: bool) -> void:
	var limits := _limits()
	var strength_options := PackedStringArray(STRENGTH_SCALES.map(func(k): return "%s× · %s cells/s" % [_num(k),
		_num(float(limits.get("strength_cells_s", 0.0)) * k)]))
	if strength_choice.options != strength_options:
		strength_choice.options = strength_options
	var depths := PackedStringArray()
	for d in range(1, maxi(1, _int(limits.get("paint_depth_max", 1))) + 1):
		depths.append("%d cell%s" % [d, "" if d == 1 else "s"])
	if depth_choice.options != depths:
		depth_choice.options = depths
	var sizes := PackedStringArray(_sizes_offered().map(func(r): return str(r)))
	if size_slider.stops != sizes:
		size_slider.stops = sizes
	for control in [strength_choice, material_choice, depth_choice]:
		control.disabled = working or no_map


func _refresh_undo(working: bool, no_map: bool) -> void:
	var u := _undo_state()
	var busy: bool = working or u.get("working", false)
	undo_button.disabled = busy or no_map or not u.get("can_undo", false)
	redo_button.disabled = busy or no_map or not u.get("can_redo", false)
	undo_button.tooltip_text = "Undo %s (Ctrl+Z)" % str(u.get("undo_label", "")) if u.get("can_undo", false) else "Nothing to undo"
	redo_button.tooltip_text = "Redo %s (Ctrl+Shift+Z)" % str(u.get("redo_label", "")) if u.get("can_redo", false) else "Nothing to redo"
	undo_note.text = "" if no_map else undo_text(u, float(state.get("progress", 0.0)))


## The top-down picture (contract §6): fetched from map_heightmap() only while shown, only
## when revisions.t differs from the t of the heightmap shown, and at most every topdown_ms.
## The read never waits: while the sim's command point holds the editor (rebuilding this
## heightmap) it gives nothing and the picture stands. The picture is as new as the heightmap
## it got, never the state's t, so one read before the rebuild is caught up by a later one.
func _refresh_topdown(no_map: bool) -> void:
	var shown := topdown_box.button_pressed and not no_map
	topdown.visible = shown
	heatmap_box.disabled = not shown
	if not shown or not session.has_method("map_heightmap"):
		return
	var revs = state.get("revisions")
	var t := _int(revs.get("t", 0)) if revs is Dictionary else 0
	var now := Time.get_ticks_msec()
	if t == _topdown_t or now < _topdown_next_ms:
		return
	var hm = session.map_heightmap_try() if session.has_method("map_heightmap_try") else session.map_heightmap()
	_topdown_next_ms = now + topdown_ms
	if not hm is Dictionary or hm.is_empty():
		return
	var got_t := _int(hm.get("t", t))
	if got_t == _topdown_t:
		return
	_topdown_t = got_t
	var w := _int(hm.get("width", 0))
	var d := _int(hm.get("depth", 0))
	var top: PackedByteArray = hm.get("top", PackedByteArray())
	if w <= 0 or d <= 0 or top.size() != w * d * 2:
		topdown_note.text = "Top-down · heightmap unavailable"
		return
	topdown_image = Image.create_from_data(w, d, false, Image.FORMAT_RG8, top)
	topdown_rect.texture = ImageTexture.create_from_image(topdown_image)
	(topdown_rect.material as ShaderMaterial).set_shader_parameter("heights", topdown_rect.texture)
	var scale := minf(TOPDOWN_BOX.x / float(w), TOPDOWN_BOX.y / float(d))
	topdown_rect.custom_minimum_size = Vector2(w, d) * scale
	# The relief and heatmap span the heights present: a strided sample, never every column.
	var lo := 65535
	var hi := 0
	var step := maxi(1, int(sqrt(float(w * d) / 4096.0)))
	for z in range(0, d, step):
		for x in range(0, w, step):
			var h := top.decode_u16(2 * (z * w + x))
			if h != 0xFFFF:
				lo = mini(lo, h)
				hi = maxi(hi, h)
	if hi < lo:
		lo = 0
		hi = maxi(1, _int(hm.get("height", 1)))
	var mat: ShaderMaterial = topdown_rect.material
	mat.set_shader_parameter("lo", float(lo))
	mat.set_shader_parameter("hi", float(maxi(hi, lo + 1)))
	topdown_note.text = "Top-down · %d × %d columns · heights %d–%d · as of t %d" % [w, d, lo, hi, _int(hm.get("t", t))]


func _heatmap_toggled(on: bool) -> void:
	(topdown_rect.material as ShaderMaterial).set_shader_parameter("heatmap", on)


## Optional: turn the free camera to look straight down (the torus zoom clamp still limits
## how much of the map it shows).
func look_down() -> void:
	var r = view.get("renderer") if view != null else null
	if r == null or not r.has_method("free_camera"):
		_message = "The free camera is not running."
		return
	var camera: Dictionary = r.free_camera()
	if camera.has("pitch"):
		r.free_orbit(0.0, 90.0 - float(camera["pitch"]))


func _refresh_checks(no_map: bool) -> void:
	# Everything here follows `checks` (replaced, never changed in place, when a fetch lands)
	# and no_map: with neither changed there is nothing to redo this frame.
	if is_same(checks, _checks_drawn) and no_map == _checks_drawn_no_map and _rows_key != "":
		return
	_checks_drawn = checks
	_checks_drawn_no_map = no_map
	var bg: Dictionary = checks.get("background", {}) if checks.get("background") is Dictionary else {}
	var running: bool = bg.get("state", "idle") == "running"
	checks_run_button.disabled = no_map
	checks_cancel_button.disabled = not running
	checks_progress.visible = running
	checks_progress.value = float(bg.get("progress", 0.0))
	var bg_state := str(bg.get("state", "idle"))
	checks_label.text = "Background · %s%s" % [str(bg.get("label", "")) if running and str(bg.get("label", "")) != "" else bg_state,
		(" · " + str(bg.get("error"))) if bg_state == "failed" and str(bg.get("error", "")) != "" else ""]
	var quick: Dictionary = checks.get("quick", {}) if checks.get("quick") is Dictionary else {}
	quick_label.text = "Quick · %s · as of tick %d" % [str(quick.get("state", "idle")), _int(quick.get("as_of_tick", 0))]
	var rows: Array = checks.get("rows", []) if checks.get("rows") is Array else []
	var key := JSON.stringify(rows)
	if key == _rows_key:
		return
	_rows_key = key
	for child in check_rows.get_children():
		check_rows.remove_child(child)
		child.queue_free()
	for group in GROUPS:
		var members: Array = rows.filter(func(r): return r.get("group") == group[0])
		check_rows.add_child(Kit.label("%s · %d" % [group[1], members.size()], &"FactLabel"))
		for r in members:
			var row := Kit.button(&"ListRow", row_text(r))
			var text := Kit.button_text(row)
			text.autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
			text.custom_minimum_size.x = ROW_TEXT_WIDTH
			row.set_meta("row_id", str(r.get("id", "")))
			row.set_meta("current", bool(r.get("current", true)))
			var at = r.get("at")
			if at is Array and at.size() == 3:
				row.tooltip_text = "Fly to %s" % ", ".join(at.map(func(v): return str(v)))
				row.pressed.connect(fly_to.bind(at))
			else:
				row.tooltip_text = "No place to fly to"
			check_rows.add_child(row)
	for label in check_rows.find_children("*", "Label", true, false):
		if label.theme_type_variation == &"FactLabel":
			label.uppercase = true


## One row's text: out-of-date marking first, then the message and its tick.
static func row_text(r: Dictionary) -> String:
	return "%s%s · as of tick %d" % ["" if r.get("current", true) else "Out of date · ", str(r.get("message", "")),
		_int(r.get("as_of_tick", 0))]


func list_maps() -> void:
	for row in load_rows.get_children():
		load_rows.remove_child(row)
		row.queue_free()
	var listed: Array = session.map_list(maps_root)
	for info in listed:
		var title := str(info.get("name", "Unreadable map"))
		var row := Kit.button(&"ListRow", title)
		Kit.button_text(row).autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
		Kit.button_text(row).custom_minimum_size.x = ROW_TEXT_WIDTH
		row.tooltip_text = str(info.get("error", "Load " + title))
		if info.has("error"):
			row.set_meta("error", true)
			row.disabled = true
			Kit.button_text(row).text += " · unavailable"
		else:
			var dir: String = info.get("dir", info.get("path", maps_root.path_join(title)))
			row.pressed.connect(load_map.bind(dir, title))
		row.disabled = row.disabled or _working()
		load_rows.add_child(row)
	if listed.is_empty():
		# Keep the list a list of buttons so refresh can update its disabled state uniformly.
		var empty := Kit.button(&"ListRow", "No saved maps")
		empty.set_meta("error", true)
		empty.disabled = true
		load_rows.add_child(empty)


func _build() -> void:
	# Only the missing-binding preview uses the same stand-in art as the title hub.
	preview = TextureRect.new()
	preview.texture = preload("res://ui/neon/art/world.png")
	preview.expand_mode = TextureRect.EXPAND_IGNORE_SIZE
	preview.stretch_mode = TextureRect.STRETCH_KEEP_ASPECT_COVERED
	preview.texture_filter = CanvasItem.TEXTURE_FILTER_NEAREST
	preview.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	preview.mouse_filter = Control.MOUSE_FILTER_IGNORE
	canvas.add_child(preview)
	canvas.move_child(preview, 0)
	preview_note = Kit.box()
	preview_note.position = Vector2(32, 32)
	preview_note.get_node("Margin").add_child(Kit.label("UI preview · map session unavailable\nNo map is written to disk."))
	preview_note.mouse_filter = Control.MOUSE_FILTER_IGNORE
	canvas.add_child(preview_note)
	var stack: VBoxContainer = %PanelStack
	var tab_row: HBoxContainer = %Tabs
	for title in TABS:
		var button := Kit.button(&"Tab", title, true)
		var label := Kit.button_text(button)
		label.look = &"TabLabel"
		label.pressed_look = &"TabLabelSelected"
		label.pressed_pad = " "
		button.pressed.connect(show_tab.bind(title))
		tab_row.add_child(button)
		tabs[title] = button
		if title == "Water":
			pages[title] = %WaterPage
		elif title == "Map":
			pages[title] = _column(stack, 12)
		else:
			var fade := NeonFadeMask.new()
			stack.add_child(fade)
			pages[title] = fade
	_build_terrain(_scroll_page("Terrain"))
	_configure_page_scroll("Water", %WaterContent.get_parent())
	_build_water(%WaterContent)
	_build_life(_scroll_page("Life"))
	_build_checks(_scroll_page("Checks"))
	_build_map(_scroll_page("Map"))
	var progress_row := _row(stack, 16)
	progress = Progress.new()
	progress.custom_minimum_size = Vector2(280, 28)
	progress.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	progress.size_flags_vertical = Control.SIZE_SHRINK_CENTER
	progress_row.add_child(progress)
	cancel_button = _button(progress_row, " Cancel ", cancel_operation)
	cancel_button.visible = false
	var status_scroll: ScrollContainer = %StatusScroll
	stack.move_child(status_scroll, -1)
	status_label = %Status
	# Opening the panel can reveal several refusals. Let their text scroll before
	# it pushes any of the controls offscreen.
	status_label.minimum_size_changed.connect(func():
		status_scroll.custom_minimum_size.y = minf(status_label.get_minimum_size().y, status_label.get_line_height() * 4.0))
	_build_floating_controls()
	_build_topdown()
	canvas.move_child(%DevMenu, -1)
	show_tab("Terrain")
	for label in canvas.find_children("*", "Label", true, false):
		if label.theme_type_variation in [&"FactLabel", &"ChromeLabel", &"TabLabel", &"TabLabelSelected", &"ButtonLabelSecondary", &"ButtonLabelMain"]:
			label.uppercase = true


func _build_terrain(parent: Control) -> void:
	size_choice = Arrows.new()
	_field(parent, "Size", size_choice)
	size_choice.changed.connect(func(_index): _fit_presets(); _size_note())
	size_note = Kit.label("")
	size_note.autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
	parent.add_child(size_note)
	ground = _text_field(parent, "Flat ground · metres (optional)", "Default ground height")
	blank_button = _button(parent, " Blank · flat ", blank)
	_rule(parent)
	preset_choice = Arrows.new()
	_field(parent, "Terrain preset", preset_choice)
	preset_choice.changed.connect(func(_index): _size_note())
	seed = _text_field(parent, "Seed", "Random when empty")
	generate_button = _button(parent, " Generate ", generate)
	parent.add_child(Kit.label("Terrain only · water and life paused", &"SmallText"))
	_rule(parent)
	# Checkpoint 3: the brush tools' settings (the size is the brush frame's slider).
	parent.add_child(Kit.label("Brush", &"FactLabel"))
	strength_choice = Arrows.new()
	strength_choice.index = STRENGTH_SCALES.find(1.0)
	strength_choice.wraps = false
	_field(parent, "Strength", strength_choice)
	var paint_row := _row(parent, 16)
	var material_box := _column(paint_row, 8)
	material_choice = Arrows.new()
	material_choice.options = PackedStringArray(MATERIALS.map(func(m): return m.capitalize()))
	material_choice.custom_minimum_size.x = 250
	_field(material_box, "Paint material", material_choice)
	var depth_box := _column(paint_row, 8)
	depth_choice = Arrows.new()
	depth_choice.options = PackedStringArray(["1 cell"])
	depth_choice.wraps = false
	depth_choice.custom_minimum_size.x = 250
	_field(depth_box, "Paint depth", depth_choice)
	_rule(parent)
	parent.add_child(Kit.label("Top-down view", &"FactLabel"))
	var view_row := _row(parent, 24)
	topdown_box = Kit.checkbox("Show top-down")
	topdown_box.toggled.connect(func(_on): _topdown_t = -1; _topdown_next_ms = 0; refresh())
	view_row.add_child(topdown_box)
	heatmap_box = Kit.checkbox("Heatmap")
	heatmap_box.toggled.connect(_heatmap_toggled)
	view_row.add_child(heatmap_box)
	_button(parent, " Look straight down ", look_down)


func _build_map(parent: Control) -> void:
	map_name = _text_field(parent, "Map name", "Name this map")
	map_report = Kit.label("No map yet.", &"ListText")
	map_report.autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
	parent.add_child(map_report)
	save_button = _button(parent, " Save ", save_map)
	_rule(parent)
	parent.add_child(Kit.label("Load map", &"FactLabel"))
	var scroll := ScrollContainer.new()
	scroll.custom_minimum_size = Vector2(0, 180)
	scroll.follow_focus = true
	scroll.horizontal_scroll_mode = ScrollContainer.SCROLL_MODE_DISABLED
	parent.add_child(scroll)
	load_rows = _column(scroll, 8)
	load_rows.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	refresh_button = _button(parent, " Refresh list ", list_maps)
	_button(pages["Map"], " Back to title ", back.emit)


func _build_floating_controls() -> void:
	undo_button = _button(%HistoryButtons, " Undo ", undo)
	redo_button = _button(%HistoryButtons, " Redo ", redo)
	_keycap(undo_button, "Z")
	_keycap(redo_button, "Y")
	panel_toggle = Kit.button(&"GroupToggle", " Hide panel ")
	Kit.button_text(panel_toggle).look = &"ChromeLabel"
	Kit.button_text(panel_toggle).pressed_look = &"ChromeLabel"
	_keycap(panel_toggle, "Tab")
	panel_toggle.pressed.connect(toggle_panel)
	%FoldRow.add_child(panel_toggle)


func _keycap(button: BaseButton, key: String) -> void:
	var cap := Kit.label(" %s " % key, &"Keycap")
	var content := Kit.content(button)
	content.add_child(cap)
	content.move_child(cap, 0)


func _sync_tools() -> void:
	stage_label.text = stage
	%StageNumber.text = "Stage %d of 3" % (TABS.find(stage) + 1)
	for child in tool_row.get_children():
		tool_row.remove_child(child)
		child.queue_free()
	for i in TOOLS[stage].size():
		var title: String = TOOLS[stage][i]
		var row := ToolRow.instantiate() as NeonToolRow
		row.text = title
		row.glyph = TOOL_GLYPHS[title]
		row.key = TOOL_KEYS[stage][i]
		row.set_meta("tool", title)
		row.toggled.connect(func(on): arm(title) if on else disarm())
		tool_row.add_child(row)
	_sync_tool_state()


## The top-down picture, over the canvas's left side while "Show top-down" is on (its
## placement and how it opens are Wrysk's).
func _build_topdown() -> void:
	topdown = Kit.box(&"InnerBox", Vector4i(16, 12, 16, 12))
	topdown.position = Vector2(32, 120)
	topdown.mouse_filter = Control.MOUSE_FILTER_IGNORE
	topdown.visible = false
	canvas.add_child(topdown)
	var column := _column(topdown.get_node("Margin"), 8)
	topdown_note = Kit.label("Top-down", &"SmallText")
	column.add_child(topdown_note)
	topdown_rect = TextureRect.new()
	topdown_rect.expand_mode = TextureRect.EXPAND_IGNORE_SIZE
	topdown_rect.stretch_mode = TextureRect.STRETCH_SCALE
	topdown_rect.texture_filter = CanvasItem.TEXTURE_FILTER_NEAREST
	topdown_rect.mouse_filter = Control.MOUSE_FILTER_IGNORE
	var shader := Shader.new()
	shader.code = TOPDOWN_SHADER
	var mat := ShaderMaterial.new()
	mat.shader = shader
	var gradient := Gradient.new()
	gradient.offsets = PackedFloat32Array(HEATMAP_STOPS.map(func(s): return s[0]))
	gradient.colors = PackedColorArray(HEATMAP_STOPS.map(func(s): return s[1]))
	var ramp := GradientTexture1D.new()
	ramp.gradient = gradient
	mat.set_shader_parameter("heat", ramp)
	topdown_rect.material = mat
	column.add_child(topdown_rect)


func _scroll_page(title: String) -> VBoxContainer:
	var scroll := ScrollContainer.new()
	scroll.follow_focus = true
	scroll.horizontal_scroll_mode = ScrollContainer.SCROLL_MODE_DISABLED
	var column := _column(scroll, 12)
	column.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	_configure_page_scroll(title, scroll)
	return column


## Use the field guide's fade. The mask can shrink independently of the content.
func _configure_page_scroll(title: String, scroll: ScrollContainer) -> void:
	var fade := pages[title] as NeonFadeMask
	if fade == null:
		# The Map page keeps Back to title below the scroll.
		fade = NeonFadeMask.new()
		pages[title].add_child(fade)
	fade.mouse_filter = Control.MOUSE_FILTER_IGNORE
	if scroll.get_parent() == null:
		fade.add_child(scroll)
	fade.follow_scroll = true
	scroll.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	_page_fades[title] = fade
	scroll.minimum_size_changed.connect(_queue_layout)
	scroll.get_child(0).minimum_size_changed.connect(_queue_layout)


func _queue_layout() -> void:
	if not _layout_queued:
		_layout_queued = true
		_fit_layout.call_deferred()


func _fit_layout() -> void:
	_layout_queued = false
	if not panel.is_visible_in_tree():
		return
	var fade: Control = _page_fades[tab]
	var scroll: ScrollContainer = fade.get_child(0)
	var content: Control = scroll.get_child(0)
	fade.custom_minimum_size.x = scroll.get_combined_minimum_size().x
	var anchor: MarginContainer = panel.get_parent()
	var top := anchor.get_theme_constant("margin_top")
	var right := canvas.size.x - anchor.get_theme_constant("margin_right")
	var left := right - panel.get_combined_minimum_size().x
	var bottom := canvas.size.y - top
	# Only frames below the panel's horizontal span limit the page's height.
	for frame in [stage_frame, brush_frame, fold_frame]:
		var origin: Vector2 = frame.position if frame == fold_frame else pieces.position + frame.position
		if origin.x + frame.size.x + FRAME_GAP > left:
			bottom = minf(bottom, origin.y - FRAME_GAP)
	var chrome := panel.get_combined_minimum_size().y - fade.get_combined_minimum_size().y
	var preferred: float = PAGE_HEIGHTS.get(tab, content.get_combined_minimum_size().y)
	fade.custom_minimum_size.y = clampf(floorf(bottom - top - chrome), 0.0, preferred)


func _build_water(parent: Control) -> void:
	rebuild_button = Kit.button(&"MainButton", " Rebuild ")
	rebuild_button.pressed.connect(rebuild_water)
	%Prepare.add_child(rebuild_button)
	_keycap(rebuild_button, "R")
	add_water_button = _button(%Prepare, " Add water ", add_water)
	run_button = _button(%Playback, " Run ", toggle_run)
	_keycap(run_button, "P")
	speed_choice = Arrows.new()
	speed_choice.tooltip_text = "Speed"
	speed_choice.options = PackedStringArray(SPEEDS.map(func(k): return "%s×" % _num(k)))
	speed_choice.index = SPEEDS.find(1.0)
	speed_choice.custom_minimum_size.x = 250
	speed_choice.changed.connect(_speed_changed)
	%Playback.add_child(speed_choice)
	_rule(parent)
	hose_choice = Arrows.new()
	hose_choice.index = HOSE_SCALES.find(1.0)
	_field(parent, "Hose and drain rate", hose_choice)
	outlet_box = Kit.checkbox("Outlet open")
	outlet_box.toggled.connect(set_outlet)
	parent.add_child(outlet_box)
	_rule(parent)
	parent.add_child(Kit.label("Spring", &"FactLabel"))
	spring_label = Kit.label("", &"ListText")
	spring_label.autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
	parent.add_child(spring_label)
	var spring_row := _row(parent, 16)
	spring_rate = _inline_field(spring_row, "Rate m³/s (blank: session default)", 260)
	supply_choice = Arrows.new()
	supply_choice.options = PackedStringArray(SUPPLIES.map(func(k): return k.capitalize()))
	supply_choice.custom_minimum_size = Vector2(260, 60)
	spring_row.add_child(supply_choice)
	var spring_actions := HFlowContainer.new()
	spring_actions.add_theme_constant_override("h_separation", 16)
	parent.add_child(spring_actions)
	spring_set_button = _button(spring_actions, " Set rate and supply ", set_spring_params)
	spring_remove_button = _button(spring_actions, " Remove spring ", remove_spring)
	_rule(parent)
	parent.add_child(Kit.label("Inputs · need Rebuild", &"FactLabel"))
	var table_row := _row(parent, 16)
	table_field = _inline_field(table_row, "Water table head · m", 420)
	table_button = _button(table_row, " Set ", set_water_table)
	var lake_row := _row(parent, 16)
	lake_field = _inline_field(lake_row, "Lake level · y (blank: none)", 420)
	lake_button = _button(lake_row, " Set ", set_lake_level)
	parent.add_child(Kit.label("Raised lakes", &"FactLabel"))
	lake_rows = _column(parent, 8)
	var add_row := _row(parent, 12)
	lake_at = _inline_field(add_row, "x, y, z", 170)
	lake_level = _inline_field(add_row, "Level y", 110)
	lake_feed = _inline_field(add_row, "Feed m³/s", 130)
	lake_sealed = Kit.checkbox("Sealed")
	parent.add_child(lake_sealed)
	lake_add_button = _button(parent, " Add raised lake ", add_raised_lake)


func _build_life(parent: Control) -> void:
	life_stage_label = Kit.label("Life · no map", &"ChromeLabel")
	parent.add_child(life_stage_label)
	mode_choice = Arrows.new()
	mode_choice.options = PackedStringArray(MODES.map(func(k): return k.capitalize()))
	mode_choice.wraps = false
	mode_choice.changed.connect(_mode_changed)
	_field(parent, "Mode", mode_choice)
	var populate_row := _row(parent, 16)
	populate_button = _button(populate_row, " Populate ", populate)
	fill_button = _button(populate_row, " Fill around ", fill_around)
	replace_button = _button(populate_row, " Replace ", populate)
	fill_button.visible = false
	replace_button.visible = false
	parent.add_child(Kit.label("Places life by the founding's rules. With life here: Fill around keeps it and fills the table round it; Replace asks first.", &"SmallText"))
	(parent.get_child(-1) as Label).autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
	_rule(parent)
	picker_choice = Arrows.new()
	picker_choice.wraps = false
	_field(parent, "Species · Place, Den and Cover use it", picker_choice)
	_load_catalog()
	cover_clear_box = Kit.checkbox("Cover brush clears")
	parent.add_child(cover_clear_box)
	selection_label = Kit.label("", &"SmallText")
	selection_label.autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
	parent.add_child(selection_label)
	_rule(parent)
	parent.add_child(Kit.label("Entries", &"FactLabel"))
	life_label = Kit.label("No map yet.", &"ListText")
	life_label.autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
	parent.add_child(life_label)
	entry_kind_choice = Arrows.new()
	entry_kind_choice.options = PackedStringArray(LIFE_KINDS.map(func(k): return k[1]))
	entry_kind_choice.changed.connect(func(_i): entry_offset = 0; _entries_key = ""; refresh())
	_field(parent, "List", entry_kind_choice)
	entry_rows = _column(parent, 8)
	var pages_row := _row(parent, 16)
	entry_prev = _button(pages_row, " Previous ", page_entries.bind(-1))
	entry_page_label = Kit.label("0 of 0", &"SmallText")
	pages_row.add_child(entry_page_label)
	entry_next = _button(pages_row, " Next ", page_entries.bind(1))


func _build_checks(parent: Control) -> void:
	parent.add_child(Kit.label("Checks", &"ChromeLabel"))
	var actions := _row(parent, 16)
	checks_run_button = _button(actions, " Run checks ", run_checks)
	checks_cancel_button = _button(actions, " Cancel checks ", cancel_checks)
	checks_progress = Progress.new()
	checks_progress.custom_minimum_size = Vector2(0, 28)
	checks_progress.visible = false
	parent.add_child(checks_progress)
	checks_label = Kit.label("Background · idle", &"SmallText")
	parent.add_child(checks_label)
	quick_label = Kit.label("Quick · idle", &"SmallText")
	parent.add_child(quick_label)
	_rule(parent)
	var scroll := ScrollContainer.new()
	scroll.custom_minimum_size = Vector2(0, 420)
	scroll.follow_focus = true
	scroll.horizontal_scroll_mode = ScrollContainer.SCROLL_MODE_DISABLED
	parent.add_child(scroll)
	check_rows = _column(scroll, 8)
	check_rows.size_flags_horizontal = Control.SIZE_EXPAND_FILL


func _inline_field(parent: Node, placeholder: String, width: int) -> LineEdit:
	var box := Kit.box(&"InnerBox", Vector4i(16, 6, 16, 6))
	box.custom_minimum_size.x = width
	box.size_flags_vertical = Control.SIZE_SHRINK_CENTER
	parent.add_child(box)
	var input := LineEdit.new()
	input.placeholder_text = placeholder
	input.flat = true
	box.get_node("Margin").add_child(input)
	return input


## The presets the chosen size is offered with, as New World pairs them (the stacked masses
## only on the square world, at its own 32 m height): the size's `default_terrain` when it
## has one, else the preset chosen before, else the first.
func _fit_presets() -> void:
	if sizes.is_empty():
		return
	var s: Dictionary = sizes[size_choice.index]
	var before: String = terrains[preset_choice.index]["name"] if preset_choice.index < terrains.size() else ""
	terrains = NewWorld.paired_terrains(_all_terrains, s["id"])
	var names := terrains.map(func(t): return t["name"])
	var pick := names.find(s.get("default_terrain", ""))
	if pick < 0:
		pick = names.find(before)
	preset_choice.options = PackedStringArray(terrains.map(func(t): return t["label"]))
	preset_choice.index = maxi(pick, 0)


## The chosen size's cells; Generate makes a preset with its own `size` at that extent
## (Blank always at the size's own).
func _size_note() -> void:
	if sizes.is_empty():
		return
	var dims: Array = sizes[size_choice.index]["size"]
	size_note.text = "%d × %d × %d cells" % dims
	var t = terrains[preset_choice.index] if preset_choice.index < terrains.size() else null
	if t and t.has("size") and t["size"] != dims:
		size_note.text += "; %s: %d × %d × %d" % ([t["label"]] + t["size"])


func _column(parent: Node, gap: int) -> VBoxContainer:
	var box := VBoxContainer.new()
	box.mouse_filter = Control.MOUSE_FILTER_IGNORE
	box.add_theme_constant_override("separation", gap)
	parent.add_child(box)
	return box


func _row(parent: Node, gap: int) -> HBoxContainer:
	var box := HBoxContainer.new()
	box.mouse_filter = Control.MOUSE_FILTER_IGNORE
	box.add_theme_constant_override("separation", gap)
	parent.add_child(box)
	return box


func _rule(parent: Node) -> void:
	var rule := HSeparator.new()
	rule.add_theme_stylebox_override("separator", preload("res://ui/neon/styles/fact_rule.tres"))
	parent.add_child(rule)


func _button(parent: Node, text: String, action: Callable) -> BaseButton:
	var button := Kit.button(&"SecondaryButton", text)
	button.pressed.connect(action)
	parent.add_child(button)
	return button


func _field(parent: Node, title: String, control: Control) -> void:
	var label := Kit.label(title, &"FactLabel")
	label.autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
	parent.add_child(label)
	control.custom_minimum_size.y = 60
	parent.add_child(control)


func _text_field(parent: Node, title: String, placeholder: String) -> LineEdit:
	parent.add_child(Kit.label(title, &"FactLabel"))
	var box := Kit.box(&"InnerBox", Vector4i(16, 6, 16, 6))
	parent.add_child(box)
	var input := LineEdit.new()
	input.placeholder_text = placeholder
	input.flat = true
	box.get_node("Margin").add_child(input)
	return input
