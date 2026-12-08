extends SceneTree
## EDITOR-PROMPTS: the Map Editor asks before it drops unsaved map work.
##
##   godot --headless --path game --script res://tests/map_editor_unsaved_prompt_test.gd -- [--maps DIR]
##
## Expectations come from Wrysk's decision (2026-11-30, design/ui/design-language.md, "Layout notes": "Map Editor
## unsaved-changes prompt"): "prompt before dropping unsaved edits on Back to title, Esc, Load,
## Blank, and Generate, matching the app Quit prompt." So, for each of the five: with unsaved
## work the app's one dialog asks, its first line the Quit prompt's ("This map has unsaved
## changes."); Cancel keeps the map, its unsaved state, the armed tool, the tab, the panel and
## the focused control; confirming does the action; with nothing unsaved no question is asked
## and the action runs. Plus: work in flight counts as unsaved; a second request while the
## question is open neither stacks nor replaces it; a save landing under the question still
## lets the confirm act; a running request still refuses Blank and Generate without asking; the
## pad's Start and B leave as Esc does; Quit takes over the dialog from under the question.
##
## Part A uses the real extension's map session (Load of the map already open); part B the
## scripted session (tests/map_session_fake.gd), whose requests stay in flight until the test
## completes them. The view is a double: no renderer starts.

const Fake := preload("res://tests/map_session_fake.gd")
const Kit := preload("res://ui/colony/colony_kit.gd")

class ViewDouble extends RefCounted:
	var frame_generation := 0
	var lighting_ready := true
	var tool = null
	var pick := {}
	var resets := 0
	func set_free_camera(_on: bool) -> void:
		pass
	func reset_framing() -> void:
		resets += 1
		frame_generation += 1
	func free_pick() -> Dictionary:
		return pick.duplicate()
	func capture(size: Vector2i) -> Image:
		var image := Image.create_empty(size.x, size.y, false, Image.FORMAT_RGBA8)
		image.fill(Color(0.2, 0.4, 0.6))
		return image

const FIRST_LINE := "This map has unsaved changes."

var failures := 0
var main
var editor
var view
var fake
var maps := ""
var quits := 0


func _initialize() -> void:
	var args := OS.get_cmdline_user_args()
	var at := args.find("--maps")
	maps = args[at + 1] if at >= 0 and at + 1 < args.size() else OS.get_cache_dir().path_join("map-editor-unsaved-prompt-test")
	run.call_deferred()


func check(ok: bool, what: String) -> void:
	print(("PASS " if ok else "FAIL ") + what)
	if not ok:
		failures += 1


func frames(n: int) -> void:
	for i in n:
		await process_frame


func until(cond: Callable, timeout_s := 60.0) -> bool:
	var end := Time.get_ticks_msec() + int(timeout_s * 1000.0)
	while not cond.call():
		if Time.get_ticks_msec() >= end:
			return false
		await process_frame
		editor.refresh()
	return true


func idle() -> bool:
	return await until(func(): return not editor._working() and editor.edit_tickets.is_empty())


## The dialog is open on the unsaved question whose second line is `line`.
func asking(line: String) -> bool:
	return main.dialog.is_open() and main.dialog._message.text == FIRST_LINE + "\n\n" + line


func ok_text() -> String:
	return main.dialog._ok_label.text.strip_edges()


func key(code: Key) -> void:
	for down in [true, false]:
		var event := InputEventKey.new()
		event.keycode = code
		event.physical_keycode = code
		event.pressed = down
		root.push_input(event, true)


func pad(button: JoyButton) -> void:
	for down in [true, false]:
		var event := InputEventJoypadButton.new()
		event.button_index = button
		event.pressed = down
		root.push_input(event, true)


func back_button() -> BaseButton:
	return editor.pages["Map"].get_child(-1)


func load_row(title: String) -> BaseButton:
	for row in editor.load_rows.get_children():
		if Kit.button_text(row).text == title:
			return row
	return null


## Requests of these kinds the scripted session has been sent.
func sent(ops: Array) -> int:
	return fake.calls.filter(func(c): return c["method"] in ops).size()


