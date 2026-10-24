extends Control
## Checkpoint 1a, layout D: the existing neon kit, no new drawing language.
## Session calls follow design/handoffs/map-editor-1a-contract-2026-10-24.md.
## The development fake is selected only when the binding lacks the map API.

signal back

const Kit := preload("res://ui/colony/colony_kit.gd")
const Arrows := preload("res://ui/neon/neon_arrows.gd")
const Progress := preload("res://ui/neon/neon_dot_progress.gd")
const NewWorld := preload("res://ui/new_world.gd")
const Fake := preload("res://tests/map_session_fake.gd")
const METHODS := ["map_blank", "map_generate", "map_save", "map_load", "map_state", "map_info", "map_list", "take_reply"]
const TABS := ["Terrain", "Water", "Life", "Checks", "Map"]
const TOOLS := {"Terrain": ["Raise / lower", "Smooth", "Paint material"],
	"Water": ["Hose", "Drain", "Spring"], "Life": ["Place species", "Veilhound den", "Move / remove"]}
const THUMB := Vector2i(320, 180)

var shell
var session
var view
var using_fake := false
var maps_root := ""
var tab := "Terrain"
var stage := "Terrain"
var sizes: Array = []
var terrains: Array = []
var ticket := -1
var operation := ""
var state := {}
var _previous_frame = null
var _message := ""
var panel: PanelContainer
var bar: PanelContainer
var pages := {}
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
var stage_label: Label
var tool_row: HBoxContainer
var preview: TextureRect
var preview_note: Control
var canvas: Control
## Notices the panel holds, oldest first: {text, kind, seen}. 1a adds refusals of saves,
## loads and generations; the Checks work appends its errors with add_notice().
var notices: Array = []
var notice_badge: PanelContainer
var notice_count: Label


func _ready() -> void:
	_build()
	visible = false


func setup(p_session, p_view) -> void:
	session = p_session
	view = p_view
	using_fake = not METHODS.all(func(method): return session.has_method(method))
	if using_fake:
		session = Fake.new()
	if maps_root == "":
		maps_root = ProjectSettings.globalize_path("user://maps")
	var catalog: Dictionary = JSON.parse_string(FileAccess.get_file_as_string(NewWorld.CATALOG))
	# The contract accepts catalog ids; Custom needs dimensions and is a later checkpoint.
	sizes = catalog.get("sizes", []).filter(func(s): return not s.get("custom", false))
	var listed = p_session.query("presets", null)
	terrains = NewWorld._offered(catalog.get("terrain", []), listed.get("terrain", []) if listed is Dictionary else [])
	size_choice.options = PackedStringArray(sizes.map(func(s): return s["label"]))
	for i in sizes.size():
		if sizes[i]["id"] == "w512":
			size_choice.index = i
	preset_choice.options = PackedStringArray(terrains.map(func(t): return t["label"]))
	preview.visible = using_fake
	preview_note.visible = using_fake
	_size_note()
	refresh()


func open() -> void:
	visible = true
	panel.visible = true
	_message = ""
	notices.clear()
	show_tab("Terrain")
	_sync_toggle()
	if view.has_method("set_free_camera"):
		view.set_free_camera(true)
	blank_button.grab_focus()
	refresh()


func leave() -> void:
	visible = false
	ticket = -1
	operation = ""
	if using_fake:
		session.close()


func show_tab(which: String) -> void:
	if not which in TABS:
		return
	tab = which
	if TOOLS.has(which):
		stage = which
		_sync_tools()
	for key in pages:
		pages[key].visible = key == which
		tabs[key].set_pressed_no_signal(key == which)
	if which == "Map":
		list_maps()


func toggle_panel() -> void:
	panel.visible = not panel.visible
	if panel.visible:
		_show_notices()
		refresh()
	_sync_toggle()
	if panel.visible:
		tabs[tab].grab_focus()
	else:
		panel_toggle.grab_focus()


func _sync_toggle() -> void:
	Kit.button_text(panel_toggle).text = " Hide panel " if panel.visible else " Show panel "
	var unseen := unseen_notices()
	notice_badge.visible = unseen > 0
	notice_count.text = "! %d" % unseen
	notice_badge.tooltip_text = "%d notice%s in the panel" % [unseen, "" if unseen == 1 else "s"]


## Add a notice to the panel's list. Shown at once while the panel is open; otherwise
## the hide/show button carries a badge until the panel opens.
func add_notice(text: String, kind := "refusal") -> void:
	notices.append({"text": text, "kind": kind, "seen": panel.visible})
	_sync_toggle()


func unseen_notices() -> int:
	return notices.filter(func(n): return not n["seen"]).size()


## Opening the panel shows what it held unseen in the status line and clears the badge.
func _show_notices() -> void:
	var unseen: Array = notices.filter(func(n): return not n["seen"])
	if not unseen.is_empty():
		_message = "\n".join(unseen.map(func(n): return n["text"]))
	for n in notices:
		n["seen"] = true


func _process(delta: float) -> void:
	if visible and session != null:
		if using_fake:
			session.advance(delta)
		refresh()


