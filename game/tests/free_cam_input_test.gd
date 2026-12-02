extends SceneTree
## RCG-TESTS: the world view's free-camera input mapping (RC-GODOT), against a stub renderer
## that records every call, headless. Checks relations, not the study's tuned rates:
## inverse steps cancel, opposite keys and drags cancel, drags are linear in pixels, each
## axis moves only its own camera quantity, and what must not happen does not.
##   scripts/hidden.sh godot --headless --path game --script res://tests/free_cam_input_test.gd

const View := preload("res://world/world_view.gd")
var failures := 0


class RendererStub:
	extends RefCounted
	var calls: Array[String] = []
	var free := false
	var size := Vector2i.ZERO
	var zoom := 1.0
	var steps: Array[int] = []
	var orbit := Vector2.ZERO
	var pan_px := Vector2.ZERO
	var pan_views := Vector2.ZERO
	var pointer := Vector2(-1, -1)
	var resets := 0
	var begins: Array[Vector2] = []
	var ends := 0
	## CAM: a pan drag's press and the cursor's picture points; `pan_px` is the cursor's way
	## from the press (what the renderer holds the point pressed on across).
	var pan_presses: Array[Vector2] = []
	var pan_tos: Array[Vector2] = []
	var pan_ends := 0
	func set_camera(_zoom: float, _center: Vector2, _screen: Vector2i) -> void:
		pass
	func take_frame():
		return null
	func pick(_x: int, _y: int, _radius: float) -> int:
		return -1
	func animal_at(_id: int) -> Vector2:
		return Vector2(-1, -1)
	func detach() -> void:
		pass
	func set_free(on: bool) -> void:
		calls.append("set_free")
		free = on
	func free_set_size(s: Vector2i) -> void:
		size = s
	func free_zoom(f: float) -> void:
		calls.append("zoom")
		zoom *= f
	func free_step_slice(n: int) -> int:
		calls.append("slice")
		steps.append(n)
		return -1
	func free_orbit(dyaw: float, dpitch: float) -> void:
		calls.append("orbit")
		orbit += Vector2(dyaw, dpitch)
	func free_orbit_begin(at: Vector2) -> void:
		calls.append("orbit_begin")
		begins.append(at)
	func free_orbit_drag(dyaw: float, dpitch: float) -> void:
		calls.append("orbit_drag")
		orbit += Vector2(dyaw, dpitch)
	func free_orbit_end() -> void:
		calls.append("orbit_end")
		ends += 1
	func free_pan_pixels(d: Vector2) -> void:
		calls.append("pan_px")
		pan_px += d
	func free_pan_begin(at: Vector2) -> void:
		calls.append("pan_begin")
		pan_presses.append(at)
	func free_pan_to(at: Vector2) -> void:
		calls.append("pan_to")
		pan_tos.append(at)
		pan_px = at - pan_presses.back()
	func free_pan_end() -> void:
		calls.append("pan_end")
		pan_ends += 1
	func free_pan_views(r: float, f: float) -> void:
		calls.append("pan_views")
		pan_views += Vector2(r, f)
	func free_set_pointer(at: Vector2, _radius: float) -> void:
		pointer = at
	func free_pick() -> Dictionary:
		return {"animal": -1}
	func free_follow(_id: int) -> void:
		pass
	func free_reset() -> void:
		calls.append("reset")
		resets += 1
	func clear() -> void:
		calls.clear()
		zoom = 1.0
		steps.clear()
		orbit = Vector2.ZERO
		pan_px = Vector2.ZERO
		pan_views = Vector2.ZERO
		begins.clear()
		ends = 0
		pan_presses.clear()
		pan_tos.clear()
		pan_ends = 0


func check(ok: bool, message: String) -> void:
	print(("PASS " if ok else "FAIL ") + message)
	if not ok:
		failures += 1


func near(a: Vector2, b: Vector2) -> bool:
	return a.distance_to(b) < 1e-4


func _initialize() -> void:
	run.call_deferred()


func wheel(b: MouseButton, alt := false, factor := 1.0) -> InputEventMouseButton:
	var e := InputEventMouseButton.new()
	e.button_index = b
	e.pressed = true
	e.factor = factor
	e.alt_pressed = alt
	e.position = Vector2(400, 300)
	return e


func button(b: MouseButton, pressed: bool, at := Vector2(400, 300)) -> InputEventMouseButton:
	var e := InputEventMouseButton.new()
	e.button_index = b
	e.pressed = pressed
	e.position = at
	return e


func motion(rel: Vector2, at: Vector2) -> InputEventMouseMotion:
	var e := InputEventMouseMotion.new()
	e.relative = rel
	e.position = at
	return e