func run() -> void:
	root.size = Vector2i(1920, 1080)
	main = load("res://main.tscn").instantiate()
	main.settings_path = maps.path_join("shell.cfg")
	main.saves_root = maps.path_join("world-saves")
	main.quit_hook = func(): quits += 1
	root.add_child(main)
	main.world_view.set_process(false)
	await frames(2)
	editor = main.map_editor
	view = ViewDouble.new()
	_clear(maps.path_join("maps"))
	editor.maps_root = maps.path_join("maps")
	editor.setup(main.session, view)
	if editor.using_fake:
		check(false, "the real extension's map session is present")
	else:
		await part_a()
	await part_b()
	print("MAP EDITOR UNSAVED PROMPT %s (%d failures)" % ["OK" if failures == 0 else "FAILED", failures])
	main.queue_free()
	await process_frame
	quit(0 if failures == 0 else 1)


## Part A, the real session: a saved map, one edit, then Load of that same map.
func part_a() -> void:
	main.menu.buttons["map"].pressed.emit()
	await frames(2)
	check(main.editor_mode, "A: the map editor is open")
	var smallest := 0
	for i in editor.sizes.size():
		var a: Array = editor.sizes[i]["size"]
		var b: Array = editor.sizes[smallest]["size"]
		if a[0] * a[1] * a[2] < b[0] * b[1] * b[2]:
			smallest = i
	editor.size_choice.index = smallest
	editor.ground.text = ""
	editor.blank()
	check(not main.dialog.is_open(), "A: Blank with no map asks nothing")
	check(await idle(), "A: Blank finishes")
	editor.show_tab("Map")
	editor.map_name.text = "Prompt test"
	editor.save_map(true)
	check(await idle() and not editor.unsaved(), "A: the map is saved and nothing is unsaved")
	editor.list_maps()
	var row := load_row("Prompt test")
	check(row != null, "A: the saved map is in the load list")
	if row == null:
		return
	editor.edit({"op": "paint", "material": "rock", "depth": 1, "radius": 1, "stroke": 1,
		"samples": [[2, 2, 1]], "dt_s": 0.1, "end": true})
	check(await idle() and editor.unsaved(), "A: one paint edit leaves the map unsaved")
	row.grab_focus()
	row.pressed.emit()
	await frames(2)
	check(asking("Load \"Prompt test\" without saving?") and ok_text() == "Load without saving" and editor.ticket < 0,
		"A: Load of the map already open, with an unsaved edit, asks and sends nothing")
	main.dialog._cancel.pressed.emit()
	await frames(2)
	check(not main.dialog.is_open() and editor.unsaved() and editor.ticket < 0 and main.editor_mode,
		"A: Cancel keeps the edit unsaved and loads nothing")
	check(row.has_focus(), "A: Cancel gives the focus back to the load list row")
	row.pressed.emit()
	await frames(2)
	main.dialog._ok.pressed.emit()
	check(not main.dialog.is_open() and editor.operation == "load", "A: confirming loads the map")
	check(await idle() and not editor.unsaved(), "A: the reloaded map is the saved one, nothing unsaved")
	back_button().pressed.emit()
	await frames(2)
	check(not main.dialog.is_open() and not main.editor_mode and main.menu.visible,
		"A: Back to title with nothing unsaved leaves at once, no question")


## Part B, the scripted session.
func part_b() -> void:
	if not main.editor_mode:
		main.menu.buttons["map"].pressed.emit()
		await frames(2)
	fake = Fake.new()
	editor.setup(fake, view)
	check(not editor.using_fake and editor.session == fake, "B: the editor runs on the scripted session")
	editor.size_choice.index = 0
	editor.ground.text = ""
	editor.blank()
	fake.complete()
	editor.refresh()
	_mark_saved()
	check(not editor._current_map().is_empty() and not editor.unsaved(), "B: a blank map, saved, nothing unsaved")

	await _nothing_unsaved()
	await _each_with_unsaved()
	await _edge_cases()


