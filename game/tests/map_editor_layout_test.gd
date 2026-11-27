extends SceneTree
## Independent player-facing checks for the floating map editor layout.
## Run headless. An optional user argument selects one case by function name.

const Editor := preload("res://ui/map_editor.tscn")
const Fake := preload("res://tests/map_session_fake.gd")
const Kit := preload("res://ui/colony/colony_kit.gd")
const DESKTOP := Vector2i(1920, 1080)
const SMALL := Vector2i(1000, 760)
const WIDE := Vector2i(2560, 720)
## Under the window fit a scroll lands on whole logical pixels, so allow one screen pixel.
const PIXEL := 1.0
const THEME := preload("res://ui/theme.tres")
const WindowFit := preload("res://ui/window_fit.gd")

class ViewStub extends RefCounted:
	var tool
	var frame_generation := 0
	var lighting_ready := true

var editor
var backend: Fake
var maps_root: String
var problems: Array[String] = []


func _initialize() -> void:
	run.call_deferred()


func run() -> void:
	var cases: Array[Callable] = [fold_preserves_state, tool_rows_and_keys, text_fields_own_input,
		history_controls, water_page, folded_warning_sources, developer_menu, brush_size, layout_reachability]
	maps_root = ProjectSettings.globalize_path("res://..").path_join(
		".map-editor-layout-%d-%d" % [OS.get_process_id(), Time.get_ticks_usec()])
	if DirAccess.make_dir_absolute(maps_root) != OK:
		push_error("Could not create isolated test directory")
		quit(1)
		return
	var selected := OS.get_cmdline_user_args()
	var passed := 0
	var failed := 0
	for test in cases:
		var name := String(test.get_method())
		if not selected.is_empty() and name not in selected:
			continue
		await open_editor()
		problems.clear()
		await test.call()
		if problems.is_empty():
			passed += 1
			print("PASS " + name)
		else:
			failed += 1
			print("FAIL " + name)
			for problem in problems:
				print("  " + problem)
		editor.free()
		backend.close()
	var cleanup_ok := DirAccess.remove_absolute(maps_root) == OK
	if not cleanup_ok:
		push_error("Could not remove isolated test directory: " + maps_root)
	print("MAP EDITOR LAYOUT %d passed, %d failed" % [passed, failed])
	quit(0 if cleanup_ok and failed == 0 and passed > 0 else 1)


func open_editor() -> void:
	root.size = DESKTOP
	backend = Fake.new()
	editor = Editor.instantiate()
	editor.maps_root = maps_root
	root.add_child(editor)
	editor.set_process(false)
	editor.setup(backend, ViewStub.new())
	backend_complete(backend.map_blank({"size": editor.sizes[0]["id"], "kind": "flat"}))
	editor.open()
	await settle_layout()


func expect(ok: bool, detail: String) -> void:
	if not ok:
		problems.append(detail)


func settle_layout() -> void:
	await process_frame
	await process_frame


func backend_complete(ticket: int) -> void:
	backend.complete()
	backend.take_reply(ticket)


func install_water() -> void:
	backend_complete(backend.map_add_water({}))
	editor.refresh()


func set_stale() -> void:
	backend.take_reply(backend.map_edit({"op": "water_table", "head_m": 3.25}))
	editor.refresh()


func seed_history() -> void:
	for stroke in [1, 2]:
		var ticket := backend.map_edit({"op": "paint", "material": "rock", "depth": 1, "radius": 1,
			"stroke": stroke, "samples": [[stroke, 1, 1]], "end": true})
		backend.advance(0.0)
		backend.take_reply(ticket)
	editor.refresh()


func key(code: Key, unicode := 0, ctrl := false, shift := false) -> void:
	push_key(code, true, unicode, ctrl, shift)
	push_key(code, false, unicode, ctrl, shift)


func push_key(code: Key, down: bool, unicode := 0, ctrl := false, shift := false) -> void:
	var event := InputEventKey.new()
	event.keycode = code
	event.physical_keycode = code
	event.unicode = unicode
	event.pressed = down
	event.ctrl_pressed = ctrl
	event.shift_pressed = shift
	root.push_input(event, true)


