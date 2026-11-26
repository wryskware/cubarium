extends SceneTree
## MAP-UI-2: the Map Editor on the real session and renderer, driven without input. Needs a
## renderer, so it runs on a private display (never on Wrysk's screen):
##   CUBARIUM_GODOT_GPU=1 scripts/hidden.sh godot --path game --resolution 1920x1080 \
##       --script res://tests/map_editor_real_shots.gd -- --out DIR [--size w512] [--seed 1]
## With --layout-k, writes the Water page open and folded over the same live map.
## Writes DIR/a-generated-terrain-tab.png (catalog default terrain preset, Terrain tab),
## b-panel-hidden.png, c-map-tab-saved.png (Map tab with the saved map listed) and
## d-badge-failed-load.png (panel hidden after a forced failed load). Maps go to DIR/maps.

var main
var editor
var out := ""
var size := "w512"
var seed := "1"
var failures := 0


func _initialize() -> void:
	var args := OS.get_cmdline_user_args()
	for k in ["--out", "--size", "--seed"]:
		var at := args.find(k)
		if at >= 0 and at + 1 < args.size():
			match k:
				"--out": out = args[at + 1]
				"--size": size = args[at + 1]
				"--seed": seed = args[at + 1]
	run.call_deferred()


func check(ok: bool, what: String) -> void:
	print(("PASS " if ok else "FAIL ") + what)
	if not ok:
		failures += 1


func until(condition: Callable, timeout_s: float) -> bool:
	var end := Time.get_ticks_msec() + int(timeout_s * 1000.0)
	while not condition.call():
		if Time.get_ticks_msec() >= end:
			return false
		await process_frame
	return true


## A few quiet process frames so the drawn frame has landed.
func settle() -> void:
	var view = main.world_view
	var last: int = view.frames_shown
	var quiet := 0
	var end := Time.get_ticks_msec() + 20000
	while quiet < 8 and Time.get_ticks_msec() < end:
		await process_frame
		if view.frames_shown == last:
			quiet += 1
		else:
			quiet = 0
			last = view.frames_shown


func shot(name: String) -> void:
	for frame in 4:
		await process_frame
	await RenderingServer.frame_post_draw
	var image := root.get_texture().get_image()
	var path := out.path_join(name + ".png")
	image.save_png(path)
	print("SHOT %s %s badge=%s panel=%s status=%s" % [path, image.get_size(), editor.notice_badge.visible,
		editor.panel.visible, editor.status_label.text.replace("\n", " | ")])


func run() -> void:
	if out == "":
		quit(2)
		return
	DirAccess.make_dir_recursive_absolute(out.path_join("maps"))
	root.size = Vector2i(1920, 1080)
	main = load("res://main.tscn").instantiate()
	main.settings_path = out.path_join("shell.cfg")
	main.saves_root = out.path_join("world-saves")
	main.quit_hook = func(): pass
	root.add_child(main)
	editor = main.map_editor
	editor.maps_root = out.path_join("maps")
	await process_frame
	check(not editor.using_fake, "the real session is used")
	main.menu.buttons["map"].pressed.emit()
	await process_frame
	for i in editor.sizes.size():
		if editor.sizes[i]["id"] == size:
			editor.size_choice.index = i
	# The preset list's first entry is the catalog's default (the size's own config table).
	editor.preset_choice.index = 0
	print("PRESET ", editor.terrains[0])
	editor.seed.text = seed
	var shown: int = main.world_view.frames_shown
	var asked := Time.get_ticks_msec()
	# This shot series uses the free three-quarter overview.
	Input.warp_mouse(Vector2(610, 520))
	main.world_view.set_camera_locked(false)
	editor.generate()
	check(await until(func(): editor.refresh(); return not editor._working(), 270.0), "Generate finishes")
	print("TIMING generate %d ms; map %s; status %s" % [Time.get_ticks_msec() - asked, editor._current_map(), editor.status_label.text])
	check(await until(func(): editor.refresh(); return main.world_view.frames_shown > shown and editor._view_ready(), 180.0),
		"the generated map is drawn")
	await settle()
	var view = main.world_view
	check(view.frame_free and view.material == null and view.size == Vector2(root.size),
		"free world frame fills the viewport without the strip shader")
	var camera: Dictionary = view.renderer.free_camera()
	print("CAMERA ", camera, " raster=", view.raster_size, " view=", view.size)
	print("EDITOR SKY ", main.session.take_view().get("sky", {}))
	check(not camera.is_empty() and float(camera.get("pitch", 0)) > 0.0
		and float(camera.get("yaw", 0)) != 0.0, "map starts in an elevated three-quarter overview")
	if "--layout-k" in OS.get_cmdline_user_args():
		await capture_layout()
		main.queue_free()
		await process_frame
		quit(0 if failures == 0 else 1)
		return
	editor.show_tab("Terrain")
	await shot("a-generated-terrain-tab")
	editor.toggle_panel()
	await settle()
	await shot("b-panel-hidden")
	editor.toggle_panel()
	editor.show_tab("Map")
	editor.map_name.text = "Generated %s seed %s" % [size, seed]
	editor.save_map(true)
	check(await until(func(): editor.refresh(); return not editor._working(), 120.0), "Save finishes")
	check(editor.status_label.text == "Saved.", "Save reports success (%s)" % editor.status_label.text)
	editor.list_maps()
	await shot("c-map-tab-saved")
	editor.toggle_panel()
	editor._begin("map_load", [editor.maps_root.path_join("No such map")], "load")
	check(await until(func(): editor.refresh(); return not editor._working(), 60.0), "the forced load is refused")
	check(editor.notice_badge.visible, "the badge shows after a forced failed load")
	await settle()
	await shot("d-badge-failed-load")
	print("MAP EDITOR REAL SHOTS %s (%d failures)" % ["OK" if failures == 0 else "FAILED", failures])
	main.queue_free()
	await process_frame
	quit(0 if failures == 0 else 1)


func capture_layout() -> void:
	editor.show_tab("Water")
	editor.add_water()
	check(await until(func(): return not editor._working(), 90.0) and editor._wet(), "water prepared")
	if not editor._wet():
		return
	editor.toggle_run()
	check(await until(func(): return editor._water_state().get("running", false), 10.0), "water running")
	var head_m: float = editor._water_state()["inputs"]["water_table_head_m"]
	editor.table_field.text = str(head_m + 0.125)
	editor.set_water_table()
	check(await until(func(): return editor._water_state().get("stage") == "stale", 10.0), "real input change warns")
	editor.arm("Hose")
	# Adding water installs a new generation. Wait for its overview to reach the
	# screen so both pictures are taken on the same terrain and camera.
	var view = main.world_view
	var shown: int = view.frames_shown
	view.frame_map(editor._current_map())
	check(await until(func(): return view.frames_shown >= shown + 6 and view.map_framing_ready(), 60.0),
		"the wet generation's overview is drawn")
	if root.gui_get_focus_owner():
		root.gui_get_focus_owner().release_focus()
	await shot("open")
	editor.toggle_panel()
	if root.gui_get_focus_owner():
		root.gui_get_focus_owner().release_focus()
	await shot("folded")
