extends SceneTree
## Real editor -> saved-map card -> living world, on labd's hidden GPU display.

var main
var out := ""
var failures := 0


func _initialize() -> void:
	var args := OS.get_cmdline_user_args()
	var at := args.find("--out")
	if at >= 0 and at + 1 < args.size():
		out = args[at + 1]
	run.call_deferred()


func check(ok: bool, what: String) -> bool:
	print(("PASS " if ok else "FAIL ") + what)
	if not ok:
		failures += 1
	return ok


func until(condition: Callable, seconds: float) -> bool:
	var end := Time.get_ticks_msec() + int(seconds * 1000.0)
	while not condition.call():
		if Time.get_ticks_msec() >= end:
			return false
		await process_frame
	return true


func shot(name: String) -> void:
	for frame in 6:
		await process_frame
	await RenderingServer.frame_post_draw
	var image := root.get_texture().get_image()
	check(image.get_size() == Vector2i(1920, 1080), "1920×1080 picture: " + name)
	image.save_png(out.path_join(name + ".png"))
	print("SHOT ", out.path_join(name + ".png"))


func fingerprint(dir: String) -> Dictionary:
	var files := {}
	for name in DirAccess.get_files_at(dir):
		var path := dir.path_join(name)
		files[name] = [FileAccess.get_sha256(path), FileAccess.get_modified_time(path)]
	return files


func run() -> void:
	if out == "":
		quit(2)
		return
	root.size = Vector2i(1920, 1080)
	DirAccess.make_dir_recursive_absolute(out)
	main = load("res://main.tscn").instantiate()
	main.settings_path = out.path_join("shell.cfg")
	main.saves_root = out.path_join("world-saves")
	main.quit_hook = func(): pass
	root.add_child(main)
	var editor = main.map_editor
	editor.maps_root = out.path_join("maps")
	main.picker.maps_root = editor.maps_root
	main.menu.buttons["map"].pressed.emit()
	await process_frame
	check(not editor.using_fake, "real Map Editor session")
	for i in editor.sizes.size():
		if editor.sizes[i]["id"] == "terrarium":
			editor.size_choice.index = i
	editor.preset_choice.index = 0
	editor.seed.text = "7"
	editor.generate()
	if not check(await until(func(): editor.refresh(); return not editor._working(), 180.0), "Map Editor generates dry terrain"):
		finish()
		return
	if not check(await until(func(): editor.refresh(); return editor._view_ready(), 120.0), "editor draws the map for its thumbnail"):
		finish()
		return
	editor.show_tab("Map")
	editor.map_name.text = "Terrarium garden"
	editor.save_map(true)
	if not check(await until(func(): editor.refresh(); return not editor._working(), 60.0)
		and editor.status_label.text == "Saved.", "Map Editor saves terrain and view thumbnail"):
		finish()
		return
	var dir: String = editor.maps_root.path_join("Terrarium garden")
	var before := fingerprint(dir)
	var info: Dictionary = main.session.map_info(dir)
	main.close_map_editor()
	main._on_menu("new")
	main.picker.select("terrarium", "saved_maps")
	main.picker.focus_first()
	check(main.picker._cards.size() == 1 and main.picker._cards[0].has("texture"), "New world shows the map saved by the editor")
	await shot("a-saved-map-card")
	main.picker._pick(0)
	if not check(await until(func(): return not main.picker.is_founding(), 240.0), "map founding finishes"):
		finish()
		return
	if not check(main.session.founding().get("state") == "done", "saved map founds a living world: " + str(main.session.founding().get("error", ""))):
		finish()
		return
	main.session.pause()
	check(await until(func(): return (main.world_view.frame_generation == main.session.status()["generation"]
		and main.world_view.lighting_ready), 120.0), "founded world's frame arrives")
	var view: Dictionary = main.session.take_view()
	check(view.get("dims") == Vector3i(info["width"], info["height"], info["depth"]), "world has the saved map dimensions")
	check(not String(main.session.home()).begins_with(dir) and String(main.session.home()) != "", "world has a separate save home")
	check(before == fingerprint(dir), "source map bytes and timestamps unchanged after founding")
	check(await until(func(): return main.busy() == "", 60.0), "initial world autosave finishes")
	check(not main.saves.list(main.session).is_empty(), "world autosave is listed in world saves")
	main.close_all()
	await shot("b-founded-world")
	check(before == fingerprint(dir), "source map unchanged after autosave")
	finish()


func finish() -> void:
	print("NEW WORLD MAP SHOTS %s (%d failures)" % ["OK" if failures == 0 else "FAILED", failures])
	main.queue_free()
	await process_frame
	quit(0 if failures == 0 else 1)
