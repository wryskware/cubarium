extends SceneTree
## DRONE (Wrysk 2026-12-09, card 20261209-66wk9 A): the drone camera through the real renderer
## and the view's own input, headless. Turns drone mode on with its key, turns the view by a right
## drag (the eye must stay put, asked and drawn), flies forward with W, sets the speed with the
## wheel, and saves a picture at each step.
##
##   godot --headless --path game --resolution 1920x1080 --script res://tests/drone_cam_shots.gd \
##     -- --out DIR [--config config/desktop/terrarium-wide.toml] [--seed 1]

const View := preload("res://world/world_view.gd")
var failures := 0
var out := "/tmp/cubarium-drone-cam"
var config := "config/desktop/terrarium-wide.toml"
var seed := "1"
var session
var view


func _initialize() -> void:
	Engine.max_fps = 60
	var args := OS.get_cmdline_user_args()
	for k in ["--out", "--config", "--seed"]:
		var at := args.find(k)
		if at >= 0 and at + 1 < args.size():
			match k:
				"--out": out = args[at + 1]
				"--config": config = args[at + 1]
				"--seed": seed = args[at + 1]
	run.call_deferred()


func check(ok: bool, message: String) -> void:
	print(("PASS " if ok else "FAIL ") + message)
	if not ok:
		failures += 1


func until(condition: Callable, timeout_s := 120.0) -> bool:
	var end := Time.get_ticks_msec() + int(timeout_s * 1000.0)
	while not condition.call():
		if Time.get_ticks_msec() >= end:
			return false
		await process_frame
	return true


func settle() -> void:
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


func save(name: String) -> void:
	var image: Image = view.frame_image()
	if image == null:
		check(false, "%s: a picture to save" % name)
		return
	var path := out.path_join(name + ".png")
	image.save_png(path)
	print("SHOT %s" % path)


## The eye of a camera dictionary (`free_camera()`): `drawn` for the drawn camera.
func eye(c: Dictionary, drawn := false) -> Vector3:
	var p := "drawn_" if drawn else ""
	var y := deg_to_rad(float(c[p + "yaw"]))
	var t := deg_to_rad(float(c[p + "pitch"]))
	var f := Vector3(sin(y) * cos(t), -sin(t), cos(y) * cos(t))
	return Vector3(c[p + "focus"]) - f * float(c[p + "zoom"])


func look(c: Dictionary) -> Vector3:
	var y := deg_to_rad(float(c["yaw"]))
	var t := deg_to_rad(float(c["pitch"]))
	return Vector3(sin(y) * cos(t), -sin(t), cos(y) * cos(t))


func key(code: Key, pressed: bool) -> void:
	var e := InputEventKey.new()
	e.physical_keycode = code
	e.keycode = code
	e.pressed = pressed
	# Through Godot's input: the view's own key handler sees it, and the key reads held.
	Input.parse_input_event(e)


func mouse_button(index: MouseButton, pressed: bool, at: Vector2) -> void:
	var e := InputEventMouseButton.new()
	e.button_index = index
	e.pressed = pressed
	e.position = at
	e.factor = 1.0
	view._free_gui_input(e)


func mouse_move(rel: Vector2, at: Vector2) -> void:
	var e := InputEventMouseMotion.new()
	e.relative = rel
	e.position = at
	view._free_gui_input(e)


