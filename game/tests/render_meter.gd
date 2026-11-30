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

## The weather now, from the session's published environment snapshot.
func weather() -> Dictionary:
	var env = main.session.query("environment", null)
	if typeof(env) != TYPE_DICTIONARY or env.has("error"):
		return {"error": str(env)}
	var event = env.get("event")
	return {"tick": env.get("tick"), "rain": env.get("rain"), "rain_mm_per_h": env.get("rain_mm_per_h"),
		"event": event.get("mode") if typeof(event) == TYPE_DICTIONARY else null}

## Send a console line, then wait (bounded, outside any window) until the published
## snapshot is from a tick after it, so the window's starting weather includes it.
func command(line: String) -> void:
	var tick := int(main.session.status().get("tick", 0))
	main.session.command(line)
	var deadline := Time.get_ticks_msec() + 5000
	while Time.get_ticks_msec() < deadline:
		await process_frame
		var w := weather()
		if w.get("tick") != null and int(w["tick"]) > tick + 1:
			return

## STEP3-MEASURE: RENDER_BENCH_WINDOW_SCALE (a proof run's shorter windows; 1 by default).
func window_scale() -> float:
	var s := OS.get_environment("RENDER_BENCH_WINDOW_SCALE")
	return float(s) if s.is_valid_float() and float(s) > 0.0 else 1.0

func phase(label: String, seconds: float, orbit: bool, line: String = "") -> void:
	seconds *= window_scale()
	if line != "":
		await command(line)
	var weather_start := weather()
	var begin := Time.get_ticks_usec()
	var wall_begin := Time.get_unix_time_from_system()
	var last := begin
	while float(Time.get_ticks_usec() - begin) / 1000000.0 < seconds:
		await process_frame
		var now := Time.get_ticks_usec()
		if orbit:
			view.renderer.free_orbit(float(now - last) / 1000000.0 * 12.0, 0.0)
		last = now
	windows.append({"name": label, "start_ms": begin / 1000.0, "end_ms": Time.get_ticks_usec() / 1000.0, "wall_start": wall_begin, "wall_end": Time.get_unix_time_from_system(),
		"command": line, "weather_start": weather_start, "weather_end": weather()})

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
	# World 5 was saved mid-downpour: end the event, so the dry windows are dry unless
	# cloud rain or a natural event starts (each window records what fell).
	await phase("dry_still", 60.0, false, "weather clear")
	await phase("dry_orbit", 30.0, true)
	# A real storm, by the weather rules.
	await phase("rain_orbit", 60.0, true, "weather downpour")
	# The old stress window: one 2621.44 m3 pulse over every sky cell (~10 cm of standing
	# water everywhere). Last, because it drowns stands and the run cannot undo it.
	await phase("flood_orbit", 60.0, true, "r 2621.44")
	var f := FileAccess.open(OS.get_environment("RENDER_BENCH_WINDOWS"), FileAccess.WRITE)
	f.store_string(JSON.stringify({"flood_m3": 2621.44, "orbit_deg_s": 12.0, "windows": windows}))
	f.close()
	quit(0)
