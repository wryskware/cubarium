extends SceneTree
## DRONE (Wrysk 2026-12-09, card 20261209-66wk9 A): the drone camera through the real renderer
## and the view's own input, headless. Turns drone mode on with its key, turns the view by a right
## drag (the eye must stay put, asked and drawn), flies forward with W, sets the speed with the
## wheel, and saves a picture at each step. DRONE-FEEL (Wrysk 2026-12-09): the flight eases in
## and ramps up with a held key, flies faster higher above the ground, a left drag no longer pans
## it, and the top bar shows a Drone line while it flies. DRONE-THIRD (Wrysk, card 20261209-s5pmk):
## C switches to the drone seen from behind and back; the drone is drawn only then, flying moves
## it, the camera stays behind it and never ends in the terrain, and the line names the view.
## The default face's two pictures (open, shut) are saved for `drone_face_capture`.
##
##   godot --headless --path game --resolution 1920x1080 --script res://tests/drone_cam_shots.gd \
##     -- --out DIR [--config config/desktop/terrarium-wide.toml] [--seed 1]

const View := preload("res://world/world_view.gd")
const TopBarScene := preload("res://ui/top_bar.tscn")
var failures := 0
var out := "/tmp/cubarium-drone-cam"
var config := "config/desktop/terrarium-wide.toml"
var seed := "1"
var session
var view
var bar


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


## The eye now (the asked camera's).
func eye_now() -> Vector3:
	return eye(view.renderer.free_camera())


## One frame's step of the eye from `a` to `b` over `dt` seconds, voxels; 0 for a step longer
## than the fastest flight allows (the ring's x wraps round: the eye crossed the seam).
func frame_step(a: Vector3, b: Vector3, dt: float) -> float:
	var d := a.distance_to(b)
	return 0.0 if d > View.DRONE_SPEED_CAP * maxf(dt, 1.0 / 60.0) * 1.5 else d


## Hold `code` for the last of `marks` seconds (real time) and give the eye's path length, frame
## by frame, at each mark.
func hold(code: Key, marks: Array) -> Array:
	var at: Array = []
	var path := 0.0
	var p0 := eye_now()
	key(code, true)
	var t0 := Time.get_ticks_msec()
	var last := t0
	for m in marks:
		while Time.get_ticks_msec() - t0 < int(float(m) * 1000.0):
			await process_frame
			var p1 := eye_now()
			var now := Time.get_ticks_msec()
			path += frame_step(p0, p1, (now - last) / 1000.0)
			p0 = p1
			last = now
		at.append(path)
	key(code, false)
	return at


## Wait for the eased flight to stop (the velocity back to rest), at most 3 s.
func coast() -> void:
	await until(func(): return view.drone_velocity == Vector3.ZERO, 3.0)
	await settle()


## Hold `code` until `done` says so (checked each frame) or `timeout_s` passes; then coast.
func hold_until(code: Key, done: Callable, timeout_s: float) -> void:
	key(code, true)
	await until(done, timeout_s)
	key(code, false)
	await coast()


func height() -> float:
	return float(view.renderer.free_drone_height())


## The height factor the rules give at height `h` (DRONE-FEEL: clamp(h / 24, 1, 8)).
func height_factor(h: float) -> float:
	return clampf(h / View.DRONE_HEIGHT_UNIT, 1.0, View.DRONE_HEIGHT_MAX)


func line_text() -> String:
	return (bar.get_node("Margin/Lines/Drone") as Label).text


## The chase camera's boom (free_cam.rs CHASE_BACK 16 back along the look, CHASE_UP 4 up),
## voxels, for camera `c`'s asked look (the drone's).
func boom(c: Dictionary) -> float:
	return (look(c) * -16.0 + Vector3(0.0, 4.0, 0.0)).length()


## Frames the drawn eye was found inside the terrain's clearance while `code` was held for
## `seconds` (and the coast after), out of those read.
func clear_while(code: Key, seconds: float) -> Vector2i:
	var bad := 0
	var read := 0
	var held := true
	key(code, true)
	var t0 := Time.get_ticks_msec()
	var hold_ms := int(seconds * 1000.0)
	while held or view.drone_velocity != Vector3.ZERO:
		await process_frame
		var c: Dictionary = view.renderer.free_camera()
		if c.has("drawn_clear"):
			read += 1
			if not bool(c["drawn_clear"]):
				bad += 1
		var ms := Time.get_ticks_msec() - t0
		if held and ms >= hold_ms:
			key(code, false)
			held = false
		if ms > hold_ms + 4000:
			break
	return Vector2i(bad, read)


