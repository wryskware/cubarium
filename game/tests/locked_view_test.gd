extends SceneTree
## APP-LOCKED-ORTHO: the world view's locked camera keys, against a stub renderer of a world
## drawn through the render core only (`free_only`), headless:
##   godot --headless --path game --script res://tests/locked_view_test.gd
## Free by default (CAM, Wrysk 2026-12-01: "orbit / free camera should always be the world
## default. make the toggle in settings and not a keybind"); Settings' Fixed Camera locks it
## (`set_camera_locked`, the shell's call). Locked: Q/E press snap one side each (not per held
## frame, not on a key repeat), T toggles straight down, orbit drags and held Q/E never orbit,
## pans and the wheel still reach the camera; Fixed Camera off frees it (held Q/E and drags
## orbit again), on locks it again; V does neither; the fixed view is never asked for.

const View := preload("res://world/world_view.gd")
var failures := 0


class RendererStub:
	extends RefCounted
	var calls: Array[String] = []
	var free := false
	var locked_asked: Array[bool] = []
	var sides: Array[int] = []
	var top := false
	var orbit := Vector2.ZERO
	var pan_views := Vector2.ZERO
	var zoom := 1.0
	func set_camera(_zoom: float, _center: Vector2, _screen: Vector2i) -> void:
		calls.append("set_camera")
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
	func set_free(on: bool) -> void:
		calls.append("set_free %s" % on)
		free = on or free
	func free_set_size(_s: Vector2i) -> void:
		pass
	func free_set_locked(on: bool) -> void:
		locked_asked.append(on)
	func free_turn_side(steps: int) -> void:
		sides.append(steps)
	func free_set_top(on: bool) -> void:
		top = on
	func free_camera() -> Dictionary:
		return {"locked": locked_asked.is_empty() or locked_asked[-1], "top": top}
	func free_zoom(f: float) -> void:
		zoom *= f
	func free_step_slice(_n: int) -> int:
		return -1
	func free_orbit(dyaw: float, dpitch: float) -> void:
		orbit += Vector2(dyaw, dpitch)
	func free_pan_pixels(_d: Vector2) -> void:
		pass
	func free_pan_views(r: float, f: float) -> void:
		pan_views += Vector2(r, f)
	func free_set_pointer(_at: Vector2, _radius: float) -> void:
		pass
	func free_pick() -> Dictionary:
		return {"animal": -1}
	func free_follow(_id: int) -> void:
		pass
	func free_reset() -> void:
		pass


func check(ok: bool, message: String) -> void:
	print(("PASS " if ok else "FAIL ") + message)
	if not ok:
		failures += 1


func _initialize() -> void:
	run.call_deferred()


func key_event(k: Key, pressed: bool, echo := false) -> InputEventKey:
	var e := InputEventKey.new()
	e.physical_keycode = k
	e.keycode = k
	e.pressed = pressed
	e.echo = echo
	return e


func press_key(view: Control, k: Key, echo := false) -> void:
	view._unhandled_key_input(key_event(k, true, echo))


func hold(keys: Array, pressed: bool) -> void:
	for k in keys:
		Input.parse_input_event(key_event(k, pressed))
	Input.flush_buffered_events()


func drag(view: Control, b: MouseButton, moves: Array) -> void:
	var e := InputEventMouseButton.new()
	e.button_index = b
	e.pressed = true
	e.position = Vector2(400, 300)
	view._gui_input(e)
	var at := e.position
	for m in moves:
		at += m
		var mm := InputEventMouseMotion.new()
		mm.relative = m
		mm.position = at
		view._gui_input(mm)
	var up := InputEventMouseButton.new()
	up.button_index = b
	up.pressed = false
	up.position = at
	view._gui_input(up)


