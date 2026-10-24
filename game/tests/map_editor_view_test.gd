extends SceneTree
## Map framing and warm-up presentation, without a GPU or generated terrain.

const View := preload("res://world/world_view.gd")
var failures := 0

class SessionStub extends RefCounted:
	func status() -> Dictionary:
		return {"generation": 7}

class RendererStub extends RefCounted:
	var camera := {"focus": Vector3.ZERO, "yaw": 0.0, "pitch": 10.0, "zoom": 80.0}
	var moves := 0
	func detach() -> void: pass
	func set_camera(_zoom, _center, _screen) -> void: pass
	func set_free(_on) -> void: pass
	func free_set_size(_size) -> void: pass
	func free_follow(_id) -> void: pass
	func free_reset() -> void: pass
	func free_camera() -> Dictionary: return camera.duplicate()
	func free_set_focus(p: Vector3) -> void:
		camera["focus"] = p
		moves += 1
	func free_orbit(yaw: float, pitch: float) -> void:
		camera["yaw"] += yaw
		camera["pitch"] += pitch
	func free_zoom(factor: float) -> void:
		camera["zoom"] *= factor

func _initialize() -> void:
	run.call_deferred()

func check(ok: bool, message: String) -> void:
	print(("PASS " if ok else "FAIL ") + message)
	if not ok: failures += 1

func run() -> void:
	var view := View.new()
	root.add_child(view)
	view.set_process(false)
	var renderer := RendererStub.new()
	view.renderer = renderer
	view.session = SessionStub.new()
	view.set_free_camera(true)
	check(view.material == null, "free camera warm-up bypasses the strip's bar shader")
	for viewport in [Vector2(1920, 1080), Vector2(800, 1200), Vector2(997, 613)]:
		view.size = viewport
		view.raster_size = Vector2i(590, 540)
		var source: Rect2 = view._cover_source_rect()
		check(Rect2(Vector2.ZERO, Vector2(view.raster_size)).encloses(source)
			and is_equal_approx(source.size.aspect(), viewport.aspect()),
			"warm-up image covers %s without bars or stretching" % viewport)
	var info := {"width": 512, "height": 128, "depth": 512}
	view.frame_map(info)
	view.frame_generation = 6
	view.frame_free = true
	view._apply_map_overview()
	check(renderer.moves == 0 and not view.map_framing_ready(), "old free frame cannot consume the new map framing")
	view.frame_generation = 7
	view.frame_free = false
	view._apply_map_overview()
	check(renderer.moves == 0, "strip fallback cannot consume the new map framing")
	view.frame_free = true
	view._apply_map_overview()
	var c := renderer.camera
	var focus: Vector3 = c["focus"]
	var eye_y: float = focus.y + float(c["zoom"]) * sin(deg_to_rad(float(c["pitch"])))
	check(focus.x == info["width"] * 0.5 and focus.z == info["depth"] * 0.5
		and eye_y > info["height"] and float(c["pitch"]) > 0.0 and float(c["pitch"]) < 90.0
		and float(c["yaw"]) > 0.0 and float(c["yaw"]) < 90.0,
		"installed map camera looks down at the middle from above all terrain, at three quarters")
	check(not view.map_framing_ready(), "framing waits for a subsequent rendered frame")
	view.frames_shown += 1
	check(view.map_framing_ready(), "framed free map becomes ready for capture")
	view._apply_map_overview()
	check(renderer.moves == 1, "later frames preserve the user's camera controls")
	for map in [{"width": 256, "height": 128, "depth": 48, "topology": "ring"},
			{"width": 64, "height": 128, "depth": 64, "topology": "torus"}]:
		view.frame_map(map)
		view._apply_map_overview()
		c = renderer.camera
		focus = c["focus"]
		eye_y = focus.y + float(c["zoom"]) * sin(deg_to_rad(float(c["pitch"])))
		check(eye_y > map["height"] and focus.x == map["width"] * 0.5 and focus.z == map["depth"] * 0.5,
			"tall %s map still starts above terrain and over its middle" % map["topology"])
		if map["topology"] == "torus":
			check(float(c["zoom"]) <= minf(map["width"], map["depth"]) * 0.5,
				"torus overview stays within half its shortest lap")
	view.renderer = null
	view.queue_free()
	print("MAP EDITOR VIEW %s (%d failures)" % ["OK" if failures == 0 else "FAILED", failures])
	quit(0 if failures == 0 else 1)
