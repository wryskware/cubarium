extends SceneTree
## RC-GODOT: the free camera through the real renderer, headless (no window: the pictures
## are the renderer's own frames). Draws a candidate of CONFIG, shows today's view, turns the
## free camera on and steers it through the renderer's API (orbit, tilt, zoom, the slicer,
## a pick), saving each picture and timing the frames at normal zoom and at the overview.
##
##   godot --headless --path game --resolution 1920x1080 --script res://tests/free_cam_shots.gd \
##     -- --out DIR [--config config/desktop/terrarium-wide.toml] [--seed 1] [--sync]
## --sync reads the free frames back synchronously (APP-FRAME's fallback) instead of through
## the asynchronous ring.

const View := preload("res://world/world_view.gd")
var failures := 0
var out := "/tmp/cubarium-free-cam"
var config := "config/desktop/terrarium-wide.toml"
var seed := "1"
var sync := false
var session
var view


func _initialize() -> void:
	Engine.max_fps = 60
	var args := OS.get_cmdline_user_args()
	sync = args.has("--sync")
	for k in ["--out", "--config", "--seed"]:
		var at := args.find(k)
		if at >= 0 and at + 1 < args.size():
			match k:
				"--out": out = args[at + 1]
				"--config": config = args[at + 1]
				"--seed": seed = args[at + 1]
	run.call_deferred()


func check(ok: bool, message: String) -> void:
	print(("PASS " if ok else "FAIL ") + message)
	if not ok:
		failures += 1


func until(condition: Callable, timeout_s := 120.0) -> bool:
	var end := Time.get_ticks_msec() + int(timeout_s * 1000.0)
	while not condition.call():
		if Time.get_ticks_msec() >= end:
			return false
		await process_frame
	return true


## Frames until the drawn camera has landed: no new frame for a few process frames.
func settle() -> void:
	var last: int = view.frames_shown
	var quiet := 0
	var end := Time.get_ticks_msec() + 20000
	while quiet < 8 and Time.get_ticks_msec() < end:
		await process_frame
		if view.frames_shown == last:
			quiet += 1
		else:
			quiet = 0
			last = view.frames_shown


func save(name: String) -> void:
	var image: Image = view.frame_image()
	if image == null:
		check(false, "%s: a picture to save" % name)
		return
	var path := out.path_join(name + ".png")
	image.save_png(path)
	print("SHOT %s %dx%d free=%s" % [path, image.get_width(), image.get_height(), view.frame_free])


## Mean GPU and presenter wall ms over `n` frames of a slow turn (each frame a new camera).
func timed(label: String, n := 90) -> void:
	var s0: Dictionary = view.renderer.stats()
	var up0: float = view.upload_ms
	var shown0: int = view.frames_shown
	for i in n:
		view.renderer.free_orbit(0.5, 0.0)
		await process_frame
	await settle()
	var s1: Dictionary = view.renderer.stats()
	var frames := int(s1["free_frames"]) - int(s0["free_frames"])
	var gpu := (float(s1["free_gpu_ms"]) - float(s0["free_gpu_ms"])) / maxf(frames, 1)
	var wall := (float(s1["free_wall_ms"]) - float(s0["free_wall_ms"])) / maxf(frames, 1)
	var latency := (float(s1.get("free_latency_ms", 0.0)) - float(s0.get("free_latency_ms", 0.0))) / maxf(frames, 1)
	var shown: int = view.frames_shown - shown0
	var upload: float = (view.upload_ms - up0) / maxf(shown, 1)
	print("TIMING %s %dx%d: %d frames, core+resolve GPU %.2f ms, presenter wall (submit, copy) %.2f ms, submit to handover %.2f ms, Godot upload %.2f ms over %d shown, a frame" % [label, view.raster_size.x, view.raster_size.y, frames, gpu, wall, latency, upload, shown])
	check(frames > n / 3, "%s: frames drawn while turning (%d)" % [label, frames])


