extends SceneTree
## Real app shell, private save copy supplied by the lab driver.
var main
var view
var windows: Array = []

func _initialize() -> void:
	Engine.max_fps = 60
	run.call_deferred()

func until_ready() -> bool:
	var deadline := Time.get_ticks_msec() + 240000
	while Time.get_ticks_msec() < deadline:
		await process_frame
		if main.has_world() and main.world_view.frames_shown > 0 and not main.session.status().get("loading", true):
			return true
	return false

func phase(label: String, seconds: float, orbit: bool) -> void:
	var begin := Time.get_ticks_usec()
	var wall_begin := Time.get_unix_time_from_system()
	var last := begin
	while float(Time.get_ticks_usec() - begin) / 1000000.0 < seconds:
		await process_frame
		var now := Time.get_ticks_usec()
		if orbit:
			view.renderer.free_orbit(float(now - last) / 1000000.0 * 12.0, 0.0)
		last = now
	windows.append({"name": label, "start_ms": begin / 1000.0, "end_ms": Time.get_ticks_usec() / 1000.0, "wall_start": wall_begin, "wall_end": Time.get_unix_time_from_system()})

func run() -> void:
	main = preload("res://main.tscn").instantiate()
	main.saves_root = OS.get_environment("RENDER_BENCH_SAVES")
	main.settings_path = main.saves_root + "/bench.cfg"
	main.autoload = false
	main.quit_hook = func(): pass
	root.add_child(main)
	await process_frame
	main.load_slot("World 5 (autosave)")
	if not await until_ready():
		push_error("render bench: saved world never drew")
		quit(2)
		return
	view = main.world_view
	main.session.set_speed(1.0)
	main.session.resume()
	view.set_free_camera(true)
	view.set_camera_locked(false)
	await phase("dry_still", 60.0, false)
	await phase("dry_orbit", 30.0, true)
	# A 2621.44 m3 pulse distributed by the real session console.
	main.session.command("r 2621.44")
	await phase("rain_orbit", 60.0, true)
	var f := FileAccess.open(OS.get_environment("RENDER_BENCH_WINDOWS"), FileAccess.WRITE)
	f.store_string(JSON.stringify({"rain_m3": 2621.44, "orbit_deg_s": 12.0, "windows": windows}))
	f.close()
	quit(0)