func run() -> void:
	DirAccess.make_dir_recursive_absolute(out)
	root.size = Vector2i(1920, 1080)
	session = CubariumSession.new()
	var cfg := ProjectSettings.globalize_path("res://../" + config).simplify_path()
	var refused: String = session.generate_candidates({"config": cfg, "seed": seed}, 1)
	check(refused == "", "candidate accepted: %s" % refused)
	if refused != "":
		return finish()
	var ready := await until(func():
		var list: Array = session.candidates()
		return not list.is_empty() and list[0]["state"] in ["ready", "failed"], 240.0)
	check(ready and session.candidates()[0]["state"] == "ready", "candidate ready")
	if not ready or session.candidates()[0]["state"] != "ready":
		return finish()
	view = View.new()
	view.config_path = config
	view.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	root.add_child(view)
	view.show_view(session.candidate_ref(0))
	check(await until(func(): return view.frames_shown > 0 and view.lighting_ready, 180.0), "today's view drawn and lit")
	var shown: int = view.frames_shown
	view.set_free_camera(true)
	check(await until(func(): return view.frame_free and view.frames_shown > shown, 240.0), "the free camera's first frame")
	# Come down nearer the ground first, as a player would before flying.
	view.renderer.free_zoom(0.3)
	await settle()
	save("a-orbit")
	var c0: Dictionary = view.renderer.free_camera()
	print("CAMERA orbit ", c0)

	key(View.DRONE_KEY, true)
	key(View.DRONE_KEY, false)
	await settle()
	var c1: Dictionary = view.renderer.free_camera()
	print("CAMERA drone ", c1)
	check(view.drone and bool(c1.get("drone", false)), "the drone key turns drone mode on")
	check(eye(c1).distance_to(eye(c0)) < 0.1, "turning drone on keeps the eye (%s vs %s)" % [eye(c1), eye(c0)])
	check(look(c1).distance_to(look(c0)) < 1e-3, "and the look")
	check(float(c1["zoom"]) <= 48.01, "the focus is brought in ahead of the eye (zoom %.1f)" % float(c1["zoom"]))
	save("b-drone-on")

	# A right drag: right and up, so the view turns right and looks up past the horizon.
	var mid: Vector2 = view.size * 0.5
	mouse_button(MOUSE_BUTTON_RIGHT, true, mid)
	for i in 30:
		mouse_move(Vector2(8, -6), mid)
		await process_frame
	mouse_button(MOUSE_BUTTON_RIGHT, false, mid)
	await settle()
	var c2: Dictionary = view.renderer.free_camera()
	print("CAMERA turned ", c2)
	check(eye(c2).distance_to(eye(c1)) < 0.1, "a drag turns about the eye: it stays (%s vs %s)" % [eye(c2), eye(c1)])
	check(eye(c2, true).distance_to(eye(c1)) < 0.5, "and the drawn eye too (%s)" % eye(c2, true))
	check(absf(float(c2["yaw"]) - float(c1["yaw"])) > 30.0, "the drag turned the view (yaw %.1f to %.1f)" % [float(c1["yaw"]), float(c2["yaw"])])
	check(float(c2["pitch"]) < float(c1["pitch"]), "dragging up looks up (pitch %.1f to %.1f)" % [float(c1["pitch"]), float(c2["pitch"])])
	check(Input.mouse_mode == Input.MOUSE_MODE_VISIBLE, "the pointer is given back when the drag ends")
	save("c-drone-turned")

	# Level out a little and fly forward with W for half a second, after three wheel notches up.
	for i in 3:
		mouse_button(MOUSE_BUTTON_WHEEL_UP, true, mid)
	check(view.drone_speed > View.DRONE_SPEED_START * 1.9, "the wheel speeds the drone up (%.1f)" % view.drone_speed)
	var before: Vector3 = eye(c2)
	key(KEY_W, true)
	var t0 := Time.get_ticks_msec()
	while Time.get_ticks_msec() - t0 < 500:
		await process_frame
	key(KEY_W, false)
	await settle()
	var c3: Dictionary = view.renderer.free_camera()
	print("CAMERA flown ", c3)
	var moved: Vector3 = eye(c3) - before
	print("FLOWN %s (%.1f voxels)" % [moved, moved.length()])
	check(moved.length() > 5.0, "W flies the eye (%.1f voxels)" % moved.length())
	check(moved.normalized().dot(look(c2)) > 0.7 or moved.length() < 1.0, "along the look (dot %.2f)" % moved.normalized().dot(look(c2)))
	check(look(c3).distance_to(look(c2)) < 1e-3, "flying keeps the look")
	save("d-drone-flown")

	key(View.DRONE_KEY, true)
	key(View.DRONE_KEY, false)
	await settle()
	var c4: Dictionary = view.renderer.free_camera()
	check(not view.drone and not bool(c4.get("drone", true)), "the key turns drone mode off")
	check(float(c4["pitch"]) >= 5.0 - 0.01 or float(c4["pitch"]) >= float(c3["pitch"]), "back to the orbit camera, the look comes down to its lowest tilt (%.1f)" % float(c4["pitch"]))
	save("e-orbit-again")
	finish()


func finish() -> void:
	print("RESULT %s (%d failures)" % ["PASS" if failures == 0 else "FAIL", failures])
	quit(1 if failures else 0)
