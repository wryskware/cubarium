extends SceneTree
## CAM-ANCHOR (Wrysk 2026-12-02, mock-up C): the free camera's anchor glyphs through the view's
## own input, against a stub renderer whose drawn zoom the script sets, headless:
##   godot --headless --path game --script res://tests/camera_anchor_glyph_test.gd
## An orbit drag (right or middle) draws the orbit glyph at its press point from press to
## release, not before or after, and holds the pointer captured meanwhile; every way it ends
## gives the pointer back (release, a release a tool takes, `_end_orbit`, the view locked
## mid-drag, input off, focus lost, hidden, detached, leaving the tree). A wheel notch shows the
## zoom cursor until the drawn zoom has reached the asked one and 0.25 s have passed; alt+wheel
## and a locked view show neither glyph; with the switch off neither appears.
## The display server is headless here, so the pointer itself cannot be read: the view's own
## state (`pointer_captured`, the glyph, its cursor shape) is checked, and `Input.mouse_mode` is
## only printed.

const View := preload("res://world/world_view.gd")
var failures := 0


class RendererStub:
	extends RefCounted
	var locked := false
	var zoom := 10.0
	var drawn_zoom := 10.0
	var orbit_begun := 0
	var orbit_ended := 0
	var slices := 0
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
	func free_only() -> bool:
		return true
	func set_free(_on: bool) -> void:
		pass
	func free_set_size(_s: Vector2i) -> void:
		pass
	func free_set_locked(on: bool) -> void:
		locked = on
	func free_camera() -> Dictionary:
		return {"locked": locked, "top": false, "zoom": zoom, "drawn_zoom": drawn_zoom}
	func free_zoom(f: float) -> void:
		zoom *= f
	func free_step_slice(n: int) -> int:
		slices += 1
		return n
	func free_orbit(_dyaw: float, _dpitch: float) -> void:
		pass
	func free_orbit_begin(_at: Vector2) -> void:
		orbit_begun += 1
	func free_orbit_drag(_dyaw: float, _dpitch: float) -> void:
		pass
	func free_orbit_end() -> void:
		orbit_ended += 1
	func free_pan_views(_r: float, _f: float) -> void:
		pass
	func free_set_pointer(_at: Vector2, _radius: float) -> void:
		pass
	func free_pick() -> Dictionary:
		return {"animal": -1}
	func free_follow(_id: int) -> void:
		pass
	func free_reset() -> void:
		pass


## A tool that takes every pointer event (the orbit's release must still end it).
class GreedyTool:
	extends RefCounted
	func tool_input(_e: InputEvent) -> bool:
		return true
	func tool_key(_e: InputEvent) -> bool:
		return false


func check(ok: bool, message: String) -> void:
	print(("PASS " if ok else "FAIL ") + message)
	if not ok:
		failures += 1


func _initialize() -> void:
	run.call_deferred()


func until(condition: Callable, seconds: float) -> bool:
	var deadline := Time.get_ticks_msec() + int(1000.0 * seconds)
	while not condition.call() and Time.get_ticks_msec() < deadline:
		await process_frame
	return condition.call()


func button(b: MouseButton, pressed: bool, at: Vector2) -> InputEventMouseButton:
	var e := InputEventMouseButton.new()
	e.button_index = b
	e.pressed = pressed
	e.position = at
	return e


func move(view: Control, at: Vector2, rel: Vector2) -> void:
	var m := InputEventMouseMotion.new()
	m.position = at
	m.relative = rel
	view._gui_input(m)


func wheel(view: Control, at: Vector2, alt := false) -> void:
	var e := button(MOUSE_BUTTON_WHEEL_UP, true, at)
	e.factor = 1.0
	e.alt_pressed = alt
	view._gui_input(e)


func make_view(glyph: bool) -> Array:
	var view: Control = View.new()
	view.anchor_glyph = glyph
	view.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	root.add_child(view)
	await process_frame
	var r := RendererStub.new()
	view.renderer = r
	view.raster_size = Vector2i(800, 600)
	view.baseline_size = Vector2i(800, 600)
	view.set_free_camera(true)
	return [view, r]


## Press an orbit at `at` and drag the hand well away from it.
func start_orbit(view: Control, at: Vector2, b := MOUSE_BUTTON_RIGHT) -> void:
	view._gui_input(button(b, true, at))
	var hand := at
	for i in 5:
		hand += Vector2(37, -11)
		move(view, hand, Vector2(37, -11))


func tool_takes_release(view: Control) -> void:
	view.tool = GreedyTool.new()
	view._gui_input(button(MOUSE_BUTTON_RIGHT, false, Vector2(10, 10)))