func click(control: Control, at := Vector2(0.5, 0.5)) -> void:
	var rect := control.get_global_rect()
	for down in [true, false]:
		var event := InputEventMouseButton.new()
		event.button_index = MOUSE_BUTTON_LEFT
		event.button_mask = MOUSE_BUTTON_MASK_LEFT if down else 0
		event.pressed = down
		event.position = rect.position + rect.size * at
		event.global_position = event.position
		root.push_input(event, true)


func select_tab(title: String) -> void:
	click(editor.tabs[title])
	await settle_layout()


func visible_warning_count() -> int:
	var badge: Label = editor.notice_count
	var number := badge.text.get_slice(" ", 0)
	return number.to_int() if badge.is_visible_in_tree() and number.is_valid_int() else -1


func tool_rows() -> Array[Node]:
	return editor.tool_row.get_children()


func row_title(row: Node) -> String:
	return row.get_node("Content/Name").text.strip_edges()


func expect_selected(row: BaseButton, action: String) -> void:
	var pressed := tool_rows().filter(func(other): return other.button_pressed)
	expect(pressed == [row] and editor.armed_tool == row_title(row),
		"%s should arm only %s, armed %s with %d selected rows" % [
			action, row_title(row), editor.armed_tool, pressed.size()])


func fold_preserves_state() -> void:
	install_water()
	set_stale()
	await select_tab("Checks")
	var row: BaseButton = tool_rows()[0]
	click(row)
	expect_selected(row, "setup click")
	var slider: Control = editor.size_slider
	var previous: int = editor.brush_radius()
	click(slider, Vector2(0.98 if slider.index == 0 else 0.02, 0.5))
	var radius: int = editor.brush_radius()
	expect(radius != previous, "setup should pick a different brush radius")
	expect(editor.pages["Checks"].is_visible_in_tree() and visible_warning_count() == 1,
		"setup should show Checks and one warning")

	key(KEY_TAB)
	expect(not editor.panel.is_visible_in_tree(), "Tab should fold the panel")
	expect_selected(row, "folding")
	expect(editor.brush_radius() == radius and visible_warning_count() == 1,
		"folding should retain the chosen radius and show the warning")
	backend_complete(backend.map_rebuild_water())
	editor.refresh()
	expect(visible_warning_count() == 0, "clearing stale water should update the folded count to zero")
	set_stale()
	expect(visible_warning_count() == 1, "new stale water should update the folded count to one")

	key(KEY_TAB)
	expect(editor.panel.is_visible_in_tree() and editor.pages["Checks"].is_visible_in_tree()
		and editor.tabs["Checks"].button_pressed, "Tab should reopen the same selected page")
	expect_selected(row, "unfolding")
	expect(editor.brush_radius() == radius and visible_warning_count() == 1,
		"unfolding should retain the chosen radius and the current warning")


func tool_rows_and_keys() -> void:
	install_water()
	for title in ["Terrain", "Water", "Life"]:
		await select_tab(title)
		expect(editor.stage_label.text == title and editor.armed_tool.is_empty(),
			"entering %s should show that stage with the previous stage's tool disarmed" % title)
		var rows := tool_rows()
		var titles := rows.map(row_title)
		var offered: Array = editor.TOOLS[title].duplicate()
		titles.sort()
		offered.sort()
		expect(titles == offered and rows.size() >= 2, "%s rows should cover its offered tools once" % title)
		if rows.size() < 2:
			continue
		var keys := {}
		for i in rows.size():
			var row: BaseButton = rows[i]
			var label: Label = row.get_node("Content/Name")
			var cap: Label = row.get_node_or_null("Content/Keycap")
			expect(cap != null and cap.is_visible_in_tree() and label.is_visible_in_tree()
				and row.get_node("Content/Glyph").is_visible_in_tree()
				and cap.get_global_rect().position.x >= label.get_global_rect().end.x,
				"%s should show its glyph, name and a keycap to the right" % label.text)
			click(row)
			expect_selected(row, "click")
			if cap == null:
				continue
			var printed := cap.text.strip_edges()
			var code := OS.find_keycode_from_string(printed)
			expect(code != KEY_NONE and not keys.has(code), "%s should show a distinct key" % label.text)
			keys[code] = true
			click(rows[(i + 1) % rows.size()])
			expect_selected(rows[(i + 1) % rows.size()], "switching tools before key press")
			key(code)
			expect_selected(row, "displayed key " + printed)


