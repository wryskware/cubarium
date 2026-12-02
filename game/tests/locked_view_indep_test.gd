extends SceneTree
## APP-LOCKED-ORTHO, the independent pass: the world view's side of Wrysk's decision, against
## a stub renderer that records what it is asked, headless:
##   godot --headless --path game --script res://tests/locked_view_indep_test.gd
## - a live world asks for the render core only before it attaches, and opens free (CAM,
##   Wrysk 2026-12-01: the free camera is the world default); Settings' Fixed Camera
##   (`set_camera_locked`, the shell's call) locks it; a candidate's view (new-world
##   thumbnails) never asks for the core;
## - the app re-applying the free camera (colony mode, main.gd's fixed-view request) never
##   unlocks it;
## - locked, every pan key, the left drag and the wheel reach the camera exactly as they do
##   free (the same calls, the same amounts): only orbit differs;
## - V does nothing (no key frees or locks the camera); Fixed Camera turned on in the middle
##   of an orbit drag stops the orbit;
## - the map overview keeps a locked view's side and tilt (no orbit), and still frames it.
## Relations only: no tuned pan, zoom or turn rate is pinned.

const View := preload("res://world/world_view.gd")
var failures := 0


class RendererStub:
	extends RefCounted
	var calls: Array[String] = []
	var core_only := false
	var free := false
	var locked_asked: Array[bool] = []
	var orbit := Vector2.ZERO
	var pan_views := Vector2.ZERO
	var pan_px := Vector2.ZERO
	var zoom := 1.0
	var focus_set := false
	## What free_camera() reports.
	var camera := {}
	func set_camera(_zoom: float, _center: Vector2, _screen: Vector2i) -> void:
		calls.append("set_camera")
	func set_still_lighting(_l) -> String:
		return ""
	func set_core_only(on: bool) -> void:
		calls.append("set_core_only %s" % on)
		core_only = on
	func attach(_session) -> void:
		calls.append("attach")
	func show_thumbnail(_source, _i: int) -> void:
		calls.append("show_thumbnail")
	func show_candidate(_source, _i: int) -> void:
		calls.append("show_candidate")
	func take_frame():
		return null
	func pick(_x: int, _y: int, _radius: float) -> int:
		return -1
	func animal_at(_id: int) -> Vector2:
		return Vector2(-1, -1)
	func detach() -> void:
		pass
	func free_only() -> bool:
		return core_only
	func set_free(on: bool) -> void:
		calls.append("set_free %s" % on)
		if on or not core_only:
			free = on
	func free_set_size(_s: Vector2i) -> void:
		pass
	func free_set_locked(on: bool) -> void:
		locked_asked.append(on)
	func free_turn_side(_steps: int) -> void:
		calls.append("turn_side")
	func free_set_top(_on: bool) -> void:
		calls.append("set_top")
	func free_camera() -> Dictionary:
		return camera
	func free_zoom(f: float) -> void:
		calls.append("zoom")
		zoom *= f
	func free_step_slice(_n: int) -> int:
		return -1
	func free_orbit(dyaw: float, dpitch: float) -> void:
		calls.append("orbit")
		orbit += Vector2(dyaw, dpitch)
	func free_pan_pixels(d: Vector2) -> void:
		pan_px += d
	func free_pan_views(r: float, f: float) -> void:
		pan_views += Vector2(r, f)
	func free_set_pointer(_at: Vector2, _radius: float) -> void:
		pass
	func free_pick() -> Dictionary:
		return {"animal": -1}
	func free_follow(_id: int) -> void:
		pass
	func free_set_focus(_f: Vector3) -> void:
		focus_set = true
	func free_reset() -> void:
		pass


func check(ok: bool, message: String) -> void:
	print(("PASS " if ok else "FAIL ") + message)
	if not ok:
		failures += 1


func _initialize() -> void:
	run.call_deferred()


func key_event(k: Key, pressed: bool) -> InputEventKey:
	var e := InputEventKey.new()
	e.physical_keycode = k
	e.keycode = k
	e.pressed = pressed
	return e


func press_key(view: Control, k: Key) -> void:
	view._unhandled_key_input(key_event(k, true))


func hold(keys: Array, pressed: bool) -> void:
	for k in keys:
		Input.parse_input_event(key_event(k, pressed))
	Input.flush_buffered_events()


