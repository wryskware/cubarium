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
	var after: Array[String] = r.calls.slice(reset_at + 1) if reset_at >= 0 else []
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
	print("camera_wheel_home_indep_test: %s" % ("PASS" if failures == 0 else "%d FAILED" % failures))
	quit(1 if failures > 0 else 0)
