extends SceneTree
## APP-QUIT: quitting from the map editor never loses an edit silently. Through the real
## extension's map session on the smallest catalog size; the view is a double, so no
## renderer starts.
##
##   godot --headless --path game --script res://tests/map_editor_quit_test.gd -- [--maps DIR]
##
## The editor has no autosave, so with unsaved changes the menu's Quit and the window's
## close both ask before quitting; Cancel stays in the editor with the edit, and a saved map
## quits at once. Expectations come from the brief: no edit lost silently, the editor's
## existing question style (one confirm and Cancel).

class ViewDouble extends RefCounted:
	var frame_generation := 0
	var lighting_ready := true
	func set_free_camera(_on: bool) -> void:
		pass
	func reset_framing() -> void:
		frame_generation += 1
	func free_pick() -> Dictionary:
		return {}
	func capture(size: Vector2i) -> Image:
		var image := Image.create_empty(size.x, size.y, false, Image.FORMAT_RGBA8)
		image.fill(Color(0.2, 0.4, 0.6))
		return image

var failures := 0
var main
var editor
var maps := ""
var quits := 0


func _initialize() -> void:
	var args := OS.get_cmdline_user_args()
	var at := args.find("--maps")
	maps = args[at + 1] if at >= 0 and at + 1 < args.size() else OS.get_cache_dir().path_join("map-quit-test")
	run.call_deferred()


func check(ok: bool, what: String) -> void:
	print(("PASS " if ok else "FAIL ") + what)
	if not ok:
		failures += 1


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


## A few frames for the shell's _process, which runs the quit once nothing is saving.
func frames(n: int) -> void:
	for i in n:
		await process_frame


func run() -> void:
	root.size = Vector2i(1920, 1080)
	main = load("res://main.tscn").instantiate()
	main.settings_path = maps.path_join("shell.cfg")
	main.saves_root = maps.path_join("world-saves")
	main.quit_hook = func(): quits += 1
	root.add_child(main)
	main.world_view.set_process(false)
	editor = main.map_editor
	_clear(maps.path_join("maps"))
	editor.maps_root = maps.path_join("maps")
	editor.setup(main.session, ViewDouble.new())
	check(not editor.using_fake, "the real session is used (map API present)")
	main.menu.buttons["map"].pressed.emit()
	await process_frame
	var smallest := 0
	for i in editor.sizes.size():
		var a: Array = editor.sizes[i]["size"]
		var b: Array = editor.sizes[smallest]["size"]
		if a[0] * a[1] * a[2] < b[0] * b[1] * b[2]:
			smallest = i
	editor.size_choice.index = smallest
	editor.ground.text = ""
	editor.blank()
	check(await idle(), "Blank finishes")
	editor.show_tab("Map")
	editor.map_name.text = "Quit test"
	editor.save_map(true)
	check(await idle() and editor.state.get("dirty") == false, "the map is saved and clean")
	var terrain: String = editor.maps_root.path_join("Quit test").path_join("terrain.bin")
	var before := FileAccess.get_file_as_bytes(terrain)
	check(not before.is_empty(), "the clean map's terrain is on disk")

	# A clean map quits at once: there is nothing to lose.
	main.request_quit()
	await frames(3)
	check(quits == 1 and not main.dialog.is_open(), "a saved map quits without a question (quits %d)" % quits)
	main.quit_after_save = false
	quits = 0

	# One edit: rock painted on a column of the dry map.
	editor.edit({"op": "paint", "material": "rock", "depth": 1, "radius": 1, "stroke": 1,
		"samples": [[1, 1, 1]], "dt_s": 0.1, "end": true})
	check(await idle(), "the paint edit lands")
	check(editor.notices.is_empty(), "the edit is not refused (%s)" % str(editor.notices))
	check(editor.unsaved(), "the edit leaves the map unsaved")

	# The menu's Quit path (request_quit) asks, and quits nothing while it asks.
	main.request_quit()
	await frames(3)
	check(main.dialog.is_open() and main.dialog._message.text.contains("unsaved changes")
		and main.dialog._ok_label.text.strip_edges() == "Quit without saving",
		"quitting with an unsaved edit asks (\"%s\")" % main.dialog._message.text)
	check(quits == 0 and not main.quit_after_save, "nothing quits while the question is open")
	main.dialog.cancel()
	await frames(3)
	check(quits == 0 and main.editor_mode and editor.visible and editor.unsaved()
		and not editor._current_map().is_empty(), "Cancel stays in the editor with the edit")

	# Closing the window is the same question.
	main._notification(Node.NOTIFICATION_WM_CLOSE_REQUEST)
	await frames(3)
	check(main.dialog.is_open() and quits == 0, "closing the window asks the same question")
	main.dialog._confirm()
	await frames(5)
	check(quits == 1, "Quit without saving quits (quits %d)" % quits)
	main.quit_after_save = false
	quits = 0

	# Saving from the editor first, then quitting, keeps the edit in what was saved.
	main.dialog.cancel()
	editor.save_map(true)
	check(await idle() and not editor.unsaved(), "saving in the editor clears the unsaved state")
	main.request_quit()
	await frames(3)
	check(quits == 1 and not main.dialog.is_open(), "the saved edit quits at once")
	var after := FileAccess.get_file_as_bytes(terrain)
	check(not after.is_empty() and after != before, "the edit is in what was saved (terrain %d -> %d bytes, changed)" % [before.size(), after.size()])

	print("MAP EDITOR QUIT %s (%d failures)" % ["OK" if failures == 0 else "FAILED", failures])
	main.queue_free()
	await process_frame
	quit(0 if failures == 0 else 1)


func _clear(dir: String) -> void:
	if not DirAccess.dir_exists_absolute(dir):
		return
	for sub in DirAccess.get_directories_at(dir):
		_clear(dir.path_join(sub))
	for file in DirAccess.get_files_at(dir):
		DirAccess.remove_absolute(dir.path_join(file))
	DirAccess.remove_absolute(dir)