## The pan one held-key frame of `dt` seconds asks for.
func key_pan(view: Control, r: RendererStub, keys: Array, dt := 0.1) -> Vector2:
	r.pan_views = Vector2.ZERO
	hold(keys, true)
	view._input_pan(dt)
	hold(keys, false)
	return r.pan_views


func button(b: MouseButton, pressed: bool, at: Vector2) -> InputEventMouseButton:
	var e := InputEventMouseButton.new()
	e.button_index = b
	e.pressed = pressed
	e.position = at
	return e


func motion(rel: Vector2, at: Vector2) -> InputEventMouseMotion:
	var m := InputEventMouseMotion.new()
	m.relative = rel
	m.position = at
	return m


## The picture pan a left drag along `moves` asks for.
func left_drag(view: Control, r: RendererStub, moves: Array) -> Vector2:
	r.pan_px = Vector2.ZERO
	var at := Vector2(400, 300)
	view._gui_input(button(MOUSE_BUTTON_LEFT, true, at))
	for m in moves:
		at += m
		view._gui_input(motion(m, at))
	view._gui_input(button(MOUSE_BUTTON_LEFT, false, at))
	return r.pan_px


func wheel_zoom(view: Control, r: RendererStub, b: MouseButton) -> float:
	r.zoom = 1.0
	var w := button(b, true, Vector2(400, 300))
	w.factor = 1.0
	view._gui_input(w)
	return r.zoom


func new_view() -> Control:
	var view: Control = View.new()
	view.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	root.add_child(view)
	view.set_process(false)
	return view