func line_shown() -> bool:
	var line: Label = bar.get_node("Margin/Lines/Drone")
	return line.is_visible_in_tree() and line.text.contains("V")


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
	# The fine models on, as the app's shell sets them (main.gd FINE_DEFAULT): the drone is one.
	view.set_fine_enabled(true)
	view.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	root.add_child(view)
	view.show_view(session.candidate_ref(0))
	# The top bar, as the shell wires it (main.gd `_sync_top_bar`: `view` is the world view).
	bar = TopBarScene.instantiate()
	root.add_child(bar)
	bar.setup(session, null)
	bar.view = view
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
	await process_frame
	check(not line_shown(), "no Drone line while the camera orbits")

	key(View.DRONE_KEY, true)
	key(View.DRONE_KEY, false)
	await settle()
	var c1: Dictionary = view.renderer.free_camera()
	print("CAMERA drone ", c1)
	check(view.drone and bool(c1.get("drone", false)), "the drone key turns drone mode on")
	check(eye(c1).distance_to(eye(c0)) < 0.1, "turning drone on keeps the eye (%s vs %s)" % [eye(c1), eye(c0)])
	check(look(c1).distance_to(look(c0)) < 1e-3, "and the look")
	check(float(c1["zoom"]) <= 48.01, "the focus is brought in ahead of the eye (zoom %.1f)" % float(c1["zoom"]))
	await process_frame
	check(line_shown(), "the top bar shows the Drone line in drone mode (%s)" % bar.get_node("Margin/Lines/Drone").text)
	save("b-drone-on")
	# DRONE-THIRD, a picture: the drone from behind over the opening view's terrain, then back.
	key(View.THIRD_KEY, true)
	key(View.THIRD_KEY, false)
	await until(func(): return bool(view.renderer.free_camera().get("drone_shown", false)), 30.0)
	await settle()
	save("b2-third-over-terrain")
	key(View.THIRD_KEY, true)
	key(View.THIRD_KEY, false)
	await settle()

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

	# DRONE-FEEL. Back to the starting base speed, and level the look so W flies level.
	view.drone_speed = View.DRONE_SPEED_START
	view.renderer.free_orbit(0.0, -float(view.renderer.free_camera()["pitch"]))
	await coast()
	print("LEVEL pitch %.2f height %.1f" % [float(view.renderer.free_camera()["pitch"]), height()])

	# A left drag while flying leaves the eye where it was (no pan); the pointer moves far.
	var e0 := eye_now()
	mouse_button(MOUSE_BUTTON_LEFT, true, mid)
	for i in 20:
		mouse_move(Vector2(-15, 10), mid + Vector2(-15, 10) * (i + 1))
		await process_frame
	mouse_button(MOUSE_BUTTON_LEFT, false, mid + Vector2(-300, 200))
	await settle()
	check(eye_now().distance_to(e0) < 0.1, "a left drag in drone mode leaves the eye (moved %.2f)" % eye_now().distance_to(e0))
	check(view.drone, "and the drone stays on")

	# Down near the ground (under one height unit: the slowest flight).
	await hold_until(KEY_CTRL, func(): return height() < View.DRONE_HEIGHT_UNIT * 0.8, 8.0)
	var h_low := height()
	print("LOW height %.1f" % h_low)
	check(h_low < View.DRONE_HEIGHT_UNIT, "Ctrl brings the drone down near the ground (height %.1f)" % h_low)

	# A tap: W for one short press (about 60 ms), then the coast.
	var tap0 := eye_now()
	key(KEY_W, true)
	var tt := Time.get_ticks_msec()
	while Time.get_ticks_msec() - tt < 60:
		await process_frame
	key(KEY_W, false)
	await coast()
	var tap := eye_now().distance_to(tap0)
	print("TAP %.2f voxels" % tap)

	# A quarter second of W near the ground (short, so the ground under it changes little).
	var h_low_at := height()
	var low: Array = await hold(KEY_W, [0.25])
	await coast()
	var dl: float = low[0]
	var h_low_end := height()
	print("HELD low: a quarter second %.1f voxels (height %.1f to %.1f)" % [dl, h_low_at, h_low_end])
	check(dl > 5.0, "a held W flies near the ground (%.1f voxels)" % dl)
	check(tap < dl * 0.5, "a tap moves much less than a held quarter second (%.2f vs %.1f)" % [tap, dl])
	check(tap > 0.0, "a tap still nudges it (%.2f)" % tap)
	save("f-drone-low")

	# Up high: Space until the height factor is at its most, or as high as the sky lets it.
	await hold_until(KEY_SPACE, func(): return height() > View.DRONE_HEIGHT_UNIT * View.DRONE_HEIGHT_MAX + 8.0, 10.0)
	var h_high := height()
	print("HIGH height %.1f" % h_high)
	# The ratio from where the low hold began: ground falling away under it only makes the low
	# hold faster, so the check below is on the safe side.
	var ratio := height_factor(h_high) / height_factor(h_low_at)
	check(ratio >= 2.0, "Space climbs far enough to compare (height %.1f, factor ratio %.2f)" % [h_high, ratio])
	var high: Array = await hold(KEY_W, [0.25])
	await coast()
	var dh: float = high[0]
	print("HELD high: a quarter second %.1f voxels (height %.1f; near the ground %.1f)" % [dh, h_high, dl])
	# The same quarter second at `ratio` times the height factor: at least half that much farther.
	check(dh > dl * maxf(1.5, 0.5 * ratio), "the same hold covers more ground high up (%.1f vs %.1f near the ground)" % [dh, dl])

	# A held W for two seconds, high up (nothing to meet): the second second covers more than
	# the first. Each frame's step is divided by the height factor the rules give for the height
	# it began at, so a change of ground under the drone does not count; what is left is the
	# base speed times the ease and the hold ramp: a mean factor of about 1.6 in the first
	# second and 2.8 in the second, so more than 1.3 times as far.
	var seconds := [0.0, 0.0]
	var raw := [0.0, 0.0]
	var p0 := eye_now()
	var h0 := height()
	key(KEY_W, true)
	var held_at := Time.get_ticks_msec()
	var last := held_at
	while Time.get_ticks_msec() - held_at < 2000:
		await process_frame
		var p1 := eye_now()
		var now := Time.get_ticks_msec()
		var i := 0 if now - held_at <= 1000 else 1
		var step := frame_step(p0, p1, (now - last) / 1000.0)
		seconds[i] += step / height_factor(h0)
		raw[i] += step
		p0 = p1
		last = now
		h0 = height()
	key(KEY_W, false)
	await coast()
	print("HELD 2 s: raw %.1f then %.1f voxels; over the height factor %.1f then %.1f" % [raw[0], raw[1], seconds[0], seconds[1]])
	check(seconds[1] > seconds[0] * 1.3, "it speeds up: the second second covers more than the first (%.1f vs %.1f)" % [seconds[1], seconds[0]])
	save("g-drone-high")

	# DRONE-THIRD. First person draws no drone.
	var f0: Dictionary = view.renderer.free_camera()
	check(not bool(f0.get("third", true)) and not bool(f0.get("drone_shown", true)), "first person draws no drone (%s)" % f0.get("drone_shown"))
	check(line_text().contains("first person"), "the Drone line names first person (%s)" % line_text())
	# Face back into the world (the flights above end near its far side), looking down a little,
	# and come down nearer the ground, so the terrain is in the picture behind the drone.
	var c5: Dictionary = view.renderer.free_camera()
	view.renderer.free_orbit(180.0 - float(c5["yaw"]), 15.0 - float(c5["pitch"]))
	await settle()
	await hold_until(KEY_CTRL, func(): return height() < View.DRONE_HEIGHT_UNIT * 1.5, 8.0)
	key(View.THIRD_KEY, true)
	key(View.THIRD_KEY, false)
	check(await until(func(): return bool(view.renderer.free_camera().get("drone_shown", false)), 30.0), "C draws the drone")
	await settle()
	var t1: Dictionary = view.renderer.free_camera()
	print("CAMERA third ", t1)
	check(view.drone_third and bool(t1.get("third", false)), "C switches to third person")
	var at1: Vector3 = t1.get("drone_at", Vector3.ZERO)
	var behind: Vector3 = at1 - eye(t1, true)
	check(at1.distance_to(eye(t1)) < 0.5, "the drone is where the first-person eye is (%s vs %s)" % [at1, eye(t1)])
	check(behind.length() > 1.0 and behind.length() < boom(t1) + 0.05, "the camera is behind the drone, within its boom (%.2f voxels)" % behind.length())
	check(behind.normalized().dot(look(t1)) > 0.5, "looking toward it (dot %.2f)" % behind.normalized().dot(look(t1)))
	check(bool(t1.get("drawn_clear", false)), "the camera is clear of the terrain")
	await process_frame
	check(line_text().contains("third person") and line_text().contains("C"), "the Drone line names third person (%s)" % line_text())
	save("h-third-behind")

	# Flying moves the drone, and the camera with it.
	var w: Vector2i = await clear_while(KEY_W, 0.4)
	await settle()
	var t2: Dictionary = view.renderer.free_camera()
	var at2: Vector3 = t2.get("drone_at", Vector3.ZERO)
	print("THIRD flown %s -> %s (clear %d bad of %d)" % [at1, at2, w.x, w.y])
	check(at2.distance_to(at1) > 3.0, "W flies the drone (%.1f voxels)" % at2.distance_to(at1))
	check((at2 - at1).normalized().dot(look(t1)) > 0.7, "along the look")
	check(at2.distance_to(eye(t2)) < 0.5, "it stays where the eye is")
	check((at2 - eye(t2, true)).length() < boom(t2) + 0.05, "the camera came along (%.2f behind)" % (at2 - eye(t2, true)).length())
	save("i-third-flown")
	# Down to the ground and back along it: the camera behind never ends in the terrain.
	var down: Vector2i = await clear_while(KEY_CTRL, 1.5)
	var back: Vector2i = await clear_while(KEY_S, 1.0)
	print("THIRD low: height %.1f; clear down %d bad of %d, back %d bad of %d" % [height(), down.x, down.y, back.x, back.y])
	check(down.y > 0 and back.y > 0, "the clearance was read while flying (%d, %d frames)" % [down.y, back.y])
	check(down.x == 0 and back.x == 0 and w.x == 0, "the camera never ended in the terrain (%d, %d, %d frames)" % [w.x, down.x, back.x])
	await settle()
	save("j-third-low")

	# The default face's pictures, open and shut, for the front captures.
	if view.drone_face != null:
		view.drone_face.image.save_png(out.path_join("face-open.png"))
		var shut = View.DroneFace.new(view.renderer.drone_face_size())
		shut.shut = true
		shut.draw()
		shut.image.save_png(out.path_join("face-shut.png"))
	check(view.drone_face != null and view.drone_face.image.get_size() == Vector2i(view.renderer.drone_face_size()), "the face is drawn at the drone's face size")

	key(View.THIRD_KEY, true)
	key(View.THIRD_KEY, false)
	check(await until(func(): return not bool(view.renderer.free_camera().get("drone_shown", true)), 30.0), "C again: the drone is no longer drawn")
	await settle()
	var t3: Dictionary = view.renderer.free_camera()
	check(not view.drone_third and not bool(t3.get("third", true)), "back to first person")
	check(eye(t3, true).distance_to(eye(t3)) < 0.5, "the drawn eye is the drone's again")

	key(View.DRONE_KEY, true)
	key(View.DRONE_KEY, false)
	await settle()
	var c4: Dictionary = view.renderer.free_camera()
	check(not view.drone and not bool(c4.get("drone", true)), "the key turns drone mode off")
	await process_frame
	check(not line_shown(), "the Drone line goes when the drone does")
	key(View.THIRD_KEY, true)
	key(View.THIRD_KEY, false)
	await settle()
	check(not view.drone_third and not bool(view.renderer.free_camera().get("third", true)), "C does nothing off drone mode")
	check(float(c4["pitch"]) >= 5.0 - 0.01 or float(c4["pitch"]) >= float(c3["pitch"]), "back to the orbit camera, the look comes down to its lowest tilt (%.1f)" % float(c4["pitch"]))
	save("e-orbit-again")
	finish()


func finish() -> void:
	print("RESULT %s (%d failures)" % ["PASS" if failures == 0 else "FAIL", failures])
	quit(1 if failures else 0)