func refresh() -> void:
	if session == null:
		return
	state = session.map_state()
	if ticket >= 0:
		var answer: Dictionary = session.take_reply(ticket)
		if answer.get("state") != "pending":
			ticket = -1
			var reply: Dictionary = answer.get("reply", {})
			if answer.get("state") == "lost":
				_message = "Map request lost: " + str(answer.get("why", "unknown"))
				add_notice(_message, "lost")
			elif reply.has("error") or not reply.get("ok", false):
				_message = str(reply.get("error", "Map request refused."))
				add_notice(_message)
			else:
				_message = "Saved." if operation == "save" else "Dry map ready."
				if operation in ["blank", "generate", "load"]:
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
	var working := _working()
	progress.visible = working
	progress.value = float(state.get("progress", 0.0))
	status_label.text = str(state.get("label", "Working…")) if working else _message
	if state.get("state") == "failed" and _message == "":
		var error = state.get("error")
		status_label.text = str(error) if error is String and error != "" else "Map request failed."
	var info := _current_map()
	if status_label.text == "":
		status_label.text = "Create or load a dry map." if info.is_empty() else "Dry map · paused"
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


func blank() -> void:
	if _working() or sizes.is_empty():
		return
	var spec := {"size": sizes[size_choice.index]["id"], "kind": "flat"}
	if ground.text.strip_edges() != "":
		if not ground.text.is_valid_float() or not is_finite(ground.text.to_float()):
			_message = "Ground height must be a number in metres."
			refresh()
			return
		spec["ground_m"] = ground.text.to_float()
	_begin("map_blank", [spec], "blank")


func generate() -> void:
	if _working() or sizes.is_empty() or terrains.is_empty():
		return
	var text := seed.text.strip_edges()
	if text == "":
		text = str(randi())
		seed.text = text
	if not text.is_valid_int() or text.begins_with("-") or text.to_int() < 0 or str(text.to_int()) != text:
		_message = "Seed must be a whole number from 0 to 9223372036854775807."
		refresh()
		return
	_begin("map_generate", [{"size": sizes[size_choice.index]["id"],
		"preset": terrains[preset_choice.index]["name"], "seed": text.to_int()}], "generate")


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


func list_maps() -> void:
	for row in load_rows.get_children():
		load_rows.remove_child(row)
		row.queue_free()
	var listed: Array = session.map_list(maps_root)
	for info in listed:
		var title := str(info.get("name", "Unreadable map"))
		var row := Kit.button(&"ListRow", title)
		row.tooltip_text = str(info.get("error", "Load " + title))
		if info.has("error"):
			row.set_meta("error", true)
			row.disabled = true
			Kit.button_text(row).text += " · unavailable"
		else:
			var dir: String = info.get("dir", info.get("path", maps_root.path_join(title)))
			row.pressed.connect(func(): _begin("map_load", [dir], "load"))
		row.disabled = row.disabled or _working()
		load_rows.add_child(row)
	if listed.is_empty():
		# Keep the list a list of buttons so refresh can update its disabled state uniformly.
		var empty := Kit.button(&"ListRow", "No saved maps")
		empty.set_meta("error", true)
		empty.disabled = true
		load_rows.add_child(empty)


func _build() -> void:
	canvas = Control.new()
	canvas.set_anchors_and_offsets_preset(Control.PRESET_CENTER)
	canvas.position = Vector2(-960, -540)
	canvas.size = Vector2(1920, 1080)
	canvas.mouse_filter = Control.MOUSE_FILTER_IGNORE
	add_child(canvas)
	# Only the missing-binding preview uses the same stand-in art as the title hub.
	preview = TextureRect.new()
	preview.texture = preload("res://ui/neon/art/world.png")
	preview.expand_mode = TextureRect.EXPAND_IGNORE_SIZE
	preview.stretch_mode = TextureRect.STRETCH_KEEP_ASPECT_COVERED
	preview.texture_filter = CanvasItem.TEXTURE_FILTER_NEAREST
	preview.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	preview.mouse_filter = Control.MOUSE_FILTER_IGNORE
	canvas.add_child(preview)
	preview_note = Kit.box()
	preview_note.position = Vector2(32, 32)
	preview_note.get_node("Margin").add_child(Kit.label("UI preview · map session unavailable\nNo map is written to disk."))
	preview_note.mouse_filter = Control.MOUSE_FILTER_IGNORE
	canvas.add_child(preview_note)
	panel = Kit.box(&"MainPanel", Vector4i(22, 20, 22, 26))
	panel.position = Vector2(1196, 32)
	panel.size.x = 692
	canvas.add_child(panel)
	var stack := _column(panel.get_node("Margin"), 12)
	var strip := Kit.box(&"NoticeBox", Vector4i(6, 4, 6, 4))
	stack.add_child(strip)
	var tab_row := _row(strip.get_node("Margin"), 4)
	for title in TABS:
		var button := Kit.button(&"Tab", title, true)
		var label := Kit.button_text(button)
		label.look = &"TabLabel"
		label.pressed_look = &"TabLabelSelected"
		label.pressed_pad = " "
		button.pressed.connect(show_tab.bind(title))
		tab_row.add_child(button)
		tabs[title] = button
		pages[title] = _column(stack, 12)
	_build_terrain(pages["Terrain"])
	for title in ["Water", "Life", "Checks"]:
		pages[title].add_child(Kit.label(title + " · coming", &"ChromeLabel"))
		pages[title].add_child(Kit.label("Checkpoint 1a edits dry terrain only.", &"BodyText"))
	_build_map(pages["Map"])
	_rule(stack)
	progress = Progress.new()
	progress.custom_minimum_size = Vector2(600, 28)
	stack.add_child(progress)
	status_label = Kit.label("Create or load a dry map.", &"SmallText")
	status_label.autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
	stack.add_child(status_label)
	_build_bar()
	show_tab("Terrain")
	for label in canvas.find_children("*", "Label", true, false):
		if label.theme_type_variation in [&"FactLabel", &"ChromeLabel", &"TabLabel", &"TabLabelSelected", &"ButtonLabelSecondary"]:
			label.uppercase = true