## With nothing unsaved, each of the five runs at once.
func _nothing_unsaved() -> void:
	var before := sent(["blank"])
	editor.blank()
	check(not main.dialog.is_open() and sent(["blank"]) == before + 1, "B clean: Blank runs with no question")
	fake.complete()
	editor.refresh()
	_mark_saved()
	before = sent(["generate"])
	editor.seed.text = "7"
	editor.generate()
	check(not main.dialog.is_open() and sent(["generate"]) == before + 1, "B clean: Generate runs with no question")
	fake.complete()
	editor.refresh()
	_mark_saved()
	editor.show_tab("Map")
	before = sent(["load"])
	load_row("Fake map").pressed.emit()
	check(not main.dialog.is_open() and sent(["load"]) == before + 1, "B clean: Load runs with no question")
	fake.complete()
	editor.refresh()
	back_button().pressed.emit()
	await frames(2)
	check(not main.dialog.is_open() and not main.editor_mode, "B clean: Back to title leaves with no question")
	await _reopen()
	key(KEY_ESCAPE)
	await frames(2)
	check(not main.dialog.is_open() and not main.editor_mode, "B clean: Esc leaves with no question")
	await _reopen()


## With an unsaved edit: each asks; Cancel keeps everything; confirming acts.
func _each_with_unsaved() -> void:
	# Blank, with a tool armed and the Blank button focused.
	await _dirty()
	editor.show_tab("Terrain")
	editor.arm("Raise")
	var map_before: Dictionary = editor._current_map().duplicate(true)
	var resets: int = view.resets
	var before := sent(["blank"])
	editor.blank_button.grab_focus()
	editor.blank_button.pressed.emit()
	await frames(2)
	check(asking("Start a blank map without saving?") and ok_text() == "Blank without saving" and sent(["blank"]) == before,
		"B Blank: asks, sends nothing (\"%s\" / \"%s\")" % [main.dialog._message.text.replace("\n", " | "), ok_text()])
	main.dialog._cancel.pressed.emit()
	await frames(2)
	check(not main.dialog.is_open() and sent(["blank"]) == before and editor.unsaved() and editor._current_map() == map_before,
		"B Blank: Cancel keeps the map and its unsaved state")
	check(editor.armed_tool == "Raise" and editor.tab == "Terrain" and editor.panel.visible and view.resets == resets
		and editor.blank_button.has_focus(), "B Blank: Cancel keeps the tool, the tab, the panel, the camera and the focus")
	editor.blank_button.pressed.emit()
	await frames(2)
	main.dialog._ok.pressed.emit()
	check(not main.dialog.is_open() and sent(["blank"]) == before + 1 and editor.operation == "blank", "B Blank: confirming blanks the map")
	fake.complete()
	editor.refresh()
	editor.disarm()

	# Generate with an empty seed: Cancel must not fill it in.
	await _dirty()
	editor.seed.text = ""
	before = sent(["generate"])
	editor.generate_button.grab_focus()
	editor.generate_button.pressed.emit()
	await frames(2)
	check(asking("Generate a new map without saving?") and ok_text() == "Generate without saving" and sent(["generate"]) == before,
		"B Generate: asks, sends nothing")
	main.dialog.cancel()
	await frames(2)
	check(sent(["generate"]) == before and editor.unsaved() and editor.seed.text == "" and editor.generate_button.has_focus(),
		"B Generate: Cancel keeps the map unsaved, the seed empty and the focus")
	editor.generate_button.pressed.emit()
	await frames(2)
	main.dialog._confirm()
	check(sent(["generate"]) == before + 1 and editor.seed.text.is_valid_int(), "B Generate: confirming generates (a seed chosen then)")
	fake.complete()
	editor.refresh()

	# A bad seed is refused before any question.
	await _dirty()
	editor.seed.text = "-3"
	editor.generate()
	check(not main.dialog.is_open() and editor._message.contains("Seed must"), "B Generate: a bad seed is refused without asking")
	editor.seed.text = "9"

	# Load.
	editor.show_tab("Map")
	var row := load_row("Fake map")
	before = sent(["load"])
	row.grab_focus()
	row.pressed.emit()
	await frames(2)
	check(asking("Load \"Fake map\" without saving?") and ok_text() == "Load without saving" and sent(["load"]) == before,
		"B Load: asks, sends nothing")
	main.dialog.cancel()
	await frames(2)
	check(sent(["load"]) == before and editor.unsaved() and editor.tab == "Map" and row.has_focus(),
		"B Load: Cancel keeps the map unsaved, the Map tab and the selected row")
	row.pressed.emit()
	await frames(2)
	main.dialog._confirm()
	fake.complete()
	editor.refresh()
	check(sent(["load"]) == before + 1 and not editor.unsaved(), "B Load: confirming loads the saved map")

	# Back to title.
	await _dirty()
	back_button().grab_focus()
	back_button().pressed.emit()
	await frames(2)
	check(asking("Leave without saving?") and ok_text() == "Leave without saving" and main.editor_mode,
		"B Back to title: asks and stays")
	main.dialog.cancel()
	await frames(2)
	check(main.editor_mode and editor.visible and editor.unsaved() and back_button().has_focus(),
		"B Back to title: Cancel stays in the editor, unsaved, focus kept")
	back_button().pressed.emit()
	await frames(2)
	main.dialog._confirm()
	await frames(2)
	check(not main.dialog.is_open() and not main.editor_mode and main.menu.visible, "B Back to title: confirming leaves to the title")
	await _reopen()

	# Esc: asks; Esc again cancels the question (it does not leave); confirming leaves.
	await _dirty()
	key(KEY_ESCAPE)
	await frames(2)
	check(asking("Leave without saving?") and main.editor_mode, "B Esc: asks and stays")
	key(KEY_ESCAPE)
	await frames(2)
	check(not main.dialog.is_open() and main.editor_mode and editor.unsaved(), "B Esc: Esc on the question cancels it and stays, unsaved")
	key(KEY_ESCAPE)
	await frames(2)
	main.dialog._confirm()
	await frames(2)
	check(not main.editor_mode and main.menu.visible, "B Esc: confirming leaves to the title")
	await _reopen()