func hold(keys: Array, pressed: bool) -> void:
	for k in keys:
		var e := InputEventKey.new()
		e.physical_keycode = k
		e.keycode = k
		e.pressed = pressed
		Input.parse_input_event(e)
	Input.flush_buffered_events()


## The free camera's pan and turn from holding `keys` for frames of `dts` seconds.
func keys_move(view: Control, r: RendererStub, keys: Array, dts: Array, fresh := true) -> Array:
	if fresh:
		r.clear()
	hold(keys, true)
	for dt in dts:
		view._input_pan(dt)
	hold(keys, false)
	return [r.pan_views, r.orbit]


func drag(view: Control, b: MouseButton, from: Vector2, moves: Array) -> void:
	view._gui_input(button(b, true, from))
	var at := from
	for m in moves:
		at += m
		view._gui_input(motion(m, at))
	view._gui_input(button(b, false, at))


func press_key(view: Control, k: Key) -> void:
	var e := InputEventKey.new()
	e.physical_keycode = k
	e.keycode = k
	e.pressed = true
	view._unhandled_key_input(e)


func run() -> void:
	root.size = Vector2i(800, 600)
	var view: Control = View.new()
	view.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	root.add_child(view)
	await process_frame
	var r := RendererStub.new()
	view.renderer = r
	view.raster_size = Vector2i(800, 600)
	var clicks := [0]
	view.animal_clicked.connect(func(_id): clicks[0] += 1)
	view.cell_clicked.connect(func(_c): clicks[0] += 1)
	# The pointer is off the view for the key checks: no screen-edge pan.
	view._mouse = Vector2(-1, -1)

	# --- off: nothing reaches the free camera ---
	view._gui_input(wheel(MOUSE_BUTTON_WHEEL_UP))
	view._gui_input(wheel(MOUSE_BUTTON_WHEEL_DOWN, true))
	drag(view, MOUSE_BUTTON_RIGHT, Vector2(400, 300), [Vector2(30, 10)])
	keys_move(view, r, [KEY_W, KEY_Q], [0.1], false)
	check(r.calls.is_empty(), "with the free camera off, wheel, drag and keys call nothing on it (%s)" % [r.calls])

	# --- the view turns it on and off (no key: CAM, V is gone), Home reframes ---
	press_key(view, KEY_V)
	check(not r.free and not view.free_camera and r.calls.is_empty(), "V does not turn the free camera on (%s)" % [r.calls])
	view.set_free_camera(true)
	check(r.free and view.free_camera, "set_free_camera turns the free camera on")
	check(r.size == Vector2i(800, 600), "at the view's size (%s)" % r.size)
	press_key(view, KEY_HOME)
	check(r.resets == 1, "Home frames it from today's view again")
	press_key(view, KEY_V)
	check(r.free and view.free_camera, "V does not turn it off")
	view.set_free_camera(false)
	check(not r.free and not view.free_camera, "set_free_camera(false) turns it off")
	view.set_free_camera(true)
	check(r.free, "and on again")

	# --- the wheel ---
	r.clear()
	view._gui_input(wheel(MOUSE_BUTTON_WHEEL_UP))
	var one_in := r.zoom
	view._gui_input(wheel(MOUSE_BUTTON_WHEEL_DOWN))
	check(one_in < 1.0 and absf(r.zoom - 1.0) < 1e-6, "a wheel step in then out comes back (in %.4f, back %.6f)" % [one_in, r.zoom])
	r.clear()
	view._gui_input(wheel(MOUSE_BUTTON_WHEEL_UP, false, 2.0))
	check(absf(r.zoom - one_in * one_in) < 1e-6, "a wheel event of factor 2 zooms as two steps (%.4f vs %.4f)" % [r.zoom, one_in * one_in])
	r.clear()
	view._gui_input(wheel(MOUSE_BUTTON_WHEEL_DOWN, true))
	view._gui_input(wheel(MOUSE_BUTTON_WHEEL_DOWN, true))
	view._gui_input(wheel(MOUSE_BUTTON_WHEEL_UP, true))
	check(r.steps == [-1, -1, 1] and r.zoom == 1.0, "Alt+wheel down cuts a level, up shows one, never zooms (%s)" % [r.steps])

	# --- orbiting: right or middle drag ---
	r.clear()
	drag(view, MOUSE_BUTTON_RIGHT, Vector2(400, 300), [Vector2(10, 0)])
	var turn_10 := r.orbit
	check(turn_10.x != 0.0 and turn_10.y == 0.0, "a sideways orbit drag turns and does not tilt (%s)" % turn_10)
	# Positive yaw turns the view to its right, so the camera swings left about the pivot and the
	# pivot's near side follows the cursor (Wrysk, 2026-12-02: the opposite read as inverted).
	check(turn_10.x > 0.0, "dragging right turns the view to the right, the near side following the cursor (%s)" % turn_10)
	r.clear()
	drag(view, MOUSE_BUTTON_RIGHT, Vector2(400, 300), [Vector2(0, 10)])
	var tilt_10 := r.orbit
	check(tilt_10.x == 0.0 and tilt_10.y != 0.0, "an up-down orbit drag tilts and does not turn (%s)" % tilt_10)
	r.clear()
	drag(view, MOUSE_BUTTON_MIDDLE, Vector2(400, 300), [Vector2(4, 3), Vector2(6, 7)])
	check(near(r.orbit, Vector2(turn_10.x, tilt_10.y)), "orbiting is linear in the pixels dragged, the middle button as the right (%s)" % r.orbit)
	r.clear()
	drag(view, MOUSE_BUTTON_RIGHT, Vector2(400, 300), [Vector2(25, -8), Vector2(-25, 8)])
	check(near(r.orbit, Vector2.ZERO), "dragging back where it started turns back (%s)" % r.orbit)
	check(r.pan_px == Vector2.ZERO and clicks[0] == 0, "an orbit drag neither pans nor clicks")
	r.clear()
	view._gui_input(motion(Vector2(30, 30), Vector2(430, 330)))
	check(r.orbit == Vector2.ZERO and r.pan_px == Vector2.ZERO, "after the button is let go, moving the mouse moves nothing")

	# --- ORBIT-PIVOT: the drag turns about the surface under its press ---
	r.clear()
	view._gui_input(button(MOUSE_BUTTON_RIGHT, true, Vector2(250, 420)))
	check(r.begins == [Vector2(250, 420)], "an orbit press sends its picture pixel (%s)" % [r.begins])
	view._gui_input(motion(Vector2(30, -5), Vector2(280, 415)))
	view._process(0.0)
	check(r.pointer == Vector2(250, 420), "while it drags, the pick stays at the press pixel (%s)" % r.pointer)
	check(r.calls.has("orbit_drag") and not r.calls.has("orbit"), "the drag's turn goes to the drag orbit (%s)" % [r.calls])
	view._gui_input(button(MOUSE_BUTTON_RIGHT, false, Vector2(280, 415)))
	check(r.ends == 1, "letting go ends the orbit once (%d)" % r.ends)
	view._process(0.0)
	# CAM-ANCHOR: the pointer was captured for the drag and is given back where it was pressed.
	var back := Vector2(250, 420) if view.anchor_glyph else Vector2(280, 415)
	check(r.pointer == back, "and the pick follows the cursor again, at %s (%s)" % [back, r.pointer])
	view.raster_size = Vector2i(400, 300)
	r.clear()
	view._gui_input(button(MOUSE_BUTTON_MIDDLE, true, Vector2(250, 420)))
	check(r.begins == [Vector2(125, 210)], "on a half-size picture the press pixel is the picture's (%s)" % [r.begins])
	view._gui_input(button(MOUSE_BUTTON_MIDDLE, false, Vector2(250, 420)))
	view.raster_size = Vector2i(800, 600)
	r.clear()
	view._gui_input(button(MOUSE_BUTTON_RIGHT, true, Vector2(250, 420)))
	view.set_free_camera(false)
	check(r.ends == 1, "turning the free camera off mid-drag ends the orbit (%d)" % r.ends)
	view.set_free_camera(true)
	r.clear()
	view._gui_input(motion(Vector2(30, 30), Vector2(300, 450)))
	check(r.orbit == Vector2.ZERO, "and the drag is over")
	view._mouse = Vector2(-1, -1)

	# --- panning: a left drag ---
	r.clear()
	drag(view, MOUSE_BUTTON_LEFT, Vector2(400, 300), [Vector2(3, 0), Vector2(9, -4), Vector2(-2, 6)])
	check(near(r.pan_px, Vector2(10, 2)), "a left drag pans by the whole drag, the first slop included (%s)" % r.pan_px)
	check(r.pan_presses == [Vector2(400, 300)] and r.pan_tos == [Vector2(412, 296), Vector2(410, 302)] and r.pan_ends == 1,
		"CAM: the drag holds its press point and sends the cursor's picture points past the slop, then lets go once (%s, %s, %d)" % [r.pan_presses, r.pan_tos, r.pan_ends])
	check(not r.calls.has("pan_px"), "CAM: no drag moves by pixels where the renderer holds the press point")
	check(clicks[0] == 0 and r.orbit == Vector2.ZERO, "a drag is not a click and does not orbit")
	r.clear()
	drag(view, MOUSE_BUTTON_LEFT, Vector2(400, 300), [Vector2(2, 1), Vector2(1, 1)])
	check(r.pan_px == Vector2.ZERO and clicks[0] == 2, "a jiggle within the click slop is a click (animal and cell), not a pan")
	clicks[0] = 0
	# The picture at half the view's size: drags and the cursor in the picture's pixels.
	view.raster_size = Vector2i(400, 300)
	r.clear()
	drag(view, MOUSE_BUTTON_LEFT, Vector2(400, 300), [Vector2(20, 0), Vector2(0, 10)])
	check(near(r.pan_px, Vector2(10, 5)), "a drag on a half-size picture pans half the screen pixels (%s)" % r.pan_px)
	view._mouse = Vector2(401, 299)
	view._process(0.0)
	check(r.pointer == Vector2(200, 149), "and the cursor is sent at the same scale (%s)" % r.pointer)
	view.raster_size = Vector2i(800, 600)
	view._mouse = Vector2(-1, -1)

	# --- keys ---
	var w: Vector2 = keys_move(view, r, [KEY_W], [0.1])[0]
	var s: Vector2 = keys_move(view, r, [KEY_S], [0.1])[0]
	var a: Vector2 = keys_move(view, r, [KEY_A], [0.1])[0]
	var d: Vector2 = keys_move(view, r, [KEY_D], [0.1])[0]
	check(w.y > 0.0 and w.x == 0.0 and near(s, -w), "W pans forward, S as far back (%s, %s)" % [w, s])
	check(d.x > 0.0 and d.y == 0.0 and near(a, -d), "D pans right, A as far left (%s, %s)" % [d, a])
	check(near(keys_move(view, r, [KEY_UP], [0.1])[0], w) and near(keys_move(view, r, [KEY_LEFT], [0.1])[0], a), "the arrows pan as WASD")
	check(near(keys_move(view, r, [KEY_W, KEY_S], [0.1])[0], Vector2.ZERO), "W and S together cancel")
	var diag: Vector2 = keys_move(view, r, [KEY_W, KEY_D], [0.1])[0]
	check(absf(diag.length() - w.length()) < 1e-5 and diag.x > 0.0 and diag.y > 0.0, "a diagonal pans no faster than straight (%s)" % diag)
	var halves: Vector2 = keys_move(view, r, [KEY_W], [0.05, 0.05])[0]
	check(near(halves, w), "a key's pan is proportional to the time held (%s vs %s)" % [halves, w])
	var e: Vector2 = keys_move(view, r, [KEY_E], [0.1])[1]
	var q: Vector2 = keys_move(view, r, [KEY_Q], [0.1])[1]
	check(e.x != 0.0 and e.y == 0.0 and near(q, -e), "Q and E turn opposite ways, equally, without tilting (%s, %s)" % [q, e])
	check(near(keys_move(view, r, [KEY_Q, KEY_E], [0.1])[1], Vector2.ZERO), "Q and E together cancel")
	keys_move(view, r, [KEY_E], [0.1])
	check(r.calls.has("orbit") and not r.calls.has("orbit_drag"), "the keys turn about the focus, never the drag's pivot (%s)" % [r.calls])
	check(near(keys_move(view, r, [KEY_E], [0.05, 0.05])[1], e), "a turn is proportional to the time held")
	var moved: Array = keys_move(view, r, [KEY_W, KEY_E], [0.1])
	check(near(moved[0], w) and near(moved[1], e), "a pan key and a turn key together do both")

	# --- the screen edge (needs the window's focus, which a headless run may not have) ---
	view._mouse = Vector2(400, 300)
	var middle: Vector2 = keys_move(view, r, [], [0.1])[0]
	check(middle == Vector2.ZERO, "the pointer in the middle of the view pans nothing")
	if view.get_window().has_focus():
		view._mouse = Vector2(2, 300)
		check(near(keys_move(view, r, [], [0.1])[0], a), "the pointer at the left edge pans as A")
		view._mouse = Vector2(400, 599)
		check(near(keys_move(view, r, [], [0.1])[0], s), "at the bottom edge as S")
	else:
		print("SKIP the screen edge: the headless window has no focus")
	view._mouse = Vector2(-1, -1)

	# --- input off: nothing ---
	view.input_enabled = false
	r.clear()
	view._gui_input(wheel(MOUSE_BUTTON_WHEEL_UP))
	drag(view, MOUSE_BUTTON_LEFT, Vector2(400, 300), [Vector2(30, 0)])
	keys_move(view, r, [KEY_W, KEY_E], [0.1], false)
	check(r.calls.is_empty(), "with input off, nothing reaches the free camera (%s)" % [r.calls])
	view.input_enabled = true

	# --- a resize reaches the picture size ---
	root.size = Vector2i(640, 360)
	await process_frame
	check(r.size == Vector2i(view.size), "a resize sets the picture's size (%s vs %s)" % [r.size, view.size])

	print("RESULT ", "PASS" if failures == 0 else "FAIL %d" % failures)
	view.renderer = null
	view.queue_free()
	quit(1 if failures > 0 else 0)
