extends SceneTree
## CAM-ZOOM, the independent pass: the world view's side of the wheel and Home, against a
## stub renderer that records what it is asked, headless, no GPU:
##   godot --headless --path game --script res://tests/camera_wheel_home_indep_test.gd
## Requirement (Wrysk, 2026-12-02, "yah do 2 and 3"): the wheel zooms toward the ground seen
## at the middle of the picture (the renderer's `free_wheel_zoom` measures that ground; the
## view only hands it the wheel's factor); Alt+wheel still steps the slicer; a renderer
## without the new call keeps today's zoom; Home re-frames through the renderer's own fresh
## framing (`free_reset`: the same path as a world's opening, which frames one lap) and asks
## nothing else of the camera. Relations only: no zoom step is pinned.

const View := preload("res://world/world_view.gd")
var failures := 0


class OldRenderer:
	extends RefCounted
	var calls: Array[String] = []
	var zooms: Array[float] = []
	var slices := 0
	func set_camera(_zoom: float, _center: Vector2, _screen: Vector2i) -> void:
		calls.append("set_camera")
	func set_still_lighting(_l) -> String:
		return ""
	func set_core_only(_on: bool) -> void:
		pass
	func attach(_session) -> void:
		calls.append("attach")
	func take_frame():
		return null
	func pick(_x: int, _y: int, _radius: float) -> int:
		return -1
	func animal_at(_id: int) -> Vector2:
		return Vector2(-1, -1)
	func detach() -> void:
		pass
	func free_only() -> bool:
		return true
	func set_free(_on: bool) -> void:
		pass
	func free_set_size(_s: Vector2i) -> void:
		pass
	func free_set_locked(_on: bool) -> void:
		calls.append("free_set_locked")
	func free_camera() -> Dictionary:
		return {}
	func free_zoom(f: float) -> void:
		calls.append("free_zoom")
		zooms.append(f)
	func free_step_slice(n: int) -> int:
		calls.append("free_step_slice")
		slices += n
		return -1
	func free_orbit(_dyaw: float, _dpitch: float) -> void:
		calls.append("free_orbit")
	func free_pan_pixels(_d: Vector2) -> void:
		calls.append("free_pan_pixels")
	func free_pan_views(_r: float, _f: float) -> void:
		calls.append("free_pan_views")
	func free_set_pointer(_at: Vector2, _radius: float) -> void:
		pass
	func free_pick() -> Dictionary:
		return {"animal": -1}
	func free_follow(id: int) -> void:
		calls.append("free_follow %d" % id)
	func free_set_focus(_f: Vector3) -> void:
		calls.append("free_set_focus")
	func free_reset() -> void:
		calls.append("free_reset")


class Renderer:
	extends OldRenderer
	var wheel: Array[float] = []
	func free_wheel_zoom(f: float) -> void:
		calls.append("free_wheel_zoom")
		wheel.append(f)


func check(ok: bool, message: String) -> void:
	print(("PASS " if ok else "FAIL ") + message)
	if not ok:
		failures += 1


func _initialize() -> void:
	run.call_deferred()


func wheel(view: Control, b: MouseButton, alt := false) -> void:
	var e := InputEventMouseButton.new()
	e.button_index = b
	e.pressed = true
	e.position = Vector2(613, 141) # off the middle: the wheel aims at the middle, not here
	e.factor = 1.0
	e.alt_pressed = alt
	view._gui_input(e)


func home(view: Control) -> void:
	var e := InputEventKey.new()
	e.physical_keycode = KEY_HOME
	e.keycode = KEY_HOME
	e.pressed = true
	view._unhandled_key_input(e)


func live_view(r: OldRenderer) -> Control:
	var view: Control = View.new()
	view.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	root.add_child(view)
	view.set_process(false)
	view.renderer = r
	view.raster_size = Vector2i(800, 600)
	view.baseline_size = Vector2i(800, 600)
	view._mouse = Vector2(-1, -1)
	view.attach(RefCounted.new())
	view._begin()
	return view