func text_fields_own_input() -> void:
	install_water()
	seed_history()
	backend.take_reply(backend.map_edit({"op": "undo"}))
	backend.take_reply(backend.map_edit({"op": "water_run", "running": true}))
	editor.refresh()
	await select_tab("Water")
	var water_cap: Label = tool_rows()[0].get_node("Content/Keycap")
	var tool_letter := water_cap.text.strip_edges().to_lower()
	await select_tab("Map")
	expect(editor.stage_label.text == "Water" and not editor.undo_button.disabled
		and not editor.redo_button.disabled and not editor.rebuild_button.disabled
		and not editor.run_button.disabled, "Map name setup must leave all shortcut actions available")
	type_without_shortcuts(editor.map_name, "Map name", tool_letter + "zyrp")
	if not editor.panel.is_visible_in_tree():
		key(KEY_TAB)
		await settle_layout()

	await select_tab("Terrain")
	var terrain_cap: Label = tool_rows()[0].get_node("Content/Keycap")
	type_without_shortcuts(editor.seed, "Seed", terrain_cap.text.strip_edges().to_lower() + "zyrp")


func type_without_shortcuts(field: LineEdit, title: String, letters: String) -> void:
	field.clear()
	field.grab_focus()
	expect(field.has_focus(), "%s should have keyboard focus" % title)
	var before := backend.calls.size()
	var armed: String = editor.armed_tool
	for letter in letters:
		key(OS.find_keycode_from_string(letter.to_upper()), letter.unicode_at(0))
	expect(field.text == letters, "%s should receive %s, got %s" % [title, letters, field.text])
	expect(backend.calls.size() == before and editor.armed_tool == armed,
		"%s typing should issue no map requests and leave the tool alone, got %s" % [
			title, backend.calls.slice(before)])
	key(KEY_TAB)
	expect(editor.panel.is_visible_in_tree(), "Tab within %s folded the panel" % title)
	expect(field.text == letters and backend.calls.size() == before and editor.armed_tool == armed,
		"Tab within %s should preserve the entered text, tool and map request count" % title)


func history_controls() -> void:
	expect(editor.undo_button.disabled and editor.redo_button.disabled, "empty history disables both buttons")
	seed_history()
	expect(not editor.undo_button.disabled and editor.redo_button.disabled, "two edits enable only Undo")
	history_action("Undo button", func(): click(editor.undo_button), "undo", Vector2i(1, 1))
	history_action("Redo button", func(): click(editor.redo_button), "redo", Vector2i(2, 0))
	history_action("Z", func(): key(KEY_Z), "undo", Vector2i(1, 1))
	history_action("Y", func(): key(KEY_Y), "redo", Vector2i(2, 0))
	history_action("Ctrl+Z", func(): key(KEY_Z, 0, true), "undo", Vector2i(1, 1))
	history_action("Ctrl+Shift+Z", func(): key(KEY_Z, 0, true, true), "redo", Vector2i(2, 0))
	var before := backend.calls.size()
	key(KEY_Y)
	key(KEY_Z, 0, true, true)
	expect(backend.calls.size() == before, "Redo keys should do nothing with nothing to redo")
	history_action("first Z", func(): key(KEY_Z), "undo", Vector2i(1, 1))
	history_action("second Z", func(): key(KEY_Z), "undo", Vector2i(0, 2))
	before = backend.calls.size()
	key(KEY_Z)
	key(KEY_Z, 0, true)
	expect(backend.calls.size() == before, "Undo keys should do nothing with nothing to undo")