func run() -> void:
	DirAccess.make_dir_recursive_absolute(out)
	root.size = Vector2i(1920, 1080)
	session = CubariumSession.new()
	var cfg := ProjectSettings.globalize_path("res://../" + config).simplify_path()
	var refused: String = session.generate_candidates({"config": cfg, "seed": seed}, 1)
	check(refused == "", "candidate accepted: %s" % refused)
	if refused != "":
		return finish()
	var ready := await until(func():
		var list: Array = session.candidates()
		return not list.is_empty() and list[0]["state"] in ["ready", "failed"], 240.0)
	check(ready and session.candidates()[0]["state"] == "ready", "candidate ready")
	if not ready or session.candidates()[0]["state"] != "ready":
		return finish()
	view = View.new()
	view.config_path = config
	view.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	root.add_child(view)
	view.show_view(session.candidate_ref(0))
	check(await until(func(): return view.frames_shown > 0 and view.lighting_ready, 180.0), "today's view drawn and lit")
	if view.frames_shown == 0:
		print("RENDERER ERROR ", view.problem())
		return finish()
	await settle()
	check(not view.frame_free, "today's view is the default")
	save("a-today")

	var shown: int = view.frames_shown
	view.set_free_camera(true)
	var asked := Time.get_ticks_msec()
	check(await until(func(): return view.frame_free and view.frames_shown > shown, 240.0), "the free camera's first frame")
	print("TIMING first free frame %d ms after V" % (Time.get_ticks_msec() - asked))
	if sync:
		view.renderer.free_set_sync(true)
	print("READBACK ", "sync (fallback)" if sync else "async ring")
	await settle()
	check(view.raster_size == Vector2i(view.size), "the free frame is the view's size (%s, view %s)" % [view.raster_size, view.size])
	var c0: Dictionary = view.renderer.free_camera()
	print("CAMERA start ", c0)
	check(is_equal_approx(float(c0.get("yaw", -1.0)), 0.0), "it starts turned as today's view")
	save("b-free-start")

	view.renderer.free_orbit(45.0, 15.0)
	await settle()
	var c1: Dictionary = view.renderer.free_camera()
	print("CAMERA orbit ", c1)
	check(absf(float(c1["yaw"]) - 45.0) < 0.01 and float(c1["pitch"]) > float(c0["pitch"]), "orbit turns and tilts")
	save("c-orbit-45-tilt-15")
	await timed("normal zoom")

	view.renderer.free_zoom(0.35)
	await settle()
	check(float(view.renderer.free_camera()["zoom"]) < float(c1["zoom"]), "zoom moves in")
	save("d-close")

	view.renderer.free_reset()
	await settle()
	view.renderer.free_orbit(-30.0, 25.0)
	view.renderer.free_zoom(4.0)
	await settle()
	save("e-overview")
	await timed("overview")

	view.renderer.free_reset()
	await settle()
	view.renderer.free_orbit(30.0, 10.0)
	var level: int = view.renderer.free_step_slice(-1)
	for i in 39:
		level = view.renderer.free_step_slice(-1)
	await settle()
	print("SLICE max visible level ", level)
	check(level >= 0, "Alt+wheel's slicer cuts levels")
	save("f-slice")

	# APP-FRAME's study choice: low and close, the eye kept a voxel above the terrain (lift),
	# then the same camera with the collision off.
	view.renderer.free_set_slice(-1)
	view.renderer.free_reset()
	await settle()
	view.renderer.free_orbit(90.0, -40.0)
	view.renderer.free_zoom(0.15)
	await settle()
	var lifted: Dictionary = view.renderer.free_camera()
	print("CAMERA low, collide lift 1 ", lifted)
	save("h-low-collide-lift-1")
	view.renderer.free_set_collide(-1.0)
	await settle()
	var unlifted: Dictionary = view.renderer.free_camera()
	print("CAMERA low, collide off ", unlifted)
	save("h-low-collide-off")
	check(float(lifted["pitch"]) >= float(unlifted["pitch"]), "the lift never tilts below the asked camera")
	view.renderer.free_set_collide(1.0)
	view.renderer.free_reset()
	await settle()

	view._mouse = view.size * 0.5
	check(await until(func(): return not view.renderer.free_pick().is_empty(), 10.0), "a pick under the cursor")
	print("PICK centre ", view.renderer.free_pick())
	check(view.renderer.free_pick().has("cell"), "the middle of the picture is a surface cell")

	view.set_free_camera(false)
	shown = view.frames_shown
	check(await until(func(): return not view.frame_free and view.frames_shown > shown, 30.0), "V again: today's view is back")
	await settle()
	save("g-today-again")
	check(view.renderer.error() == "", "no renderer error: %s" % view.renderer.error())
	finish()


func finish() -> void:
	if view != null:
		view.queue_free()
	if session != null:
		session.close()
	session = null
	print("RESULT ", "PASS" if failures == 0 else "FAIL %d" % failures)
	quit(1 if failures > 0 else 0)