func run() -> void:
	root.size = Vector2i(800, 600)
	await process_frame

	# --- the wheel reaches the renderer's ground-seeking zoom, once a notch ---
	var r := Renderer.new()
	var view := live_view(r)
	check(view.free_camera and not view.locked_view(), "fixture: a live world opens free")
	r.calls.clear()
	wheel(view, MOUSE_BUTTON_WHEEL_UP)
	wheel(view, MOUSE_BUTTON_WHEEL_DOWN)
	check(r.wheel.size() == 2 and not r.calls.has("free_zoom") and not r.calls.has("free_set_focus"),
		"each notch asks free_wheel_zoom once and nothing else of the camera (%s)" % [r.calls])
	check(r.wheel.size() == 2 and r.wheel[0] < 1.0 and r.wheel[1] > 1.0 and is_equal_approx(r.wheel[0] * r.wheel[1], 1.0),
		"wheel up moves in, down moves out by the inverse step (%s)" % [r.wheel])

	# --- Alt+wheel still steps the slicer, never zooms ---
	r.calls.clear()
	wheel(view, MOUSE_BUTTON_WHEEL_UP, true)
	wheel(view, MOUSE_BUTTON_WHEEL_DOWN, true)
	check(r.calls.count("free_step_slice") == 2 and not r.calls.has("free_wheel_zoom") and not r.calls.has("free_zoom"),
		"Alt+wheel steps the slicer only (%s)" % [r.calls])

	# --- locked: the same call and the same factor (the renderer keeps its old zoom then) ---
	var free_in: float = r.wheel[0]
	view.set_camera_locked(true)
	r.wheel.clear()
	wheel(view, MOUSE_BUTTON_WHEEL_UP)
	check(view.locked_view() and r.wheel.size() == 1 and is_equal_approx(r.wheel[0], free_in),
		"locked, the wheel asks the same call with the same factor (%s vs %.4f)" % [r.wheel, free_in])
	view.set_camera_locked(false)

	# --- Home: the renderer's own fresh framing (the opening's), nothing on top of it ---
	wheel(view, MOUSE_BUTTON_WHEEL_UP)
	r.calls.clear()
	home(view)
	var reset_at := r.calls.find("free_reset")
	var after: Array = r.calls.slice(reset_at + 1) if reset_at >= 0 else r.calls
	check(reset_at >= 0 and r.calls.count("free_reset") == 1,
		"Home asks the renderer to frame afresh, as a world opens (%s)" % [r.calls])
	check(not after.has("free_zoom") and not after.has("free_wheel_zoom") and not after.has("free_set_focus")
		and not after.has("free_orbit") and not after.has("free_pan_views") and not after.has("free_pan_pixels"),
		"nothing after Home moves the camera away from the fresh framing (%s)" % [after])

	view.queue_free()

	# --- an older renderer without the new call keeps today's zoom ---
	var old := OldRenderer.new()
	var old_view := live_view(old)
	old.calls.clear()
	wheel(old_view, MOUSE_BUTTON_WHEEL_UP)
	wheel(old_view, MOUSE_BUTTON_WHEEL_DOWN)
	check(old.zooms.size() == 2 and old.zooms[0] < 1.0 and is_equal_approx(old.zooms[0] * old.zooms[1], 1.0),
		"a renderer without free_wheel_zoom zooms toward its focus as before (%s)" % [old.calls])
	old_view.queue_free()

	await process_frame
	await live_world()
	print("camera_wheel_home_indep_test: %s" % ("PASS" if failures == 0 else "%d FAILED" % failures))
	quit(1 if failures > 0 else 0)


# --- the running app on a real saved world (GPU): `-- --saves DIR --slot NAME` ---------------
# Home gives the opening view again (a world opens with the same fresh framing); after a full
# wheel-in on the ground the drawn focus is the surface the middle pixel shows (its picked
# depth is the eye's distance to the focus), and more notches move the eye no closer.

const LIVE_TIMEOUT_S := 245.0
var started := 0


func elapsed() -> float:
	return (Time.get_ticks_msec() - started) / 1000.0


func until(cond: Callable, timeout_s: float) -> bool:
	var deadline := Time.get_ticks_msec() + int(timeout_s * 1000.0)
	while not cond.call():
		if Time.get_ticks_msec() > deadline or elapsed() > LIVE_TIMEOUT_S:
			return false
		await process_frame
	return true


## The drawn camera has landed on the asked one.
func settled(r) -> bool:
	var c: Dictionary = r.free_camera()
	if not c.has("drawn_zoom"):
		return false
	return absf(c["drawn_zoom"] - c["zoom"]) <= 1e-4 * c["zoom"] and (c["drawn_focus"] as Vector3).is_equal_approx(c["focus"]) \
		and is_equal_approx(c["drawn_pitch"], c["pitch"]) and is_equal_approx(c["drawn_yaw"], c["yaw"])


func same_view(a: Dictionary, b: Dictionary) -> bool:
	return (a["focus"] as Vector3).distance_to(b["focus"]) < 0.05 and absf(a["yaw"] - b["yaw"]) < 1e-3 \
		and absf(a["pitch"] - b["pitch"]) < 1e-3 and absf(a["zoom"] - b["zoom"]) <= 1e-3 * a["zoom"]


