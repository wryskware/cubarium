extends SceneTree
## ZOOM-LATCH (Wrysk 2026-12-05: the zoom "takes the new raycast point (or object) as the
## reference anchor and gets all glitchy and unusable"): a wheel gesture keeps the anchor its
## first notch picked. Headless, against a stub renderer whose wheel pick returns whatever the
## ray hits *now* (`under`), which the test changes between notches as a zoom would.
##   scripts/hidden.sh godot --headless --path game --script res://tests/zoom_latch_test.gd

const View := preload("res://world/world_view.gd")
var failures := 0


class RendererStub:
	extends RefCounted
	## What the ray from the picture's aim point would hit if it were cast now.
	var under := ""
	## The anchor the camera zooms about: set by a picking notch, kept by a held one.
	var anchor := ""
	var picks := 0
	var held := 0
	var plain := 0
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
	func set_free(_on: bool) -> void:
		pass
	func free_set_size(_s: Vector2i) -> void:
		pass
	func free_zoom(_f: float) -> void:
		plain += 1
	func free_wheel_zoom(_f: float) -> void:
		picks += 1
		anchor = under
	func free_wheel_zoom_held(_f: float) -> void:
		held += 1
	func free_step_slice(_n: int) -> int:
		return -1
	func free_orbit(_dyaw: float, _dpitch: float) -> void:
		pass
	func free_orbit_begin(_at: Vector2) -> void:
		pass
	func free_orbit_drag(_dyaw: float, _dpitch: float) -> void:
		pass
	func free_orbit_end() -> void:
		pass
	func free_pan_pixels(_d: Vector2) -> void:
		pass
	func free_pan_begin(_at: Vector2) -> void:
		pass
	func free_pan_to(_at: Vector2) -> void:
		pass
	func free_pan_end() -> void:
		pass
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


func check(ok: bool, message: String) -> void:
	print(("PASS " if ok else "FAIL ") + message)
	if not ok:
		failures += 1


func _initialize() -> void:
	run.call_deferred()


func notch(view: Control, at: Vector2, up := true) -> void:
	var e := InputEventMouseButton.new()
	e.button_index = MOUSE_BUTTON_WHEEL_UP if up else MOUSE_BUTTON_WHEEL_DOWN
	e.pressed = true
	e.factor = 1.0
	e.position = at
	view._gui_input(e)


func button(view: Control, b: MouseButton, pressed: bool, at: Vector2) -> void:
	var e := InputEventMouseButton.new()
	e.button_index = b
	e.pressed = pressed
	e.position = at
	view._gui_input(e)


func run() -> void:
	root.size = Vector2i(800, 600)
	var view: Control = View.new()
	view.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	root.add_child(view)
	await process_frame
	var r := RendererStub.new()
	view.renderer = r
	view.raster_size = Vector2i(800, 600)
	view._mouse = Vector2(-1, -1)
	view.set_free_camera(true)
	var at := Vector2(400, 300)
	# A notch's gap well inside one spin: a quarter of the quiet time.
	var gap: float = View.ZOOM_ANCHOR_QUIET_S * 0.25

	# --- one gesture, the pointer still: one anchor however the ray's hit changes ---
	r.under = "rock"
	notch(view, at)
	check(r.picks == 1 and r.anchor == "rock", "the first notch picks the anchor under the ray (%d, %s)" % [r.picks, r.anchor])
	check(view.wheel_gesture_held(), "and starts a gesture")
	for hit in ["plant", "animal", "far ground"]:
		# The zoom moved the world under the cursor: a fresh cast would hit something else now.
		r.under = hit
		view._process(gap)
		notch(view, at)
	check(r.picks == 1 and r.held == 3, "three more notches hold it: picks %d, held %d" % [r.picks, r.held])
	check(r.anchor == "rock", "the anchor is still the first one (%s)" % r.anchor)
	# Zooming out in the same gesture holds it too.
	view._process(gap)
	notch(view, at, false)
	check(r.picks == 1 and r.held == 4 and r.anchor == "rock", "a notch the other way holds it (%d, %d, %s)" % [r.picks, r.held, r.anchor])
	# A hand's jitter, inside the move limit (measured from where the gesture began).
	var jitter := Vector2(View.ZOOM_ANCHOR_MOVE_PX * 0.6, View.ZOOM_ANCHOR_MOVE_PX * 0.6)
	view._process(gap)
	notch(view, at + jitter)
	check(r.picks == 1 and r.held == 5, "a pointer within %.0f px holds it (%d, %d)" % [View.ZOOM_ANCHOR_MOVE_PX, r.picks, r.held])

	# --- the pointer really moved: a new anchor ---
	r.under = "log"
	var moved := at + Vector2(View.ZOOM_ANCHOR_MOVE_PX * 2.0, 0)
	view._process(gap)
	notch(view, moved)
	check(r.picks == 2 and r.anchor == "log", "a pointer moved %.0f px picks again (%d, %s)" % [View.ZOOM_ANCHOR_MOVE_PX * 2.0, r.picks, r.anchor])
	r.under = "plant"
	view._process(gap)
	notch(view, moved)
	check(r.picks == 2 and r.anchor == "log", "and holds the new one from there (%d, %s)" % [r.picks, r.anchor])

	# --- the wheel went quiet: a new anchor ---
	view._process(View.ZOOM_ANCHOR_QUIET_S * 0.6)
	view._process(View.ZOOM_ANCHOR_QUIET_S * 0.6)
	check(not view.wheel_gesture_held(), "the gesture ends once the wheel has been quiet %.2f s" % View.ZOOM_ANCHOR_QUIET_S)
	r.under = "stone"
	notch(view, moved)
	check(r.picks == 3 and r.anchor == "stone", "the next notch picks again (%d, %s)" % [r.picks, r.anchor])
	# Frames shorter than the quiet time between notches do not end it.
	for i in 4:
		view._process(View.ZOOM_ANCHOR_QUIET_S * 0.9)
		r.under = "moss %d" % i
		notch(view, moved)
	check(r.picks == 3 and r.anchor == "stone", "notches each under the quiet time keep it (%d, %s)" % [r.picks, r.anchor])

	# --- another gesture in between: a new anchor ---
	button(view, MOUSE_BUTTON_RIGHT, true, moved)
	button(view, MOUSE_BUTTON_RIGHT, false, moved)
	check(not view.wheel_gesture_held(), "an orbit press ends the wheel gesture")
	r.under = "crown"
	notch(view, moved)
	check(r.picks == 4 and r.anchor == "crown", "the notch after it picks again (%d, %s)" % [r.picks, r.anchor])
	button(view, MOUSE_BUTTON_LEFT, true, moved)
	button(view, MOUSE_BUTTON_LEFT, false, moved)
	r.under = "water"
	notch(view, moved)
	check(r.picks == 5 and r.anchor == "water", "so does the notch after a pan press (%d, %s)" % [r.picks, r.anchor])
	check(r.plain == 0, "every notch went to the wheel zoom, none to the plain one (%d)" % r.plain)

	print("RESULT ", "PASS" if failures == 0 else "FAIL %d" % failures)
	view.renderer = null
	view.queue_free()
	quit(1 if failures > 0 else 0)