func history_action(title: String, action: Callable, op: String, depth: Vector2i) -> void:
	var before := backend.calls.size()
	action.call()
	editor.refresh()
	var calls := backend.calls.slice(before)
	var state: Dictionary = backend.map_state()["undo"]
	var actual := Vector2i(state["depth"], state["redo_depth"])
	expect(calls.size() == 1 and calls[0]["method"] == "edit" and calls[0]["args"][0]["op"] == op
		and actual == depth, "%s should send one %s and leave depths %s, got %s and %s" % [
			title, op, depth, actual, calls])
	expect(editor.undo_button.disabled == (depth.x == 0) and editor.redo_button.disabled == (depth.y == 0),
		"%s should disable each empty history direction" % title)


func water_page() -> void:
	await select_tab("Water")
	expect(editor.water_stage_label.text.to_lower().contains("dry")
		and not editor.add_water_button.disabled and editor.rebuild_button.disabled,
		"a dry map should show its state and offer Add water")
	var before := backend.calls.size()
	click(editor.add_water_button)
	expect(backend.calls.slice(before).map(func(call): return call["method"]) == ["add_water"],
		"Add water should send precisely one request")
	backend.complete()
	editor.refresh()

	backend.take_reply(backend.map_edit({"op": "hose", "volume_m3": 29.0}))
	var total: float = backend.map_state()["water"]["books"]["total_m3"]
	editor.edit({"op": "water_table", "head_m": 3.25})
	editor.refresh()
	await settle_layout()
	var warnings: Array = editor.panel.find_children("*", "Label", true, false).filter(
		func(label): return label.is_visible_in_tree() and label.text.to_lower().contains("inputs changed"))
	var volume: Label = editor.get_node("%WorldWater")
	var number := volume.text.replace(" ", "")
	expect(editor.water_stage_label.is_visible_in_tree() and editor.water_stage_label.text.to_lower().contains("stale")
		and warnings.size() == 1 and editor.rebuild_note in warnings,
		"stale water should show its state and exactly one warning row, found %d warning labels" % warnings.size())
	expect(volume.is_visible_in_tree() and number.is_valid_float() and number.to_float() == total,
		"world water should be one number for %s m³, got %s" % [total, volume.text])

	before = backend.calls.size()
	click(editor.rebuild_button)
	expect(backend.calls.slice(before).map(func(call): return call["method"]) == ["rebuild_water"],
		"Rebuild should send precisely one request")
	backend.complete()
	editor.refresh()
	await settle_layout()
	expect(not editor.rebuild_note.is_visible_in_tree(), "successful Rebuild should clear the warning row")

	click(editor.run_button)
	editor.refresh()
	expect(backend.map_state()["water"]["running"] and Kit.button_text(editor.run_button).text.strip_edges() == "Pause",
		"starting water should run it and offer Pause")
	var speed = editor.speed_choice
	expect(speed.is_visible_in_tree() and not speed.disabled and speed.options.size() > 1,
		"running water should offer multiple speeds")
	for index in range(speed.index - 1, -1, -1):
		check_speed_step(index, 0.02)
	for index in range(1, speed.options.size()):
		check_speed_step(index, 0.98)
	click(editor.run_button)
	editor.refresh()
	expect(not backend.map_state()["water"]["running"], "Pause should pause the running water")


func check_speed_step(index: int, click_x: float) -> void:
	var speed = editor.speed_choice
	var advertised: float = speed.options[index].trim_suffix("×").to_float()
	var before := backend.calls.size()
	click(speed, Vector2(click_x, 0.5))
	editor.refresh()
	expect(speed.index == index and backend.calls.size() == before + 1
		and is_equal_approx(backend.map_state()["water"]["speed"], advertised),
		"one speed arrow click should select and send offered speed %s" % advertised)



func folded_warning_sources() -> void:
	install_water()
	set_stale()
	key(KEY_TAB)
	expect(visible_warning_count() == 1, "stale water alone should count as one warning")
	editor.edit({"op": "spring", "at": [1, 1, 1], "supply": "core"})
	editor.refresh()
	expect(visible_warning_count() == 2, "stale water and an unseen refusal should count as two, got %d" %
		visible_warning_count())
	key(KEY_TAB)
	expect(editor.status_label.text.contains("no Core") and visible_warning_count() == 1,
		"showing the refusal should clear only its contribution to the warning count")
	key(KEY_TAB)
	backend_complete(backend.map_rebuild_water())
	editor.refresh()
	expect(visible_warning_count() == 0, "clearing stale water should clear the remaining warning")