func run() -> void:
	seed(7)
	root.size = Vector2i(800, 600)
	var made: Array = await make_view(true)
	var view: Control = made[0]
	var r: RendererStub = made[1]
	var mode_before := Input.mouse_mode
	print("NOTE headless Input.mouse_mode before any orbit: %d" % mode_before)

	# --- an orbit drag: the glyph at the press, from press to release ---
	var p := Vector2(300, 200)
	move(view, p, Vector2.ZERO)
	check(view.orbit_glyph_at() == Vector2(-1, -1) and not view.pointer_captured(), "no glyph and no capture before a press")
	view._gui_input(button(MOUSE_BUTTON_RIGHT, true, p))
	check(view.orbit_glyph_at() == p, "the press draws the orbit glyph at the press point (%s)" % view.orbit_glyph_at())
	check(view.pointer_captured(), "the press captures the pointer")
	print("NOTE headless Input.mouse_mode while orbiting: %d (captured is %d)" % [Input.mouse_mode, Input.MOUSE_MODE_CAPTURED])
	var hand := p
	for i in 6:
		hand += Vector2(41, 17)
		move(view, hand, Vector2(41, 17))
		await process_frame
		if view.orbit_glyph_at() != p:
			check(false, "frame %d of the drag: the glyph stays at the press (%s)" % [i, view.orbit_glyph_at()])
	check(view.orbit_glyph_at() == p and view.pointer_captured(), "the glyph stays at the press while the hand travels")
	view._gui_input(button(MOUSE_BUTTON_RIGHT, false, hand))
	check(view.orbit_glyph_at() == Vector2(-1, -1), "the release takes the glyph away")
	check(not view.pointer_captured(), "the release gives the pointer back")
	check(Input.mouse_mode == mode_before, "the pointer mode is the one before the press (%d)" % Input.mouse_mode)
	check(view._mouse == p, "the pointer is given back at the press point, not where the hand went (%s)" % view._mouse)
	check(r.orbit_begun == 1 and r.orbit_ended == 1, "the renderer saw one orbit begin and end (%d, %d)" % [r.orbit_begun, r.orbit_ended])
	await process_frame
	check(view.orbit_glyph_at() == Vector2(-1, -1) and not view.pointer_captured(), "nothing comes back after the release")

	# --- the middle button too ---
	start_orbit(view, Vector2(120, 400), MOUSE_BUTTON_MIDDLE)
	check(view.orbit_glyph_at() == Vector2(120, 400) and view.pointer_captured(), "a middle-button orbit draws the glyph and captures")
	view._gui_input(button(MOUSE_BUTTON_MIDDLE, false, Vector2(500, 100)))
	check(view.orbit_glyph_at() == Vector2(-1, -1) and not view.pointer_captured(), "its release ends both")

	# --- every other ending gives the pointer back ---
	var endings := {
		"_end_orbit() called": func(): view._end_orbit(),
		"the view locked mid-drag": func(): view.set_camera_locked(true),
		"input turned off": func(): view.input_enabled = false,
		"the application losing focus": func(): view.notification(Node.NOTIFICATION_APPLICATION_FOCUS_OUT),
		"the window losing focus": func(): view.notification(Node.NOTIFICATION_WM_WINDOW_FOCUS_OUT),
		"the view hidden": func(): view.visible = false,
		"the view detached": func(): view.detach(),
		"the view leaving the tree": func(): root.remove_child(view),
		"the release taken by a tool": tool_takes_release.bind(view),
	}
	for name in endings:
		var at := Vector2(200 + randi() % 300, 150 + randi() % 300)
		start_orbit(view, at)
		var began: bool = view.pointer_captured() and view.orbit_glyph_at() == at
		endings[name].call()
		check(began and not view.pointer_captured() and view.orbit_glyph_at() == Vector2(-1, -1) \
			and Input.mouse_mode == mode_before,
			"%s: the glyph goes and the pointer is given back (began %s)" % [name, began])
		# Put the view back as it was.
		view.tool = null
		if view.get_parent() == null:
			root.add_child(view)
		view.visible = true
		view.input_enabled = true
		if view.camera_locked:
			view.set_camera_locked(false)
		await process_frame
	check(r.orbit_begun == r.orbit_ended, "every orbit begun was ended at the renderer (%d, %d)" % [r.orbit_begun, r.orbit_ended])

	# --- the wheel: the zoom cursor until the zoom has settled and 0.25 s have passed ---
	var w := Vector2(500, 260)
	move(view, w, Vector2.ZERO)
	check(not view.zoom_glyph_shown() and view.mouse_default_cursor_shape == Control.CURSOR_ARROW, "the arrow before the wheel")
	var t0 := Time.get_ticks_msec()
	wheel(view, w)
	check(view.zoom_glyph_shown() and view.mouse_default_cursor_shape == View.ZOOM_CURSOR, "a notch shows the zoom cursor")
	check(not view.pointer_captured(), "the wheel leaves the pointer free")
	# The drawn zoom has not reached the asked one: the glyph stays past 0.25 s.
	r.drawn_zoom = r.zoom * 1.5
	await until(func(): return Time.get_ticks_msec() - t0 >= 450, 2.0)
	check(view.zoom_glyph_shown(), "still easing after 0.45 s: the zoom cursor stays")
	r.drawn_zoom = r.zoom
	var gone := await until(func(): return not view.zoom_glyph_shown(), 1.0)
	check(gone and view.mouse_default_cursor_shape == Control.CURSOR_ARROW, "once the drawn zoom reaches the asked one the arrow is back")
	# Settled at once: still shown until 0.25 s after the notch.
	t0 = Time.get_ticks_msec()
	wheel(view, w)
	r.drawn_zoom = r.zoom
	await process_frame
	await process_frame
	var early := Time.get_ticks_msec() - t0
	if early < 200:
		check(view.zoom_glyph_shown(), "settled at once, it stays the first %d ms" % early)
	else:
		print("NOTE two frames took %d ms: the early hold is not judged" % early)
	gone = await until(func(): return not view.zoom_glyph_shown(), 1.5)
	var held := Time.get_ticks_msec() - t0
	check(gone and held >= 250, "settled, it goes once 0.25 s have passed (after %d ms)" % held)
	# A later notch holds it on again from that notch.
	wheel(view, w)
	await until(func(): return false, 0.15)
	wheel(view, w)
	r.drawn_zoom = r.zoom
	t0 = Time.get_ticks_msec()
	gone = await until(func(): return not view.zoom_glyph_shown(), 1.5)
	check(gone and Time.get_ticks_msec() - t0 >= 240, "each notch holds it 0.25 s from that notch (%d ms)" % (Time.get_ticks_msec() - t0))
	# The pointer leaving the view, and input off, take it away at once.
	wheel(view, w)
	r.drawn_zoom = r.zoom * 2.0
	view.notification(Control.NOTIFICATION_MOUSE_EXIT)
	check(not view.zoom_glyph_shown() and view.mouse_default_cursor_shape == Control.CURSOR_ARROW, "the pointer leaving the view brings the arrow back")
	wheel(view, w)
	view.input_enabled = false
	await process_frame
	check(not view.zoom_glyph_shown(), "input off brings the arrow back")
	view.input_enabled = true
	r.drawn_zoom = r.zoom

	# --- alt+wheel steps the slice and shows neither glyph ---
	var slices := r.slices
	wheel(view, w, true)
	check(r.slices == slices + 1, "alt+wheel steps the slice")
	check(not view.zoom_glyph_shown() and view.mouse_default_cursor_shape == Control.CURSOR_ARROW and view.orbit_glyph_at() == Vector2(-1, -1),
		"alt+wheel shows neither glyph")

	# --- a locked view shows neither ---
	view.set_camera_locked(true)
	view._gui_input(button(MOUSE_BUTTON_RIGHT, true, p))
	check(view.orbit_glyph_at() == Vector2(-1, -1) and not view.pointer_captured(), "locked, a right press draws no glyph and captures nothing")
	view._gui_input(button(MOUSE_BUTTON_RIGHT, false, p))
	var z := r.zoom
	wheel(view, w)
	check(r.zoom != z, "locked, the wheel still zooms")
	check(not view.zoom_glyph_shown() and view.mouse_default_cursor_shape == Control.CURSOR_ARROW, "locked, the wheel shows no zoom cursor")
	view.set_camera_locked(false)
	r.drawn_zoom = r.zoom
	root.remove_child(view)
	view.free()

	# --- the switch off: neither glyph, the pointer left alone ---
	made = await make_view(false)
	var off: Control = made[0]
	var ro: RendererStub = made[1]
	start_orbit(off, p)
	check(off.orbit_glyph_at() == Vector2(-1, -1) and not off.pointer_captured() and Input.mouse_mode == mode_before,
		"switch off: an orbit draws no glyph and leaves the pointer alone")
	check(ro.orbit_begun == 1, "switch off: the orbit still runs")
	off._gui_input(button(MOUSE_BUTTON_RIGHT, false, p))
	wheel(off, w)
	await process_frame
	check(not off.zoom_glyph_shown() and off.mouse_default_cursor_shape == Control.CURSOR_ARROW, "switch off: the wheel leaves the arrow")
	check(off.get_node_or_null("OrbitGlyph") == null, "switch off: no glyph node is made")
	root.remove_child(off)
	off.free()

	print("camera_anchor_glyph_test: %d failure(s)" % failures)
	quit(1 if failures else 0)