func live_world() -> void:
	var saves_dir := ""
	var slot := ""
	var args := OS.get_cmdline_user_args()
	for i in args.size() - 1:
		if args[i] == "--saves":
			saves_dir = args[i + 1]
		elif args[i] == "--slot":
			slot = args[i + 1]
	if saves_dir == "" or slot == "":
		print("SKIP the live-world checks (give -- --saves DIR --slot NAME)")
		return
	started = Time.get_ticks_msec()
	root.size = Vector2i(1920, 1080)
	var main = load("res://main.tscn").instantiate()
	main.saves_root = saves_dir
	main.settings_path = saves_dir + ".cfg"
	main.quit_hook = func(): pass
	root.add_child(main)
	for i in 3:
		await process_frame
	main.load_slot(slot)
	var loaded := await until(func(): return main.busy() == "" and main.has_world(), 150.0)
	check(loaded, "the world \"%s\" loads (%.0f s)" % [slot, elapsed()])
	if not loaded:
		return
	var view = main.world_view
	var r = view.renderer
	var opened := await until(func(): return view.free_camera and settled(r), 170.0)
	check(opened, "the world opens in the free camera and settles (%s)" % [r.free_camera()])
	if not opened:
		return
	var opening: Dictionary = r.free_camera()
	print("opening view: %s" % [opening])

	# Move away: an orbit, a pan, a zoom; then Home.
	r.free_orbit(30.0, 12.0)
	r.free_pan_views(0.3, -0.2)
	r.free_zoom(0.6)
	await until(func(): return settled(r), 20.0)
	check(not same_view(opening, r.free_camera()), "fixture: the camera moved away (%s)" % [r.free_camera()])
	home(view)
	var back := await until(func(): return settled(r) and same_view(opening, r.free_camera()), 30.0)
	check(back, "Home gives the opening view again (opening %s, after Home %s)" % [opening, r.free_camera()])

	# A focus hanging in the air (as an orbit about a raised pivot leaves it), then a full
	# wheel-in on what the middle shows. Before the change the eye stopped ZOOM_MIN short of
	# that hanging focus, far above the ground the middle showed.
	r.free_set_focus((opening["focus"] as Vector3) + Vector3(0, 25, 0))
	await until(func(): return settled(r), 20.0)
	var middle := Vector2(Vector2i(view.size) / 2)
	for i in 60:
		wheel(view, MOUSE_BUTTON_WHEEL_UP)
		await process_frame
		await process_frame
	await until(func(): return settled(r), 20.0)
	var closest: Dictionary = r.free_camera()
	view.hold_pick(middle)
	var picked := await until(func():
		var p: Dictionary = r.free_pick()
		return p.get("at", Vector2i(-1, -1)) == Vector2i(middle) and settled(r), 20.0)
	var pick: Dictionary = r.free_pick()
	check(picked and not pick.get("sky", true), "fixture: the middle pixel shows a surface (%s)" % [pick])
	if picked and not pick.get("sky", true):
		var depth: float = pick["depth"]
		var eye_to_focus := float(closest["drawn_zoom"])
		# Never short of what is seen: the seen surface is no farther than the focus (a
		# voxel's slack for the centre texel against the exact middle ray).
		check(depth <= eye_to_focus + 0.75,
			"after a full wheel-in the eye reaches what the middle shows: picked depth %.3f, eye to focus %.3f (%s)" % [depth, eye_to_focus, pick])
		if int(pick.get("kind", 0)) == 1:
			check(absf(depth - eye_to_focus) < 0.75,
				"the focus is the terrain seen at the middle: picked depth %.3f, eye to focus %.3f" % [depth, eye_to_focus])
		else:
			# A stamped plant or animal cell: the requirement names the ground only.
			print("NOTE the middle shows a stamped cell (kind %s) %.3f from the eye; the focus is %.3f away" % [pick.get("kind"), depth, eye_to_focus])
	for i in 5:
		wheel(view, MOUSE_BUTTON_WHEEL_UP)
		await process_frame
	await until(func(): return settled(r), 20.0)
	check(absf(float(r.free_camera()["zoom"]) - float(closest["zoom"])) < 1e-4 * float(closest["zoom"]),
		"more notches bring the eye no closer than the closest zoom (%.4f then %.4f)" % [closest["zoom"], r.free_camera()["zoom"]])
	view.hold_pick(Vector2(-1, -1))
	main.queue_free()
	await process_frame