func run() -> void:
	root.size = Vector2i(800, 600)

	# --- a candidate's view (new-world thumbnails, the founding screen) keeps the fixed view ---
	for input in [false, true]:
		var cv := new_view()
		await process_frame
		var cr := RendererStub.new()
		cv.renderer = cr
		cv.input_enabled = input
		cv.show_view({"source": RefCounted.new(), "candidate": 0})
		cv._begin()
		check(not cr.calls.has("set_core_only true") and not cr.calls.has("set_free true")
			and (cr.calls.has("show_thumbnail") or cr.calls.has("show_candidate")),
			"a candidate's view (input %s) is drawn by the fixed renderer (%s)" % [input, cr.calls])
		cv.queue_free()

	# --- a live world: the render core only, asked before it attaches, opened free ---
	var view := new_view()
	await process_frame
	var r := RendererStub.new()
	view.renderer = r
	view.raster_size = Vector2i(800, 600)
	view.baseline_size = Vector2i(800, 600)
	view._mouse = Vector2(-1, -1)
	view.attach(RefCounted.new())
	view._begin()
	var core_at := r.calls.find("set_core_only true")
	check(core_at >= 0 and core_at < r.calls.find("attach"),
		"a live world asks for the render core only before it attaches (%s)" % [r.calls])
	check(view.free_camera and r.free and not view.locked_view() and not r.locked_asked.is_empty()
		and not r.locked_asked.has(true), "a live world opens free (%s)" % [r.locked_asked])
	# Settings' Fixed Camera on: the shell locks it, at once.
	view.set_camera_locked(true)
	check(view.free_camera and view.locked_view() and r.locked_asked[-1] == true,
		"Fixed Camera locks the running world's camera (%s)" % [r.locked_asked])
	var asked := r.locked_asked.size()

	# The app re-applies the free camera (colony mode on and off, main.gd asking the fixed view).
	view.set_free_camera(true)
	view.set_free_camera(false)
	view.set_free_camera(true)
	check(view.free_camera and view.locked_view() and not r.locked_asked.slice(asked).has(false)
		and not r.calls.has("set_free false"),
		"re-applying the free camera neither unlocks it nor asks the fixed view (%s, %s)" % [r.locked_asked, r.calls])

	# --- locked pans and zooms are the free camera's, the same calls and amounts ---
	var key_sets := [[KEY_A], [KEY_D], [KEY_W], [KEY_S], [KEY_LEFT], [KEY_RIGHT], [KEY_UP], [KEY_DOWN], [KEY_W, KEY_D]]
	var drag_moves := [Vector2(30, 0), Vector2(12, -7), Vector2(-4, 22)]
	var locked_pans := []
	for keys in key_sets:
		locked_pans.append(key_pan(view, r, keys))
	var locked_drag := left_drag(view, r, drag_moves)
	var locked_in := wheel_zoom(view, r, MOUSE_BUTTON_WHEEL_UP)
	var locked_out := wheel_zoom(view, r, MOUSE_BUTTON_WHEEL_DOWN)
	check(r.orbit == Vector2.ZERO, "nothing above orbits while locked (%s)" % [r.orbit])
	var opposite: bool = locked_pans[0].is_equal_approx(-locked_pans[1]) and locked_pans[2].is_equal_approx(-locked_pans[3])
	check(opposite and locked_pans[1].x > 0.0 and locked_pans[1].y == 0.0 and locked_pans[2].y > 0.0 and locked_pans[2].x == 0.0,
		"locked, D pans right, W forward, and A and S their opposites (%s)" % [locked_pans.slice(0, 4)])
	check(locked_pans[4].is_equal_approx(locked_pans[0]) and locked_pans[5].is_equal_approx(locked_pans[1])
		and locked_pans[6].is_equal_approx(locked_pans[2]) and locked_pans[7].is_equal_approx(locked_pans[3]),
		"locked, the arrows pan as A/D/W/S (%s)" % [locked_pans.slice(4, 8)])
	check(locked_drag.length() > 0.0 and locked_in < 1.0 and locked_out > 1.0,
		"locked, a left drag pans (%s) and the wheel zooms in (%.3f) and out (%.3f)" % [locked_drag, locked_in, locked_out])

	asked = r.locked_asked.size()
	press_key(view, KEY_V)
	check(view.locked_view() and r.locked_asked.size() == asked, "V neither frees nor locks the camera (%s)" % [r.locked_asked])
	view.set_camera_locked(false)
	check(not view.locked_view() and r.locked_asked[-1] == false, "Fixed Camera off frees the camera")
	var same := true
	for i in key_sets.size():
		var p := key_pan(view, r, key_sets[i])
		if not p.is_equal_approx(locked_pans[i]):
			same = false
			print("  keys %s: locked %s, free %s" % [key_sets[i], locked_pans[i], p])
	check(same, "every pan key pans the same locked as free")
	var free_drag := left_drag(view, r, drag_moves)
	check(free_drag.is_equal_approx(locked_drag), "a left drag pans the same locked as free (%s, %s)" % [locked_drag, free_drag])
	check(is_equal_approx(wheel_zoom(view, r, MOUSE_BUTTON_WHEEL_UP), locked_in)
		and is_equal_approx(wheel_zoom(view, r, MOUSE_BUTTON_WHEEL_DOWN), locked_out),
		"the wheel zooms the same locked as free")

	# --- Fixed Camera on in the middle of an orbit drag stops the orbit ---
	r.orbit = Vector2.ZERO
	view._gui_input(button(MOUSE_BUTTON_RIGHT, true, Vector2(400, 300)))
	view._gui_input(motion(Vector2(20, 5), Vector2(420, 305)))
	var orbited := r.orbit
	view.set_camera_locked(true)
	check(view.locked_view(), "Fixed Camera locks again")
	view._gui_input(motion(Vector2(25, -10), Vector2(445, 295)))
	view._gui_input(motion(Vector2(-15, 30), Vector2(430, 325)))
	view._gui_input(button(MOUSE_BUTTON_RIGHT, false, Vector2(430, 325)))
	check(orbited != Vector2.ZERO and r.orbit == orbited,
		"free, the drag orbits (%s); locked mid-drag, it orbits no further (%s)" % [orbited, r.orbit])

	# --- the map overview keeps a locked view's side and tilt ---
	for locked in [true, false]:
		r.orbit = Vector2.ZERO
		r.zoom = 1.0
		r.focus_set = false
		r.calls.clear()
		r.camera = {"locked": locked, "side": 1 if locked else -1, "top": false, "yaw": 90.0, "pitch": 26.0,
			"zoom": 100.0, "perspective": not locked}
		view._map_info = {"width": 512, "height": 64, "depth": 512, "topology": "torus"}
		view._map_pending = true
		view.frame_free = true
		view.frame_generation = 7
		view._map_generation = 7
		view._apply_map_overview()
		var ran: bool = not view._map_pending and r.focus_set and r.zoom != 1.0
		if locked:
			check(ran and not r.calls.has("orbit") and not r.calls.has("turn_side") and not r.calls.has("set_top"),
				"locked, the map overview frames the world without turning or tilting (%s)" % [r.calls])
		else:
			# The setup above reaches the overview: free, it does turn to its own angle.
			check(ran and r.calls.has("orbit"), "free, the map overview turns to its angle (%s)" % [r.calls])

	print("locked_view_indep_test: %d failure(s)" % failures)
	quit(1 if failures > 0 else 0)
