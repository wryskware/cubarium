extends SceneTree
## CAM-COLLIDE through the view's own input: the wheel and an orbit drag on real terrain. Looking
## straight down at one column, a full wheel-in stops with the drawn eye at least the clearance
## (4 voxels, the closest zoom) over the ground the middle shows; an orbit drag then tilted to
## the lowest tilt keeps that eye at least the clearance over the same ground, at the tilt asked
## (the camera rises; the tilt is not refused), where before the eye came down to 0.35 over it.
const View := preload("res://world/world_view.gd")
const CLEARANCE := 4.0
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


## The drawn eye: the drawn focus less the drawn forward times the drawn distance.
func drawn_eye(c: Dictionary) -> Vector3:
	var yaw := deg_to_rad(float(c.drawn_yaw))
	var pitch := deg_to_rad(float(c.drawn_pitch))
	var forward := Vector3(sin(yaw) * cos(pitch), -sin(pitch), cos(yaw) * cos(pitch))
	return c.drawn_focus - forward * float(c.drawn_zoom)


## Whether the eye's clearance box (4 each way) reaches across over the column under `air`
## (the column's middle is `air`'s x and z): then the eye must be the clearance over its top.
func over_column(e: Vector3, air: Vector3) -> bool:
	return absf(e.x - air.x) < CLEARANCE + 0.5 and absf(e.z - air.z) < CLEARANCE + 0.5


func settled(r) -> bool:
	var c: Dictionary = r.free_camera()
	var before: Vector3 = c.get("drawn_focus", Vector3.INF)
	return c.has("drawn_focus") and is_equal_approx(float(c.drawn_zoom), float(c.zoom)) \
		and absf(float(c.drawn_pitch) - float(c.pitch)) < 0.01 and before == r.free_camera().drawn_focus


func run() -> void:
	view.size = Vector2(801, 451)
	root.add_child(view)
	var cfg := ProjectSettings.globalize_path("res://../config/desktop/terrarium-wide.toml")
	var spec := {"config": cfg, "seed": 5, "topology": "ring"}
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
	# Straight down onto the middle of one column, from well above the terrain.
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
			and pick.get("at") == middle and pick.get("face") == 1, 15.0):
		check(false, "read the ground cell under the middle of the top view")
		finish()
		return
	var ground_y := float(r.free_pick().cell.y + 1)
	# A full wheel-in, a notch a frame, each on the picture then shown.
	var wheel := InputEventMouseButton.new()
	wheel.button_index = MOUSE_BUTTON_WHEEL_UP
	wheel.position = view.size * 0.5
	wheel.factor = 1.0
	wheel.pressed = true
	for i in 80:
		view._gui_input(wheel)
		await process_frame
	await until(func(): return settled(r), 15.0)
	var eye := drawn_eye(r.free_camera())
	check(eye.y >= ground_y + CLEARANCE - 0.01,
		"a full wheel-in keeps the eye the clearance over the ground it aims at (%.3f over)" % (eye.y - ground_y))
	# How close it comes depends on the columns the clearance box reaches (a step beside this
	# column holds the eye that much higher), which this script cannot read: the exact stop on
	# known ground is checked in Rust (hosted_collide_independent.rs). Printed, not judged.
	print("NOTE the wheel stopped %.3f over the ground under the middle" % (eye.y - ground_y))
	# An orbit drag pressed at the middle, dragged up: the asked tilt goes to the lowest.
	var press := InputEventMouseButton.new()
	press.button_index = MOUSE_BUTTON_RIGHT
	press.position = view.size * 0.5
	press.pressed = true
	view._gui_input(press)
	for i in 60:
		var move := InputEventMouseMotion.new()
		move.position = view.size * 0.5
		move.relative = Vector2(0.0, -20.0)
		view._gui_input(move)
		await process_frame
		var c: Dictionary = r.free_camera()
		if c.has("drawn_focus"):
			var e := drawn_eye(c)
			if over_column(e, air) and e.y < ground_y + CLEARANCE - 0.01:
				check(false, "frame %d: the drawn eye %s is under the clearance over the ground" % [i, e])
	press.pressed = false
	view._gui_input(press)
	await until(func(): return settled(r), 15.0)
	var c: Dictionary = r.free_camera()
	# HORIZON (c06616992): the lowest tilt is `[light] camera_pitch_min_deg` (5 before), read
	# from the renderer rather than pinned.
	var lowest = r.render_option("light.camera_pitch_min_deg")
	check(lowest != null and is_equal_approx(float(c.pitch), float(lowest)),
		"the drag asked the lowest tilt (%.2f; [light] camera_pitch_min_deg %s)" % [float(c.pitch), str(lowest)])
	check(absf(float(c.drawn_pitch) - float(c.pitch)) < 0.01, "the drawn camera keeps the asked tilt")
	eye = drawn_eye(c)
	# The low eye stands back from the column by its distance; the ground it must clear is only
	# known here while its box still reaches the column.
	if over_column(eye, air):
		check(eye.y >= ground_y + CLEARANCE - 0.01,
			"tilted to the lowest at the closest zoom, the eye stays the clearance over the ground (%.3f over)" % (eye.y - ground_y))
	else:
		print("NOTE tilted to the lowest, the eye stands %.3f over the first ground, clear of its column" % (eye.y - ground_y))
	finish()


func finish() -> void:
	view.detach()
	session.close()
	view.queue_free()
	quit(1 if failed else 0)