func _build_terrain(parent: Control) -> void:
	size_choice = Arrows.new()
	_field(parent, "Size", size_choice)
	size_choice.changed.connect(func(_index): _size_note())
	size_note = Kit.label("")
	size_note.autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
	parent.add_child(size_note)
	ground = _text_field(parent, "Flat ground · metres (optional)", "Default ground height")
	blank_button = _button(parent, " Blank · flat ", blank)
	_rule(parent)
	preset_choice = Arrows.new()
	_field(parent, "Terrain preset", preset_choice)
	seed = _text_field(parent, "Seed", "Random when empty")
	generate_button = _button(parent, " Generate ", generate)
	parent.add_child(Kit.label("Terrain only · water and life paused", &"SmallText"))


func _build_map(parent: Control) -> void:
	map_name = _text_field(parent, "Map name", "Name this map")
	map_report = Kit.label("No map yet.", &"ListText")
	parent.add_child(map_report)
	save_button = _button(parent, " Save ", save_map)
	_rule(parent)
	parent.add_child(Kit.label("Load map", &"FactLabel"))
	var scroll := ScrollContainer.new()
	scroll.custom_minimum_size = Vector2(0, 180)
	scroll.horizontal_scroll_mode = ScrollContainer.SCROLL_MODE_DISABLED
	parent.add_child(scroll)
	load_rows = _column(scroll, 8)
	load_rows.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	refresh_button = _button(parent, " Refresh list ", list_maps)
	_button(parent, " Back to title ", back.emit)


func _build_bar() -> void:
	bar = Kit.box(&"NoticeBox", Vector4i(32, 12, 32, 12))
	canvas.add_child(bar)
	bar.set_anchors_and_offsets_preset(Control.PRESET_BOTTOM_WIDE)
	bar.offset_top = -128
	bar.grow_vertical = Control.GROW_DIRECTION_BEGIN
	var row := _row(bar.get_node("Margin"), 32)
	var stage_box := _column(row, 8)
	stage_box.add_child(Kit.label("Stage", &"FactLabel"))
	stage_label = Kit.label(stage, &"ChromeLabel")
	stage_box.add_child(stage_label)
	var tools := _column(row, 8)
	tools.add_child(Kit.label("Tools · coming", &"FactLabel"))
	tool_row = _row(tools, 10)
	var brush := _column(row, 8)
	brush.custom_minimum_size.x = 260
	brush.add_child(Kit.label("Brush size", &"FactLabel"))
	var slider := Kit.dot_slider(PackedStringArray(["1", "2", "4", "8", "16"]), 0)
	slider.disabled = true
	slider.tooltip_text = "Brush tools are coming after checkpoint 1a."
	brush.add_child(slider)
	var spacer := Control.new()
	spacer.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	row.add_child(spacer)
	# The badge is the paused badge's look (NoticeBox, WarningLabel) with the colony
	# marks' "!" glyph: unseen notices and their count, beside the hide/show button.
	notice_badge = Kit.box(&"NoticeBox", Vector4i(12, 4, 12, 4))
	notice_badge.name = "NoticeBadge"
	notice_badge.size_flags_vertical = Control.SIZE_SHRINK_CENTER
	notice_badge.mouse_filter = Control.MOUSE_FILTER_PASS
	notice_count = Kit.label("! 0", &"WarningLabel")
	notice_badge.get_node("Margin").add_child(notice_count)
	notice_badge.visible = false
	row.add_child(notice_badge)
	panel_toggle = _button(row, " Hide panel ", toggle_panel)
	_sync_tools()


func _sync_tools() -> void:
	if tool_row == null:
		return
	stage_label.text = stage
	for child in tool_row.get_children():
		tool_row.remove_child(child)
		child.queue_free()
	for title in TOOLS[stage]:
		var chip := Kit.button(&"Chip", title)
		chip.disabled = true
		chip.tooltip_text = "Coming after checkpoint 1a"
		tool_row.add_child(chip)


func _size_note() -> void:
	if sizes.is_empty():
		return
	var dims: Array = sizes[size_choice.index]["size"]
	size_note.text = "%d × %d × %d cells" % dims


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
	parent.add_child(Kit.label(title, &"FactLabel"))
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
