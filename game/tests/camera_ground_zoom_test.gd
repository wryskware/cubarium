extends SceneTree
## Run the view against bare terrain (pass -- torus to check a hazed-out lap). Its centre pixel picks the top of a
## terrain cell, independently of the CPU ray used by the wheel.
const View := preload("res://world/world_view.gd")
var failed := 0
var session := CubariumSession.new()
var view := View.new()


func _initialize() -> void:
	run.call_deferred()


func check(ok: bool, message: String) -> void:
	print(("PASS " if ok else "FAIL ") + message)
	if not ok:
		failed += 1


func until(condition: Callable, seconds: float) -> bool:
	var deadline := Time.get_ticks_msec() + int(1000.0 * seconds)
	while not condition.call() and Time.get_ticks_msec() < deadline:
		await process_frame
	return condition.call()


func run() -> void:
	# An odd-sized raster gives the exact middle ray its own texel.
	view.size = Vector2(801, 451)
	root.add_child(view)
	var cfg := ProjectSettings.globalize_path("res://../config/desktop/terrarium-wide.toml")
	var torus := "torus" in OS.get_cmdline_user_args()
	var spec := {"config": cfg, "seed": 5, "topology": "torus" if torus else "ring"}
	var dimensions: Array = session.query("spec", spec)["size"]
	var refused := session.generate_candidates(spec, 1)
	if refused != "" or not await until(func():
		var c: Array = session.candidates()
		return not c.is_empty() and c[0].state == "ready", 60.0):
		check(false, "generate terrain")
		finish()
		return
	view.set_free_camera(true)
	view.show_view(session.candidate_ref(0))
	if not await until(func(): return view.frame_free and view.frames_shown > 0, 90.0):
		check(false, "terrain drew a free frame")
		finish()
		return
	var r = view.renderer
	var opening: Dictionary = r.free_camera()
	if not torus:
		# At the far wall's foot, half a lap must cover at least half the picture.
		var width := float(dimensions[0])
		var wall := Vector3(opening.focus.x, 0, float(dimensions[2]))
		var quarter := Vector3(width * 0.25, 0, 0)
		var left: Vector2 = r.free_world_screen(wall - quarter)
		var right: Vector2 = r.free_world_screen(wall + quarter)
		check(2.0 * (right.x - left.x) >= float(view.raster_size.x) - 0.01,
			"opening spans at most one lap across the back wall")
	# Straight down onto the interior of one column, focusing well above the terrain.
	var air := Vector3(floorf(float(dimensions[0]) / 2.0) + 0.5, float(dimensions[1]) + 50.0,
		floorf(float(dimensions[2]) / 2.0) + 0.5)
	r.free_set_focus(air)
	r.free_orbit(0.0, 90.0 - float(opening.pitch))
	view._mouse = view.size * 0.5
	var middle := Vector2i(view.size * 0.5)
	if not await until(func():
		var c: Dictionary = r.free_camera()
		var pick: Dictionary = r.free_pick()
		return c.get("drawn_focus", Vector3.ZERO).is_equal_approx(air) \
			and is_equal_approx(c.get("drawn_pitch", 0.0), 90.0) \
			and pick.get("at") == middle and pick.get("cell", Vector3i.ZERO).x == int(air.x) \
			and pick.get("cell", Vector3i.ZERO).z == int(air.z) and pick.get("face") == 1, 15.0):
		check(false, "read the centre ground cell in the delivered top view")
		finish()
		return
	var ground_y := float(r.free_pick().cell.y + 1)
	var wheel := InputEventMouseButton.new()
	wheel.button_index = MOUSE_BUTTON_WHEEL_UP
	wheel.position = Vector2(75, 120)
	wheel.factor = 100.0
	wheel.pressed = true
	view._gui_input(wheel)
	var focus: Vector3 = r.free_camera().focus
	check(focus.is_equal_approx(Vector3(air.x, ground_y, air.z)),
		"wheel away from the middle targets the centre terrain cell")
	var key := InputEventKey.new()
	key.physical_keycode = KEY_HOME
	key.pressed = true
	view._unhandled_key_input(key)
	check(await until(func():
		var c: Dictionary = r.free_camera()
		return c.get("drawn_focus", air).is_equal_approx(opening.focus) \
			and is_equal_approx(c.get("drawn_zoom", 0.0), opening.zoom) \
			and is_equal_approx(c.get("drawn_pitch", 0.0), opening.pitch), 15.0),
		"Home restores the delivered opening focus, distance and pitch")
	if torus:
		# A shallow ray would meet a distant terrain lap, but this delivered
		# frame's surface buffer says sky. The ordinary zoom keeps its air focus.
		r.free_set_focus(air)
		r.free_orbit(0.0, 10.0 - float(opening.pitch))
		r.free_zoom(3000.0 / float(opening.zoom))
		var sky := await until(func():
			var c: Dictionary = r.free_camera()
			var pick: Dictionary = r.free_pick()
			return is_equal_approx(c.get("drawn_zoom", 0.0), 3000.0) \
				and pick.get("at") == middle and pick.get("sky", false), 15.0)
		wheel.factor = 1.0
		view._gui_input(wheel)
		check(sky and r.free_camera().focus.is_equal_approx(air) and r.free_camera().zoom < 3000.0,
			"a sky pixel keeps the existing focus even above a wrapping terrain lap")
	finish()


func finish() -> void:
	view.detach()
	session.close()
	view.queue_free()
	quit(1 if failed else 0)