func developer_menu() -> void:
	install_water()
	var tick := 37
	backend.take_reply(backend.map_edit({"op": "water_step", "ticks": tick}))
	await select_tab("Water")
	var menu: Control = editor.get_node("%DevMenu")
	var books: Label = editor.get_node("%BooksText")
	var dev_tick: Label = editor.get_node("%Tick")
	var brush_water: Label = editor.get_node("%BrushWater")
	var readouts := [books, dev_tick, brush_water]
	expect(not menu.is_visible_in_tree(), "developer menu should start closed")
	var panel_labels: Array[Node] = editor.panel.find_children("*", "Label", true, false)
	expect(panel_labels.all(func(label): return label != books and label != dev_tick and label != brush_water),
		"developer readouts should live outside the tabbed panel")
	for folded in [false, true]:
		if folded:
			key(KEY_TAB)
		push_key(KEY_QUOTELEFT, true)
		expect(menu.is_visible_in_tree() and readouts.all(func(label): return label.is_visible_in_tree())
			and books.text.to_lower().contains("authored net") and books.text.to_lower().contains("residual")
			and dev_tick.text.contains(str(tick)) and not brush_water.text.is_empty(),
			"Backquote should show water books and developer numbers with folded=%s" % folded)
		push_key(KEY_QUOTELEFT, false)
		expect(menu.is_visible_in_tree(), "releasing backquote should leave the developer menu open with folded=%s" % folded)
		expect(editor.panel.is_visible_in_tree() != folded, "Backquote should leave the panel's fold state alone")
		var leaked := panel_labels.filter(func(label):
			var content: String = label.text.to_lower()
			return label.is_visible_in_tree() and (content.contains("authored net") or
				content.contains("water.bin") or content.begins_with("dev · brush water")))
		expect(leaked.is_empty(), "the panel should show no water books or developer numbers")
		key(KEY_QUOTELEFT)
		expect(not menu.is_visible_in_tree(), "a second backquote should close the developer menu")


func brush_size() -> void:
	install_water()
	var slider = editor.size_slider
	var last: int = slider.stops.size() - 1
	expect(not slider.disabled and last > 0, "Terrain should offer a brush slider with several stops")
	click(slider, Vector2(0.02, 0.5))
	expect(slider.index == 0 and editor.brush_radius() == slider.stops[0].to_int(),
		"clicking the near end should choose the first offered radius")
	slider.grab_focus()
	key(KEY_LEFT)
	expect(slider.index == 0, "Left should stop at the first radius")
	key(KEY_RIGHT)
	expect(slider.index == 1 and editor.brush_radius() == slider.stops[1].to_int(),
		"Right should increase the radius by one offered stop")
	click(slider, Vector2(0.98, 0.5))
	expect(slider.index == last and editor.brush_radius() == slider.stops[last].to_int(),
		"clicking the far end should choose the last offered radius")
	key(KEY_RIGHT)
	expect(slider.index == last, "Right should stop at the last radius")
	key(KEY_LEFT)
	expect(slider.index == last - 1, "Left should decrease the radius by one offered stop")

	await select_tab("Water")
	var before: int = editor.brush_radius()
	expect(slider.disabled, "Water has no brush radius and should disable the slider")
	click(slider, Vector2(0.02, 0.5))
	key(KEY_RIGHT)
	expect(editor.brush_radius() == before, "the disabled slider should ignore clicks and size keys")


