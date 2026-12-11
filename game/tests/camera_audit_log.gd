extends SceneTree
## Orbit-camera audit. Run through lab quick and scripts/hidden.sh, with XDG_DATA_HOME
## inside a fresh CAMERA_AUDIT_DIR. Output is a CSV of the requested and delivered cameras.
## Coordinates are in voxels, angles in degrees, and timestamps in monotonic microseconds.

const WORLD := """threads = 2
lighting = 'lit'
[world]
width = 128
height = 64
depth = 48
voxel_m = 0.125
[world.landform]
preset = 'default'
[world.landform.water]
min_lake_m2 = 0.0
min_tier_pools = 0
[world.founding]
water_preroll = 'simulate'
"""
var main
var view
var session
var csv: FileAccess
var label := "setup"
var phase := ""
var failed := false
var mid: Vector2
var folder: String


func _initialize() -> void:
	Engine.max_fps = 60
	run.call_deferred()


func note(ok: bool, message: String) -> void:
	print(("OK " if ok else "MISS ") + message)
	failed = failed or not ok


func until(predicate: Callable, seconds: float) -> bool:
	var end := Time.get_ticks_msec() + int(seconds * 1000)
	while not predicate.call():
		if Time.get_ticks_msec() >= end:
			return false
		await process_frame
	return true


func frames_for(seconds: float) -> void:
	var end := Time.get_ticks_usec() + int(seconds * 1e6)
	while Time.get_ticks_usec() < end:
		await process_frame


func sample() -> void:
	if view.renderer == null:
		return
	var c: Dictionary = view.renderer.free_camera()
	if not c.has("drawn_focus"):
		return
	var st: Dictionary = session.status()
	var pick: Dictionary = view.free_pick()
	var cell: Vector3i = pick.get("cell", Vector3i(-1, -1, -1))
	var row := [Time.get_ticks_usec(), label, phase, view.frames_shown, view.frame_generation,
		st.tick, int(st.paused), view.following, int(view.drone), int(view.plan_mode),
		int(main.menu.visible), int(main.dev_panel.visible), int(main.inspect.visible),
		int(root.has_focus()), cell.y, pick.get("kind", -1)]
	for prefix in ["", "drawn_"]:
		var f: Vector3 = c[prefix + "focus"]
		row.append_array([f.x, f.y, f.z, c[prefix + "yaw"], c[prefix + "pitch"], c[prefix + "zoom"]])
	csv.store_csv_line(PackedStringArray(row))


func mark(name_: String, stage: String) -> void:
	label = name_
	phase = stage
	sample()
	csv.flush()


func tail(seconds := 1.5) -> void:
	mark(label, "released")
	await frames_for(seconds)
	mark(label, "end")


func key(code: Key, down: bool, shift := false) -> void:
	var e := InputEventKey.new()
	e.physical_keycode = code
	e.keycode = code
	e.pressed = down
	e.shift_pressed = shift
	Input.parse_input_event(e)
	Input.flush_buffered_events()


func tap(code: Key) -> void:
	key(code, true)
	key(code, false)


func motion(pos: Vector2, relative := Vector2.ZERO) -> void:
	var e := InputEventMouseMotion.new()
	e.position = pos
	e.relative = relative
	view._gui_input(e)


func button(index: MouseButton, down: bool, pos: Vector2) -> void:
	var e := InputEventMouseButton.new()
	e.position = pos
	e.button_index = index
	e.pressed = down
	e.factor = 1.0
	view._gui_input(e)


func home() -> void:
	mark("setup", "home")
	motion(mid)
	tap(KEY_HOME)
	await frames_for(1.25)


func wheel_case(pos: Vector2, index: MouseButton, name_: String) -> void:
	await home()
	motion(pos)
	await frames_for(0.35)
	mark(name_, "input")
	button(index, true, pos)
	button(index, false, pos)
	await tail()


func pick_at(pos: Vector2, animal: bool) -> bool:
	motion(pos)
	var pixel := Vector2i(view.picture_at(pos))
	return await until(func():
		var p: Dictionary = view.free_pick()
		return p.has("at") and Vector2i(p.at) == pixel and not p.get("sky", true) and (int(p.animal) >= 0) == animal and (animal or p.get("kind") == 1), 0.32)


func pick_position(animal: bool) -> Vector2:
	if animal:
		var rows = session.query("animals", null)
		if rows is Array:
			var attempts := 0
			for a in rows:
				var p: Vector2 = view.animal_screen(int(a.id))
				if Rect2(Vector2(10, 10), view.size - Vector2(20, 20)).has_point(p):
					if await pick_at(p, true):
						return p
					attempts += 1
					if attempts == 36:
						break
	else:
		for y in [0.65, 0.5, 0.8, 0.35]:
			for x in [0.35, 0.6, 0.22, 0.8]:
				var p: Vector2 = view.size * Vector2(x, y)
				if await pick_at(p, false):
					return p
	return Vector2(-1, -1)