func run() -> void:
	root.size = Vector2i(800, 600)
	var view: Control = View.new()
	view.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	root.add_child(view)
	await process_frame
	var r := RendererStub.new()
	view.renderer = r
	view.raster_size = Vector2i(800, 600)
	view.baseline_size = Vector2i(800, 600)
	view._mouse = Vector2(-1, -1)
	view.set_free_camera(true)
	check(r.free and r.locked_asked == [false], "the free camera is asked free by default (%s)" % [r.locked_asked])
	check(not view.locked_view(), "the view says it is free")
	press_key(view, KEY_V)
	check(r.locked_asked == [false] and not view.locked_view(), "V does not lock it (%s)" % [r.locked_asked])
	view.set_camera_locked(true)
	check(r.locked_asked == [false, true], "Fixed Camera asks it locked (%s)" % [r.locked_asked])
	check(view.locked_view(), "the view says it is locked")

	# --- Q/E snap one side per press ---
	press_key(view, KEY_E)
	press_key(view, KEY_E)
	press_key(view, KEY_Q)
	press_key(view, KEY_E, true)
	check(r.sides == [1, 1, -1], "E, E, Q snap +1, +1, -1; a key repeat snaps nothing (%s)" % [r.sides])
	hold([KEY_Q], true)
	for i in 10:
		view._input_pan(0.1)
	hold([KEY_Q], false)
	# The hold's press reaches the view once (one snap); its frames turn nothing.
	check(r.orbit == Vector2.ZERO and r.sides.size() <= 4, "held Q snaps at most once and turns nothing per frame while locked (%s, %s)" % [r.orbit, r.sides])

	# --- T straight down and back ---
	press_key(view, KEY_T)
	check(r.top, "T looks straight down")
	press_key(view, KEY_T)
	check(not r.top, "T again looks from the side")

	# --- orbit drags do nothing; pans and the wheel still work ---
	drag(view, MOUSE_BUTTON_RIGHT, [Vector2(30, 10), Vector2(-5, 20)])
	drag(view, MOUSE_BUTTON_MIDDLE, [Vector2(30, 10)])
	check(r.orbit == Vector2.ZERO, "right and middle drags never orbit while locked (%s)" % [r.orbit])
	hold([KEY_D], true)
	view._input_pan(0.1)
	hold([KEY_D], false)
	check(r.pan_views.x > 0.0 and r.pan_views.y == 0.0, "D pans right while locked (%s)" % [r.pan_views])
	var wheel := InputEventMouseButton.new()
	wheel.button_index = MOUSE_BUTTON_WHEEL_UP
	wheel.pressed = true
	wheel.factor = 1.0
	wheel.position = Vector2(400, 300)
	view._gui_input(wheel)
	check(r.zoom < 1.0, "the wheel zooms in while locked (%.3f)" % r.zoom)

	# --- V does nothing; Fixed Camera off frees the camera where it looks, on locks it again ---
	press_key(view, KEY_V)
	check(r.locked_asked == [false, true] and view.locked_view(), "V does not free it (%s)" % [r.locked_asked])
	view.set_camera_locked(false)
	check(r.locked_asked == [false, true, false] and not view.locked_view() and view.free_camera,
		"Fixed Camera off frees the camera, the core still drawing (%s)" % [r.locked_asked])
	hold([KEY_E], true)
	view._input_pan(0.1)
	hold([KEY_E], false)
	check(r.orbit.x > 0.0, "free, held E turns (%s)" % [r.orbit])
	var sides_before := r.sides.size()
	press_key(view, KEY_E)
	press_key(view, KEY_T)
	check(r.sides.size() == sides_before and not r.top, "free, E and T snap nothing")
	r.orbit = Vector2.ZERO
	drag(view, MOUSE_BUTTON_RIGHT, [Vector2(30, 0)])
	check(r.orbit.x != 0.0, "free, a right drag orbits (%s)" % [r.orbit])
	view.set_camera_locked(true)
	check(r.locked_asked == [false, true, false, true] and view.locked_view(), "Fixed Camera locks it again (%s)" % [r.locked_asked])

	# --- the fixed view is never asked for, nor today's camera sent ---
	view.set_free_camera(false)
	view._apply_pan()
	check(view.free_camera and not r.calls.has("set_free false"), "the fixed view is refused (%s)" % [r.calls])
	check(not r.calls.has("set_camera"), "today's camera is not sent while the core draws (%s)" % [r.calls])

	print("locked_view_test: %d failure(s)" % failures)
	quit(1 if failures > 0 else 0)
