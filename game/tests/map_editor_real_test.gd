extends SceneTree
## Blank -> Save -> Load through the real extension's map session (no fake), on the
## smallest fixed catalog size. The view is a double: no renderer starts.
##
##   godot --headless --path game --script res://tests/map_editor_real_test.gd -- [--maps DIR]

class ViewDouble extends RefCounted:
	var frame_generation := 0
	var lighting_ready := true
	func set_free_camera(_on: bool) -> void:
		pass
	func reset_framing() -> void:
		frame_generation += 1
	func capture(size: Vector2i) -> Image:
		var image := Image.create_empty(size.x, size.y, false, Image.FORMAT_RGBA8)
		image.fill(Color(0.2, 0.4, 0.6))
		return image

var failures := 0
var editor
var maps := ""


func _initialize() -> void:
	var args := OS.get_cmdline_user_args()
	var at := args.find("--maps")
	maps = args[at + 1] if at >= 0 and at + 1 < args.size() else OS.get_cache_dir().path_join("map-ui-2-real-test")
	run.call_deferred()


func check(ok: bool, what: String) -> void:
	print(("PASS " if ok else "FAIL ") + what)
	if not ok:
		failures += 1


func until_idle(timeout_s := 120.0) -> bool:
	var end := Time.get_ticks_msec() + int(timeout_s * 1000.0)
	while editor._working():
		if Time.get_ticks_msec() >= end:
			return false
		await process_frame
		editor.refresh()
	return true


func run() -> void:
	root.size = Vector2i(1920, 1080)
	var main = load("res://main.tscn").instantiate()
	main.settings_path = maps.path_join("shell.cfg")
	main.saves_root = maps.path_join("world-saves")
	main.quit_hook = func(): pass
	root.add_child(main)
	main.world_view.set_process(false)
	editor = main.map_editor
	_clear(maps.path_join("maps"))
	editor.maps_root = maps.path_join("maps")
	editor.setup(main.session, ViewDouble.new())
	check(not editor.using_fake and editor.session == main.session, "the real session is used (map API present)")
	main.menu.buttons["map"].pressed.emit()
	await process_frame
	var smallest := 0
	for i in editor.sizes.size():
		var a: Array = editor.sizes[i]["size"]
		var b: Array = editor.sizes[smallest]["size"]
		if a[0] * a[1] * a[2] < b[0] * b[1] * b[2]:
			smallest = i
	editor.size_choice.index = smallest
	var size: Dictionary = editor.sizes[smallest]
	editor.ground.text = ""
	editor.blank()
	check(await until_idle(), "Blank finishes")
	var map: Dictionary = editor._current_map()
	check(map.get("width") == size["size"][0] and map.get("height") == size["size"][1] and map.get("depth") == size["size"][2],
		"Blank installs a dry map of the catalog size %s (%s)" % [size["id"], map])
	check(editor.state.get("dirty") == true and editor.notices.is_empty(), "a fresh blank is unsaved, with no notices")
	editor.show_tab("Map")
	editor.map_name.text = "Real round trip"
	editor.save_map(true)
	check(await until_idle(), "Save finishes")
	check(editor.status_label.text == "Saved." and editor.state.get("dirty") == false,
		"Save reports success (%s)" % editor.status_label.text)
	var dir: String = editor.maps_root.path_join("Real round trip")
	var parsed = JSON.parse_string(FileAccess.get_file_as_string(dir.path_join("map.json")))
	check(parsed is Dictionary, "map.json is written and parses")
	if parsed is Dictionary:
		var text := JSON.stringify(parsed)
		check(text.contains("Real round trip") and text.contains(str(size["size"][0])) and text.contains(str(size["size"][2])),
			"map.json names the map and its dimensions")
	check(FileAccess.file_exists(dir.path_join("terrain.bin")) and FileAccess.file_exists(dir.path_join("thumb.png")),
		"terrain.bin and the view thumbnail are saved beside it")
	editor.blank()
	await until_idle()
	editor.map_name.text = ""
	# Blank repopulates this tab. Press the row from the current list.
	editor.list_maps()
	var row = null
	for child in editor.load_rows.get_children():
		if not child.has_meta("error") and child.tooltip_text.contains("Real round trip"):
			row = child
	check(row != null, "map_list lists the saved map")
	if row != null:
		row.pressed.emit()
		# The fresh blank is unsaved, so Load asks first (EDITOR-PROMPTS); here it is meant to replace it.
		if main.dialog.is_open() and main.dialog._message.text.begins_with(editor.UNSAVED_FIRST_LINE):
			main.dialog._confirm()
	check(await until_idle(), "Load finishes")
	map = editor._current_map()
	check(editor.status_label.text == "Dry map ready." and map.get("name") == "Real round trip"
		and editor.map_name.text == "Real round trip" and editor.state.get("dirty") == false,
		"Load installs the saved map by name, clean (%s)" % map)
	editor.panel_toggle.pressed.emit()
	editor._begin("map_load", [editor.maps_root.path_join("No such map")], "load")
	await until_idle()
	check(editor.notice_badge.visible and editor.unseen_notices() == 1 and editor.notices[0]["text"].begins_with("map_load"),
		"a real refusal by name lands as a badged notice (%s)" % str(editor.notices))
	print("MAP EDITOR REAL %s (%d failures)" % ["OK" if failures == 0 else "FAILED", failures])
	main.queue_free()
	await process_frame
	quit(0 if failures == 0 else 1)


func _clear(dir: String) -> void:
	if DirAccess.dir_exists_absolute(dir):
		OS.execute("rm", ["-rf", dir])
	DirAccess.make_dir_recursive_absolute(dir)