func click(pos: Vector2) -> void:
	button(MOUSE_BUTTON_LEFT, true, pos)
	button(MOUSE_BUTTON_LEFT, false, pos)


## Confirm two distinct pixels with a stationary animal and rig, then click the ground
## immediately after moving off the animal. This reproduces a click between pick deliveries.
func measure_picks() -> void:
	tap(KEY_P)
	await frames_for(0.5)
	# A fresh world can have only undrawn colony bodies. Give the real picker a visible
	# flying animal, off centre, using the session's ordinary world-edit API.
	var pos: Vector3 = (view.free_focus() + Vector3(13, 8, 0)) * 0.125
	var reply: Dictionary = session.edit({"op": "place_animal", "lineage": "bellwing", "stage": "adult",
		"at": {"x_m": pos.x, "y_m": pos.y, "z_m": pos.z, "aloft": true}})
	note(reply.get("ok", false), "placed test bellwing " + str(reply))
	await frames_for(0.8)
	var ground := await pick_position(false)
	var animal := await pick_position(true)
	note(ground.x >= 0 and animal.x >= 0 and ground.distance_to(animal) > 10, "distinct confirmed terrain and animal pixels")
	if ground.x < 0 or animal.x < 0 or ground.distance_to(animal) <= 10:
		return
	var old: Dictionary = view.free_pick()
	mark("quick_ground", "input")
	motion(ground, ground - animal)
	click(ground)
	print("PICK old=", old.at, " animal=", old.animal, " clicked=", view.picture_at(ground), " followed=", view.following)
	await tail()
	var confirmed := await pick_position(false)
	if confirmed.x >= 0:
		mark("confirmed_ground", "input")
		click(confirmed)
		await tail()
	note(confirmed.x >= 0 and view.following < 0, "confirmed terrain click clears follow")
	await home()
	animal = await pick_position(true)
	note(animal.x >= 0, "confirmed animal pixel")
	if animal.x >= 0:
		mark("animal_click", "input")
		click(animal)
		await tail()
		# CAM-FOLLOW (card 20261210-49sdw): a click only picks; Follow is the panel's own action.
		note(view.following < 0 and main.inspect.visible, "click picked and did not follow")
		mark("follow_start", "input")
		main.toggle_follow()
		await tail()
		note(view.following >= 0, "the panel's Follow began following")
	await press_case("follow_running", KEY_P, 3.0)
	ground = await pick_position(false)
	note(ground.x >= 0, "confirmed empty ground pixel")
	if ground.x >= 0:
		mark("ground_click", "input")
		click(ground)
		await tail()
		note(view.following < 0 and not main.inspect.visible, "ground click closed inspector")


func press_case(name_: String, code: Key, seconds := 1.5) -> void:
	mark(name_, "input")
	tap(code)
	await tail(seconds)