func layout_reachability() -> void:
	install_water()
	set_stale()
	# Host the editor the way main.gd does: inside `ui`, which WindowFit shrinks as a whole.
	var host := Control.new()
	host.theme = THEME
	host.set_anchors_and_offsets_preset(Control.PRESET_TOP_LEFT)
	host.mouse_filter = Control.MOUSE_FILTER_IGNORE
	root.add_child(host)
	editor.reparent(host, false)
	var canvas: Control = editor.canvas
	var pieces := [canvas.get_node("Pieces/StageFrame"), canvas.get_node("Pieces/BrushFrame"),
		canvas.get_node("FoldFrame")]
	for resolution in [DESKTOP, Vector2i(1280, 720), SMALL, WIDE]:
		root.size = resolution
		WindowFit.apply(host, root.get_visible_rect().size)
		await settle_layout()
		var screen := root.get_visible_rect()
		expect(screen.size == Vector2(resolution), "viewport should actually measure %s, got %s" % [resolution, screen.size])
		var bounds := canvas.get_global_rect()
		expect(bounds.grow(0.5).encloses(screen) and screen.grow(0.5).encloses(bounds),
			"%s fitted canvas should cover the window, got %s" % [resolution, bounds])
		for title in editor.tabs:
			editor.tabs[title].pressed.emit()
			editor.refresh()
			await settle_layout()
			var page: Control = editor.pages[title]
			expect(page.is_visible_in_tree(), "%s page should be visible on selection" % title)
			check_pieces(bounds, pieces + [editor.panel], "%s %s open" % [resolution, title])
			if title == "Water":
				await check_water_scroll(page, bounds)
			var missed := await unreachable_content(page, bounds)
			expect(missed.is_empty(), "%s %s cannot fully reveal %d controls, first: %s" % [
				resolution, title, missed.size(), missed.front() if not missed.is_empty() else "none"])
			key(KEY_TAB)
			await settle_layout()
			expect(not editor.panel.is_visible_in_tree(), "%s %s should fold" % [resolution, title])
			check_pieces(bounds, pieces, "%s %s folded" % [resolution, title])
			key(KEY_TAB)
			await settle_layout()
	editor.reparent(root, false)
	host.free()


## Where the Water page is taller than its room, the mouse wheel reveals the rest.
func check_water_scroll(page: Control, bounds: Rect2) -> void:
	var scrolls := page.find_children("*", "ScrollContainer", true, false)
	expect(not scrolls.is_empty(), "the Water page should have a scrollable area")
	if scrolls.is_empty():
		return
	var scroll: ScrollContainer = scrolls[0]
	var content: Control = scroll.get_child(0)
	if content.size.y <= scroll.size.y + 0.5:
		return
	scroll.scroll_vertical = 0
	await process_frame
	var wheel := InputEventMouseButton.new()
	wheel.button_index = MOUSE_BUTTON_WHEEL_DOWN
	wheel.pressed = true
	wheel.position = scroll.get_global_rect().intersection(bounds).get_center()
	wheel.global_position = wheel.position
	root.push_input(wheel, true)
	await process_frame
	expect(scroll.scroll_vertical > 0, "the mouse wheel should reveal more of the Water page")


func check_pieces(bounds: Rect2, pieces: Array, case: String) -> void:
	for i in pieces.size():
		var piece: Control = pieces[i]
		var rect := piece.get_global_rect()
		expect(piece.is_visible_in_tree() and bounds.encloses(rect),
			"%s places %s outside viewport: %s" % [case, piece.name, rect])
		for j in range(i):
			var other: Control = pieces[j]
			var overlap := rect.intersection(other.get_global_rect())
			expect(not overlap.has_area(), "%s overlaps %s with %s by %s" % [
				case, piece.name, other.name, overlap.size])


func unreachable_content(page: Control, bounds: Rect2) -> Array[String]:
	var missed: Array[String] = []
	for item in page.find_children("*", "Control", true, false):
		if not item.is_visible_in_tree() or item is Container or item is ScrollBar:
			continue
		if item is Label and item.text.is_empty():
			continue
		var clips: Array[Control] = []
		var ancestor := item.get_parent() as Control
		while ancestor != null:
			if ancestor.clip_contents or ancestor is ScrollContainer:
				clips.append(ancestor)
			ancestor = ancestor.get_parent() as Control
		for clip in clips:
			if clip is ScrollContainer and not clip.get_global_rect().grow(PIXEL).encloses(item.get_global_rect()):
				clip.ensure_control_visible(item)
				await process_frame
		var visible_area := bounds
		for clip in clips:
			visible_area = visible_area.intersection(clip.get_global_rect())
		if not visible_area.grow(PIXEL).encloses(item.get_global_rect()):
			missed.append("%s %s clipped by %s" % [
				item.name, item.get_global_rect(), visible_area])
	return missed