func _edge_cases() -> void:
	# An edit still in flight on a clean map counts as unsaved.
	_mark_saved()
	editor.edit({"op": "paint", "material": "rock", "depth": 1, "radius": 1, "stroke": 30,
		"samples": [[5, 5, 1]], "dt_s": 0.1, "end": true})
	check(not editor.edit_tickets.is_empty() and not fake.map_state().get("dirty", true), "B edge: a paint edit is in flight on a clean map")
	var before := sent(["blank"])
	editor.blank()
	await frames(1)
	check(asking("Start a blank map without saving?") and sent(["blank"]) == before, "B edge: Blank with an edit in flight asks")
	main.dialog.cancel()
	fake.advance(0.0)
	await idle()

	# One question at a time: further requests while it is open neither stack nor replace it.
	await _dirty()
	editor.blank()
	await frames(1)
	var counts := sent(["blank", "generate", "load"])
	editor.generate()
	editor.blank()
	editor.show_tab("Map")
	load_row("Fake map").pressed.emit()
	back_button().pressed.emit()
	main.leave_map_editor()
	await frames(2)
	check(asking("Start a blank map without saving?") and sent(["blank", "generate", "load"]) == counts and main.editor_mode,
		"B edge: requests while the question is open keep the one question and send nothing")
	main.dialog.cancel()
	await frames(1)
	check(not main.dialog.is_open() and main.editor_mode and editor.unsaved(), "B edge: one Cancel closes it; nothing left behind")

	# The map saved between the question and the answer: confirming still acts; the save stays.
	editor.blank()
	await frames(1)
	_mark_saved()
	check(asking("Start a blank map without saving?") and not editor.unsaved(), "B edge: the map is saved under the open question")
	before = sent(["blank"])
	main.dialog._confirm()
	check(sent(["blank"]) == before + 1 and fake.saved.has(editor.maps_root.path_join("Fake map")),
		"B edge: confirming after the save blanks, and the saved map is kept")
	fake.complete()
	editor.refresh()
	await _dirty()
	back_button().pressed.emit()
	await frames(1)
	_mark_saved()
	main.dialog._confirm()
	await frames(2)
	check(not main.editor_mode, "B edge: Back confirmed after a save under the question leaves")
	await _reopen()

	# A running request: Blank, Generate and Load are refused as before, with no question.
	await _dirty()
	editor.blank(true)
	check(editor._working(), "B edge: a blank is running on an unsaved map")
	counts = sent(["blank", "generate", "load"])
	editor.blank()
	editor.seed.text = "11"
	editor.generate()
	editor.load_map(editor.maps_root.path_join("Fake map"), "Fake map")
	await frames(1)
	check(not main.dialog.is_open() and sent(["blank", "generate", "load"]) == counts,
		"B edge: while a request runs, Blank, Generate and Load are refused without asking")
	# Leaving is not refused by a running request: with its result unsaved it asks.
	key(KEY_ESCAPE)
	await frames(1)
	check(asking("Leave without saving?"), "B edge: Esc while a request runs asks")
	main.dialog.cancel()
	fake.complete()
	editor.refresh()

	# The pad: Start asks like Esc, B on the question cancels it, B in the editor asks too.
	await _dirty()
	pad(JOY_BUTTON_START)
	await frames(2)
	check(asking("Leave without saving?") and main.editor_mode, "B pad: Start asks and stays")
	pad(JOY_BUTTON_B)
	await frames(2)
	check(not main.dialog.is_open() and main.editor_mode and editor.unsaved(), "B pad: B on the question cancels it")
	pad(JOY_BUTTON_B)
	await frames(2)
	check(asking("Leave without saving?"), "B pad: B in the editor asks")
	main.dialog._confirm()
	await frames(2)
	check(not main.editor_mode, "B pad: confirming leaves")
	await _reopen()

	# Esc while typing in a field stays the field's: no question, no leaving.
	await _dirty()
	editor.show_tab("Terrain")
	editor.seed.grab_focus()
	key(KEY_ESCAPE)
	await frames(2)
	check(not main.dialog.is_open() and main.editor_mode, "B typing: Esc in the seed field neither asks nor leaves")
	editor.blank_button.grab_focus()

	# Quit from the editor still asks; from under one of the new questions it takes the dialog.
	main.request_quit()
	await frames(2)
	check(main.dialog.is_open() and main.dialog._message.text == FIRST_LINE + "\n\nQuit without saving?" and quits == 0,
		"B quit: the app Quit prompt still asks in the editor")
	main.dialog.cancel()
	await frames(2)
	editor.blank()
	await frames(1)
	main.request_quit()
	await frames(2)
	check(main.dialog.is_open() and main.dialog._message.text.ends_with("Quit without saving?")
		and ok_text() == "Quit without saving" and quits == 0, "B quit: Quit from under the Blank question replaces it")
	main.dialog.cancel()
	await frames(2)
	check(not main.dialog.is_open() and main.editor_mode and quits == 0, "B quit: one Cancel closes it, no question left behind")
	editor.blank()
	await frames(1)
	main.request_quit()
	await frames(2)
	before = sent(["blank"])
	main.dialog._confirm()
	await frames(10)
	check(quits == 1 and sent(["blank"]) == before, "B quit: confirming quits once and does not blank (quits %d)" % quits)
	main.quit_after_save = false
	quits = 0


## An unsaved paint edit on the current map, answered and taken.
func _dirty() -> void:
	editor.edit({"op": "paint", "material": "soil", "depth": 1, "radius": 1, "stroke": randi() % 100000 + 100,
		"samples": [[3, 3, 1]], "dt_s": 0.1, "end": true})
	fake.advance(0.0)
	await idle()
	if not editor.unsaved():
		check(false, "B: a paint edit leaves the map unsaved")


func _reopen() -> void:
	main.menu.buttons["map"].pressed.emit()
	await frames(2)
	editor.refresh()
	if not main.editor_mode or editor.session != fake:
		check(false, "B: the editor reopens on the scripted session")


## Make the scripted session's map clean, saved as "Fake map" in the editor's maps root.
func _mark_saved() -> void:
	fake.map_save(editor.maps_root.path_join("Fake map"), "Fake map", PackedByteArray())
	fake.complete()
	editor.refresh()


func _clear(dir: String) -> void:
	if not DirAccess.dir_exists_absolute(dir):
		return
	for sub in DirAccess.get_directories_at(dir):
		_clear(dir.path_join(sub))
	for file in DirAccess.get_files_at(dir):
		DirAccess.remove_absolute(dir.path_join(file))
	DirAccess.remove_absolute(dir)