func run() -> void:
	folder = OS.get_environment("CAMERA_AUDIT_DIR").simplify_path()
	if not folder.is_absolute_path() or not OS.get_user_data_dir().simplify_path().begins_with(folder + "/"):
		printerr("Set CAMERA_AUDIT_DIR and isolate XDG_DATA_HOME inside it before launching Godot.")
		quit(2)
		return
	var config := folder.path_join("world.toml")
	var writer := FileAccess.open(config, FileAccess.WRITE)
	writer.store_string(WORLD)
	writer.close()
	csv = FileAccess.open(folder.path_join("camera.csv"), FileAccess.WRITE)
	csv.store_line("us,case,phase,frames,generation,tick,paused,follow,drone,plan,menu,dev,inspect,window_focus,pick_y,pick_kind,x,y,z,yaw,pitch,zoom,dx,dy,dz,dyaw,dpitch,dzoom")
	main = load("res://main.tscn").instantiate()
	main.saves_root = folder.path_join("worlds")
	main.settings_path = folder.path_join("settings.cfg")
	main.autoload = false
	root.add_child(main)
	root.grab_focus()
	view = main.world_view
	view.config_path = config
	session = main.session
	process_frame.connect(sample)
	var result: String = session.generate_candidates({"config": config, "seed": "5"}, 1)
	if result == "":
		if not await until(func(): return not session.candidates().is_empty() and session.candidates()[0].state in ["ready", "failed", "rejected"], 45.0):
			printerr("Terrain candidate timed out")
			quit(2)
			return
		if session.candidates()[0].state == "ready":
			result = main.found_candidate(0)
		else:
			result = str(session.candidates()[0].get("error", "candidate failed"))
	if result != "" or not await until(func(): return session.status().running or session.founding().state == "failed", 50.0) or not session.status().running:
		printerr("Founding failed ", result, " ", session.founding())
		quit(2)
		return
	main.on_founded(session.founding())
	if not await until(func(): return main.busy() == "" and not main.overlay_open() and view.frame_free, 100.0):
		printerr("No live frame ", view.problem(), " ", main.busy(), " overlay=", main.overlay_open(), " frames=", view.frames_shown)
		quit(2)
		return
	mid = view.size * 0.5
	motion(mid)
	if "--quick-ground" in OS.get_cmdline_user_args():
		await measure_picks()
		finish()
		return
	# Put the camera away from home, then save: CAM-POSE (card 20261210-55wqs) opens the
	# reloaded world where the save left it, so the reload row shows no jump.
	key(KEY_D, true)
	await frames_for(0.4)
	key(KEY_D, false)
	await frames_for(1.0)
	var slot := "Audit reload"
	if main.save_slot(slot) != "" or not await until(func(): return main.pending_save.is_empty() and main.saves.exists(slot), 30.0):
		printerr("Could not save the audit slot")
		quit(2)
		return
	var generation: int = session.status().generation
	mark("reload", "input")
	main.load_slot(slot)
	if not await until(func(): return session.status().generation > generation and not main.overlay_open() and view.frame_generation == session.status().generation, 40.0):
		printerr("Could not reopen audit slot ", slot)
		quit(2)
		return
	mark("reload", "end")
	mark("idle_running", "input")
	await tail(3.0)
	await press_case("pause", KEY_P)
	note(main.player_paused and session.status().paused, "paused")
	mark("idle_paused", "input")
	await tail(3.0)
	await press_case("resume", KEY_P)
	note(not session.status().paused, "resumed")

	mark("short_drag", "input")
	button(MOUSE_BUTTON_LEFT, true, mid)
	motion(mid + Vector2(32, 0), Vector2(32, 0))
	button(MOUSE_BUTTON_LEFT, false, mid + Vector2(32, 0))
	await tail()
	motion(mid)
	mark("long_pan", "input")
	key(KEY_D, true)
	await frames_for(1.8)
	key(KEY_D, false)
	await tail()
	mark("wheel_after_pan", "input")
	button(MOUSE_BUTTON_WHEEL_UP, true, mid)
	await tail()
	await home()
	mark("edge", "input")
	note(root.has_focus(), "focused window for the edge test")
	motion(Vector2(view.size.x - 2, mid.y))
	await frames_for(1.0)
	motion(mid)
	await tail()

	# At the closest wheel distance the eye is low enough for its clearance box to meet slopes.
	await home()
	for i in 28:
		button(MOUSE_BUTTON_WHEEL_UP, true, mid)
	await frames_for(1.5)
	mark("low_pan", "input")
	key(KEY_D, true)
	await frames_for(2.0)
	key(KEY_D, false)
	await tail()
	# Look up from the same close orbit. Then pan on the low horizontal line:
	# any change of drawn height during the key hold is independent of mouse tilt.
	motion(mid)
	button(MOUSE_BUTTON_RIGHT, true, mid)
	mark("low_tilt", "input")
	motion(mid - Vector2(0, 160), Vector2(0, -160))
	button(MOUSE_BUTTON_RIGHT, false, mid - Vector2(0, 160))
	motion(mid)
	await tail()
	mark("low_slope_pan", "input")
	key(KEY_D, true)
	await frames_for(4.0)
	key(KEY_D, false)
	await tail()

	await home()
	var pivot: Vector2 = view.size * Vector2(0.32, 0.63)
	motion(pivot)
	await frames_for(0.5)
	mark("turn", "input")
	button(MOUSE_BUTTON_RIGHT, true, pivot)
	motion(pivot + Vector2(100, 0), Vector2(100, 0))
	button(MOUSE_BUTTON_RIGHT, false, pivot + Vector2(100, 0))
	await tail()
	for pt in ["centre", "corner"]:
		var p := mid if pt == "centre" else Vector2(12, 12)
		await wheel_case(p, MOUSE_BUTTON_WHEEL_UP, "in_" + pt)
		await wheel_case(p, MOUSE_BUTTON_WHEEL_DOWN, "out_" + pt)

	await home()
	await press_case("drone_on", KEY_V)
	note(view.drone, "entered drone")
	await press_case("drone_off", KEY_V)
	note(not view.drone, "left drone")
	if not main.colony.active:
		key(KEY_QUOTELEFT, true, true)
		key(KEY_QUOTELEFT, false, true)
	await press_case("plan_on", KEY_TAB)
	note(view.plan_mode, "entered plan")
	await press_case("plan_off", KEY_TAB)
	note(not view.plan_mode, "left plan")
	await press_case("menu_open", KEY_ESCAPE)
	note(main.menu.visible, "opened menu")
	await press_case("menu_close", KEY_ESCAPE)
	note(not main.menu.visible, "closed menu")
	await press_case("dev_open", KEY_APOSTROPHE)
	note(main.dev_panel.visible, "opened dev panel")
	await press_case("dev_close", KEY_APOSTROPHE)
	note(not main.dev_panel.visible, "closed dev panel")

	await home()
	await measure_picks()
	finish()


func finish() -> void:
	process_frame.disconnect(sample)
	csv.close()
	view.detach()
	session.close()
	print("CAMERA AUDIT COMPLETE")
	quit(1 if failed else 0)
