extends SceneTree
## APP-VERIFY: the real app (main.tscn) on a private copy of a saved world, one settle and one
## measured window, for setting beside the headless probe (crates/cubarium/examples/hosted_pace.rs).
## Run by scripts/render-bench/app_verify.py, which stages the save, the private settings and the
## frame log (CUBARIUM_FRAME_LOG); measurement only, nothing here changes what the app draws.
##
## The Godot loop is a 60 Hz loop (Engine.max_fps = 60, vsync off: the hidden Xvfb display has no
## refresh to wait on) and, when APP_VERIFY_WINDOW is smaller than APP_VERIFY_PICTURE, the root
## viewport is the full picture size (content scale "viewport") shown in a smaller window, so
## Godot lays out, composites and draws the world at the full size but hands Xvfb a small
## swapchain to copy. Environment:
##   APP_VERIFY_SAVES, APP_VERIFY_SLOT, APP_VERIFY_SETTINGS  the private saves root, slot, settings
##   APP_VERIFY_PICTURE  WxH of the viewport (the world's picture at render scale 100)
##   APP_VERIFY_SETTLE, APP_VERIFY_SECONDS  seconds of settle after the first picture, and of window
##   APP_VERIFY_ORBIT_DPS  the camera's turn (degrees a second, settle and window alike)
##   APP_VERIFY_RESULT  where the window's JSON goes
var main
var view

func _env_f(key: String, fallback: float) -> float:
	var s := OS.get_environment(key)
	return float(s) if s.is_valid_float() else fallback

func _picture() -> Vector2i:
	var parts := OS.get_environment("APP_VERIFY_PICTURE").split("x")
	if parts.size() == 2 and parts[0].is_valid_int() and parts[1].is_valid_int():
		return Vector2i(int(parts[0]), int(parts[1]))
	return Vector2i.ZERO

func _initialize() -> void:
	Engine.max_fps = 60
	DisplayServer.window_set_vsync_mode(DisplayServer.VSYNC_DISABLED)
	var picture := _picture()
	if picture != Vector2i.ZERO and picture != root.size:
		root.content_scale_size = picture
		root.content_scale_mode = Window.CONTENT_SCALE_MODE_VIEWPORT
		root.content_scale_aspect = Window.CONTENT_SCALE_ASPECT_KEEP
	run.call_deferred()

func until_ready() -> bool:
	var deadline := Time.get_ticks_msec() + 240000
	while Time.get_ticks_msec() < deadline:
		await process_frame
		if main.has_world() and main.world_view.frames_shown > 0 and not main.session.status().get("loading", true):
			return true
	return false

## The view's state at one edge of the window.
func mark() -> Dictionary:
	var status: Dictionary = main.session.status()
	return {"t_ms": Time.get_ticks_msec(), "wall_s": Time.get_unix_time_from_system(),
		"frames_shown": view.frames_shown, "godot_frames": Engine.get_process_frames(),
		"frames_drawn": Engine.get_frames_drawn(), "tick": int(status.get("tick", 0)),
		# The renderer's cumulative counts (card time, passes, the presenter's laps): two reads a
		# run, so the figures need no frame log.
		"stats": view.renderer.stats()}

func orbit(seconds: float, dps: float) -> void:
	var begin := Time.get_ticks_usec()
	var last := begin
	while float(Time.get_ticks_usec() - begin) / 1000000.0 < seconds:
		await process_frame
		var now := Time.get_ticks_usec()
		if dps != 0.0:
			view.renderer.free_orbit(float(now - last) / 1000000.0 * dps, 0.0)
		last = now

func fail(why: String) -> void:
	push_error("app verify: " + why)
	var f := FileAccess.open(OS.get_environment("APP_VERIFY_RESULT"), FileAccess.WRITE)
	if f != null:
		f.store_string(JSON.stringify({"error": why}))
		f.close()
	quit(2)

func run() -> void:
	main = preload("res://main.tscn").instantiate()
	main.saves_root = OS.get_environment("APP_VERIFY_SAVES")
	main.settings_path = OS.get_environment("APP_VERIFY_SETTINGS")
	main.autoload = false
	main.quit_hook = func(): pass
	root.add_child(main)
	await process_frame
	var loaded := Time.get_ticks_msec()
	main.load_slot(OS.get_environment("APP_VERIFY_SLOT"))
	if not await until_ready():
		fail("the saved world never drew")
		return
	view = main.world_view
	var first_picture_s := (Time.get_ticks_msec() - loaded) / 1000.0
	main.session.set_speed(1.0)
	main.session.resume()
	view.set_free_camera(true)
	view.set_camera_locked(false)
	var dps := _env_f("APP_VERIFY_ORBIT_DPS", 12.0)
	await orbit(_env_f("APP_VERIFY_SETTLE", 30.0), dps)
	var start := mark()
	await orbit(_env_f("APP_VERIFY_SECONDS", 30.0), dps)
	var end := mark()
	var result := {"start": start, "end": end, "first_picture_s": first_picture_s, "orbit_deg_s": dps,
		"settle_s": _env_f("APP_VERIFY_SETTLE", 30.0),
		"window": [DisplayServer.window_get_size().x, DisplayServer.window_get_size().y],
		"viewport": [int(root.get_visible_rect().size.x), int(root.get_visible_rect().size.y)],
		"view_size": [int(view.size.x), int(view.size.y)], "raster": [view.raster_size.x, view.raster_size.y],
		"content_scale": root.content_scale_mode, "max_fps": Engine.max_fps,
		"vsync": DisplayServer.window_get_vsync_mode(),
		"antialiasing": view.antialiasing(), "render_scale": view.render_scale(),
		"sun_shadows": view.sun_shadows(), "vine_fine": view.vine_fine(),
		"frame_path": view.frame_path, "handoff_state": view.handoff_state,
		"speed": main.session.status().get("speed")}
	var f := FileAccess.open(OS.get_environment("APP_VERIFY_RESULT"), FileAccess.WRITE)
	f.store_string(JSON.stringify(result))
	f.close()
	quit(0)
