extends SceneTree
## RC-GODOT: the world view's free-camera controls reach the renderer (a stub), headless.
##   godot --headless --path game --script res://tests/free_cam_test.gd

const View := preload("res://world/world_view.gd")
var failures := 0


class RendererStub:
	extends RefCounted
	var free := false
	var size := Vector2i.ZERO
	var zoom := 1.0
	var steps := 0
	var orbit := Vector2.ZERO
	var pan_px := Vector2.ZERO
	var pan_views := Vector2.ZERO
	var pointer := Vector2(-1, -1)
	var reply := {"at": Vector2i(400, 300), "animal": 7, "cell": Vector3i(1, 2, 3)}
	var following := -1
	var resets := 0
	func set_camera(_zoom: float, _center: Vector2, _screen: Vector2i) -> void:
		pass
	func take_frame():
		return null
	func pick(_x: int, _y: int, _radius: float) -> int:
		return -1
	func detach() -> void:
		pass
	func set_free(on: bool) -> void:
		free = on
	func free_set_size(s: Vector2i) -> void:
		size = s
	func free_zoom(f: float) -> void:
		zoom *= f
	func free_step_slice(n: int) -> int:
		steps += n
		return steps
	func free_orbit(dyaw: float, dpitch: float) -> void:
		orbit += Vector2(dyaw, dpitch)
	func free_pan_pixels(d: Vector2) -> void:
		pan_px += d
	func free_pan_views(r: float, f: float) -> void:
		pan_views += Vector2(r, f)
	func free_set_pointer(at: Vector2, _radius: float) -> void:
		pointer = at
	func free_pick() -> Dictionary:
		return reply
	func free_follow(id: int) -> void:
		following = id
	func free_reset() -> void:
		resets += 1


func check(ok: bool, message: String) -> void:
	print(("PASS " if ok else "FAIL ") + message)
	if not ok:
		failures += 1


func _initialize() -> void:
	run.call_deferred()


func wheel(button: MouseButton, alt := false) -> InputEventMouseButton:
	var e := InputEventMouseButton.new()
	e.button_index = button
	e.pressed = true
	e.factor = 1.0
	e.alt_pressed = alt
	e.position = Vector2(400, 300)
	return e


func button(b: MouseButton, pressed: bool, at := Vector2(400, 300)) -> InputEventMouseButton:
	var e := InputEventMouseButton.new()
	e.button_index = b
	e.pressed = pressed
	e.position = at
	return e


func motion(rel: Vector2, at := Vector2(400, 300)) -> InputEventMouseMotion:
	var e := InputEventMouseMotion.new()
	e.relative = rel
	e.position = at
	return e


func key(k: Key, pressed: bool) -> void:
	var e := InputEventKey.new()
	e.physical_keycode = k
	e.keycode = k
	e.pressed = pressed
	Input.parse_input_event(e)
	Input.flush_buffered_events()


func run() -> void:
	root.size = Vector2i(800, 600)
	var view: Control = View.new()
	view.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	root.add_child(view)
	await process_frame
	var r := RendererStub.new()
	view.renderer = r
	view.raster_size = Vector2i(800, 600)
	view.set_free_camera(true)
	check(r.free and r.size == Vector2i(view.size), "the toggle turns the renderer's free camera on at the view's size")

	view._gui_input(wheel(MOUSE_BUTTON_WHEEL_UP))
	check(r.zoom < 1.0, "the wheel up zooms in (%.3f)" % r.zoom)
	view._gui_input(wheel(MOUSE_BUTTON_WHEEL_DOWN, true))
	check(r.steps == -1 and r.zoom < 1.0, "Alt+wheel steps the max visible level, without zooming")

	view._gui_input(button(MOUSE_BUTTON_RIGHT, true))
	view._gui_input(motion(Vector2(10, 4)))
	view._gui_input(button(MOUSE_BUTTON_RIGHT, false))
	check(r.orbit.x != 0.0 and r.orbit.y != 0.0 and r.pan_px == Vector2.ZERO, "a right drag orbits (%s)" % r.orbit)
	var orbit := r.orbit
	view._gui_input(button(MOUSE_BUTTON_MIDDLE, true))
	view._gui_input(motion(Vector2(10, 0)))
	view._gui_input(button(MOUSE_BUTTON_MIDDLE, false))
	check(r.orbit.x != orbit.x, "a middle drag orbits too")

	view._gui_input(button(MOUSE_BUTTON_LEFT, true))
	view._gui_input(motion(Vector2(20, 0), Vector2(420, 300)))
	view._gui_input(motion(Vector2(5, 0), Vector2(425, 300)))
	view._gui_input(button(MOUSE_BUTTON_LEFT, false, Vector2(425, 300)))
	check(r.pan_px == Vector2(25, 0), "a left drag pans by the picture pixels dragged (%s)" % r.pan_px)

	var clicked := [-2, Vector3i.ZERO]
	view.animal_clicked.connect(func(id): clicked[0] = id)
	view.cell_clicked.connect(func(c): clicked[1] = c)
	view._gui_input(button(MOUSE_BUTTON_LEFT, true))
	view._gui_input(button(MOUSE_BUTTON_LEFT, false))
	check(clicked[0] == 7 and clicked[1] == Vector3i(1, 2, 3), "a click picks the animal and the cell under the cursor (%s)" % [clicked])

	var release_at := Vector2(480, 320)
	var events := []
	view.animal_clicked.connect(func(id): events.append(id))
	view.cell_clicked.connect(func(cell): events.append(cell))
	view._gui_input(button(MOUSE_BUTTON_LEFT, true, release_at))
	view._process(0.016)
	check(r.pointer == release_at, "holding a click keeps the pressed pixel under the probe")
	view._gui_input(button(MOUSE_BUTTON_LEFT, false, release_at))
	view._gui_input(motion(Vector2(15, 0), release_at + Vector2(15, 0)))
	view._process(0.016)
	check(events.is_empty() and r.pointer == release_at, "the old hover cannot select and moving away preserves the click")
	r.reply = {"at": Vector2i(release_at), "animal": -1, "cell": Vector3i(4, 5, 6)}
	view._process(0.016)
	view._process(0.016)
	check(events == [-1, Vector3i(4, 5, 6)], "one empty-ground reply sends animal then cell once")

	view._mouse = Vector2(400, 300)
	view._process(0.016)
	check(r.pointer == Vector2(400, 300), "the cursor is sent as a picture pixel (%s)" % r.pointer)

	key(KEY_W, true)
	key(KEY_E, true)
	var before := r.orbit
	view._input_pan(0.1)
	key(KEY_W, false)
	key(KEY_E, false)
	check(r.pan_views.y > 0.0 and r.pan_views.x == 0.0, "W pans forward (%s)" % r.pan_views)
	check(r.orbit.x > before.x, "E turns")

	view.follow(5)
	check(r.following == 5, "follow reaches the free camera")
	r.pan_views = Vector2.ZERO
	key(KEY_A, true)
	view._input_pan(0.1)
	key(KEY_A, false)
	check(r.following == -1 and r.pan_views.x < 0.0, "panning by hand stops following")

	view.reset_framing()
	check(r.resets == 1, "Home frames the free camera from today's view again")
	view.set_free_camera(false)
	check(not r.free, "the toggle turns it off")
	print("RESULT ", "PASS" if failures == 0 else "FAIL %d" % failures)
	view.renderer = null
	view.queue_free()
	quit(1 if failures > 0 else 0)
