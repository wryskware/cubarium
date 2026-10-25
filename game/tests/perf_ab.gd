extends SceneTree
## **APP-PERF-AB: what the app's frames cost on a founded world**, phase by phase, so two
## builds can be set side by side. A timing, never a check. The app shell (main.tscn) founds
## the default New world (16:9, terrarium, first climate) from a fixed seed, lets it settle,
## then plays a fixed camera script in the fixed view and, where the build has one, the free
## camera. Never a window on the screen; keep user:// and the caches the run's own:
##
##   XDG_DATA_HOME=D/data XDG_CACHE_HOME=D/cache CUBARIUM_PIPELINE_CACHE=D/pipelines \
##   __GL_SHADER_DISK_CACHE_PATH=D/nvidia scripts/hidden.sh scripts/run-game.sh \
##       --resolution 1920x1080 --script res://tests/perf_ab.gd -- --saves D/saves --out D/perf.json \
##       [--seed 5] [--size widescreen] [--settle-s 36] [--settle-speed 5] [--phase-s 15] \
##       [--particles off|low|medium|high]
##
## Each phase prints one `PERF {json}` line and all of them land in `--out`: Godot's frame
## deltas (CPU frame ms: mean, p50, p95, p99, max; frames over 20 ms), `process_ms` (Godot's
## own process time), the renderer's frames and their rate, and per frame the renderer's
## stats (`gpu_ms`, `record_ms`, `copy_ms`) and per sample each `pass_*_ms` the build exports
## (APP-PERF-AB's per-pass sums: `fixed_*` over `pass_fixed_n`, `free_*` over `pass_free_n`).
## APP-PERF-4K adds, per phase: `raster` (the picture's size in pixels), `godot` (per Godot
## frame: the root viewport's measured render time on the GPU and the CPU, the frame setup
## CPU ms, and the world view's own `_process` ms), `bridge_ms_per_frame` (the world view's
## Image + ImageTexture.update per frame it took), and the free camera far and close.
## FRAME-HANDOFF adds `info.frame_path`, `info.handoff_state`/`handoff_probe`, per phase
## `handoff` (frames that came through the GPU handoff, and the verify mode's comparisons:
## the same bytes or not) and `info.handoff_end` (the same at the end, with the probe of both
## devices). `CUBARIUM_FRAME_HANDOFF=cpu|gpu|verify` picks the path (gpu is the default).

const MainScene := preload("res://main.tscn")

var main
var view
var saves_dir := ""
var out_path := ""
var size := "widescreen"
var seed := "5"
var settle_s := 36.0
var settle_speed := 5.0
var phase_s := 15.0
var particles := ""
var fixed_only := false
var reuse_image := true
var layer_b_frequency := false
var rows: Array = []
var info := {}


func _initialize() -> void:
	var args := OS.get_cmdline_user_args()
	for i in args.size():
		match args[i]:
			"--saves": saves_dir = args[i + 1]
			"--out": out_path = args[i + 1]
			"--size": size = args[i + 1]
			"--seed": seed = args[i + 1]
			"--settle-s": settle_s = float(args[i + 1])
			"--settle-speed": settle_speed = float(args[i + 1])
			"--phase-s": phase_s = float(args[i + 1])
			"--particles": particles = args[i + 1]
			"--fixed-only": fixed_only = true
			"--reuse-image": reuse_image = args[i + 1] != "0"
			"--layer-b-frequency": layer_b_frequency = true
	if saves_dir == "" or out_path == "":
		push_error("perf_ab: --saves DIR and --out FILE are required")
		quit(2)
		return
	Engine.max_fps = 60
	RenderingServer.viewport_set_measure_render_time(root.get_viewport_rid(), true)
	run()


func say(text: String) -> void:
	print("PERF-LOG %d ms %s" % [Time.get_ticks_msec(), text])


func run() -> void:
	preload("res://ui/saves.gd").remove_tree(saves_dir)
	main = MainScene.instantiate()
	main.saves_root = saves_dir
	main.settings_path = saves_dir + ".cfg"
	main.autoload = false
	main.quit_hook = func(): pass
	root.add_child(main)
	await process_frame
	main._on_menu("new")
	await process_frame
	main.picker.select(size)
	main.picker._seed.text = seed
	var refused: String = main.picker.generate()
	if refused != "":
		say("refused: " + refused)
		finish(3)
		return
	var t0 := Time.get_ticks_msec()
	if not await until(func(): return main.picker._pickable(0), 400.0):
		say("candidate 0 never pickable")
		finish(4)
		return
	info["candidate_ms"] = Time.get_ticks_msec() - t0
	main.picker._pick(0)
	if not await until(func(): return main.has_world(), 300.0):
		say("not founded in time")
		finish(5)
		return
	info["founded_ms"] = Time.get_ticks_msec() - t0
	view = main.world_view
	view.reuse_image = reuse_image
	info["reuse_image"] = reuse_image
	if not await until(func(): return view.frames_shown > 0, 120.0):
		say("no live frame")
		finish(6)
		return
	info["first_live_ms"] = Time.get_ticks_msec() - t0
	if particles != "" and view.has_method("set_particle_level"):
		view.set_particle_level(particles)
	info["particles_asked"] = particles
	if view.has_method("particle_level"):
		info["particles"] = str(view.particle_level())
	say("founded; settling %.0f s at speed %.1f" % [settle_s, settle_speed])
	main.session.set_speed(settle_speed)
	await wait_s(settle_s)
	main.session.set_speed(1.0)
	await until(func(): return not bool(stats().get("unlit", false)), 60.0)
	await wait_s(3.0)
	info["view_size"] = [view.size.x, view.size.y]
	info["frame_path"] = str(view.get("frame_path")) if view.get("frame_path") != null else "cpu"
	if view.get("handoff_state") != null:
		info["handoff_state"] = str(view.handoff_state)
		info["handoff_probe"] = view.renderer.handoff_probe() if view.renderer.has_method("handoff_probe") else {}
	if layer_b_frequency:
		view.set_free_camera(true)
		if not await until(func(): return bool(view.get("frame_free")), 30.0):
			finish(7)
			return
		# Life's opt-in CPU counter discards its first 3 s and samples 60 s.
		await phase("layer_b_settled_free", 66.0, func(_i): pass)
		finish(0)
		return

	# The fixed view: the whole world fitted, then 4x zoomed, still and panning round the ring.
	await phase("fixed_fit_still", phase_s, func(_i): pass)
	await phase("fixed_fit_pan", phase_s, func(i): if i % 30 == 0: view.pan_by(Vector2(0.1, 0.0)))
	view.zoom_at(4.0, view.size * 0.5)
	await wait_s(1.0)
	await phase("fixed_zoom4_still", phase_s, func(_i): pass)
	await phase("fixed_zoom4_pan", phase_s, func(i): if i % 30 == 0: view.pan_by(Vector2(0.1, 0.0)))
	view.zoom_at(2.0, view.size * 0.5)
	await wait_s(1.0)
	Engine.max_fps = 0
	await phase("fixed_zoom2_uncapped", phase_s * 0.67, func(_i): pass)
	Engine.max_fps = 60
	view.zoom_at(1.0, view.size * 0.5)
	await wait_s(1.0)

	# The free camera (the colony view's renderer), where this build has one.
	if not fixed_only and view.has_method("set_free_camera"):
		view.set_free_camera(true)
		if await until(func(): return bool(view.get("frame_free")), 60.0):
			await wait_s(3.0)
			await phase("free_still", phase_s, func(_i): pass)
			await phase("free_orbit", phase_s, func(_i): view.renderer.free_orbit(0.75, 0.0))
			await phase("free_pan", phase_s, func(_i): view.renderer.free_pan_views(0.01, 0.0))
			view.renderer.free_zoom(0.5)
			await wait_s(1.0)
			await phase("free_zoomed_still", phase_s, func(_i): pass)
			Engine.max_fps = 0
			await phase("free_uncapped", phase_s * 0.67, func(_i): pass)
			Engine.max_fps = 60
			# Far and close (the fixed view's far and close are its fit and its 4x, its limits).
			# FREE-WATER / PERF-MEASURE: `free_reset` drops the rig and the next free frame makes
			# it anew; `free_zoom` acts on a rig only, so wait until `stats().free_frames` moves
			# after the reset and assert the zoom took effect before timing the phase.
			if not await reset_then_zoom(3.0, "free_far"):
				return
			await phase("free_far_still", phase_s, func(_i): pass)
			if not await reset_then_zoom(0.25, "free_close"):
				return
			await phase("free_close_still", phase_s, func(_i): pass)
		else:
			say("free camera never drew")
	elif not fixed_only:
		info["free_camera"] = "absent"
	finish(0)


func stats() -> Dictionary:
	return view.renderer.stats() if view != null and view.renderer != null else {}


## Frame times and renderer stats over `seconds` while `step(frame_index)` drives the camera.
func phase(name: String, seconds: float, step: Callable) -> void:
	var s0 := stats()
	var take0: float = float(view.get("take_ms")) if view.get("take_ms") != null else 0.0
	var up0: float = view.upload_ms
	var ho0 := handoff_counts()
	var shown0: int = view.frames_shown
	var vp := root.get_viewport_rid()
	var g := {"render_gpu_ms": 0.0, "render_cpu_ms": 0.0, "setup_cpu_ms": 0.0, "view_process_ms": 0.0}
	var deltas: Array[float] = []
	var process: Array[float] = []
	var start := Time.get_ticks_usec()
	var last := start
	var i := 0
	while Time.get_ticks_usec() - start < int(seconds * 1e6):
		step.call(i)
		i += 1
		await process_frame
		var now := Time.get_ticks_usec()
		deltas.append((now - last) / 1000.0)
		process.append(Performance.get_monitor(Performance.TIME_PROCESS) * 1000.0)
		g["render_gpu_ms"] += RenderingServer.viewport_get_measured_render_time_gpu(vp)
		g["render_cpu_ms"] += RenderingServer.viewport_get_measured_render_time_cpu(vp)
		g["setup_cpu_ms"] += RenderingServer.get_frame_setup_time_cpu()
		g["view_process_ms"] += float(view.get("_process_ms"))
		last = now
	var wall := (Time.get_ticks_usec() - start) / 1e6
	var s1 := stats()
	var row := {"phase": name, "wall_s": wall, "godot_frames": deltas.size(), "fps": deltas.size() / wall}
	var sorted := deltas.duplicate()
	sorted.sort()
	var total := 0.0
	var over := 0
	for d in deltas:
		total += d
		if d > 20.0:
			over += 1
	var pick := func(q: float): return sorted[mini(int(sorted.size() * q), sorted.size() - 1)]
	row["frame_ms"] = {"mean": total / deltas.size(), "p50": pick.call(0.5), "p95": pick.call(0.95),
		"p99": pick.call(0.99), "max": sorted[-1], "over_20": over}
	var ptotal := 0.0
	for p in process:
		ptotal += p
	row["process_ms"] = ptotal / process.size()
	for k in g.keys():
		g[k] = g[k] / maxf(float(deltas.size()), 1.0)
	row["godot"] = g
	var shown: int = view.frames_shown - shown0
	var take1: float = float(view.get("take_ms")) if view.get("take_ms") != null else 0.0
	row["godot_frames_taken"] = shown
	row["take_ms_per_frame"] = (take1 - take0) / maxf(float(shown), 1.0)
	row["bridge_ms_per_frame"] = (float(view.upload_ms) - up0) / maxf(float(shown), 1.0)
	row["bridge_total_ms_per_frame"] = row["take_ms_per_frame"] + row["bridge_ms_per_frame"]
	row["raster"] = [view.raster_size.x, view.raster_size.y]
	# FRAME-HANDOFF: frames that came through the GPU handoff, and the verify mode's
	# comparisons of each with its own read-back (the same bytes, or not).
	var ho1 := handoff_counts()
	row["handoff"] = {"frames": ho1[0] - ho0[0], "same": ho1[1] - ho0[1], "differ": ho1[2] - ho0[2],
		"state": str(view.get("handoff_state"))}
	# FREE-WATER: the free camera's zoom (voxels: the eye's distance) at the phase's end.
	if view.renderer != null and view.renderer.free_on():
		var cam_now: Dictionary = view.renderer.free_camera()
		row["free_zoom"] = float(cam_now.get("zoom", -1.0))
		row["free_drawn_zoom"] = float(cam_now.get("drawn_zoom", row["free_zoom"]))
	var d := func(k: String) -> float: return float(s1.get(k, 0.0)) - float(s0.get(k, 0.0))
	var frames: float = d.call("frames")
	row["renderer_frames"] = frames
	row["renderer_fps"] = frames / wall
	var per := {}
	for k in ["gpu_ms", "record_ms", "copy_ms", "free_gpu_ms", "free_wall_ms", "free_latency_ms"]:
		if s1.has(k):
			per[k] = d.call(k) / maxf(frames, 1.0)
	row["per_frame"] = per
	var nf: float = d.call("pass_fixed_n")
	var nfree: float = d.call("pass_free_n")
	row["pass_fixed_n"] = nf
	row["pass_free_n"] = nfree
	var passes := {}
	for k in s1.keys():
		var key := str(k)
		if key.begins_with("pass_") and key.ends_with("_ms"):
			var n := nf if key.begins_with("pass_fixed_") else nfree
			if n > 0.0:
				passes[key.trim_prefix("pass_").trim_suffix("_ms")] = d.call(key) / n
	row["passes"] = passes
	if nfree > 0.0:
		row["free_water_listed"] = d.call("free_water_listed") / nfree
		row["free_water_tiles"] = d.call("free_water_tiles") / nfree
		row["core_water_raster_ms"] = float(passes.get("free_water_build", 0.0)) + float(passes.get("free_water_raster", 0.0))
		row["core_water_extra_ms"] = float(passes.get("free_water_extra", 0.0))
	if s1.has("walk_steps_mean") and (view.renderer == null or not view.renderer.free_on()):
		row["walk_steps_mean"] = float(s1["walk_steps_mean"])
		row["walk_steps_p50"] = int(s1["walk_steps_p50"])
		row["walk_steps_p95"] = int(s1["walk_steps_p95"])
		row["walk_steps_p99"] = int(s1["walk_steps_p99"])
		row["walk_empty_prefix_mean"] = float(s1["walk_empty_prefix_mean"])
		row["walk_unskipped_steps_mean"] = float(s1["walk_unskipped_steps_mean"])
		row["walk_unskipped_steps_p99"] = int(s1["walk_unskipped_steps_p99"])
	row["packs"] = d.call("packs")
	row["pack_ms_per_pack"] = d.call("pack_ms") / maxf(d.call("packs"), 1.0)
	row["uploads"] = d.call("uploads")
	row["upload_bytes"] = d.call("upload_bytes")
	if s1.has("bridge_resizes"):
		row["bridge_resizes"] = int(d.call("bridge_resizes"))
		row["bridge_in_place"] = int(d.call("bridge_in_place"))
	print("PERF " + JSON.stringify(row))
	rows.append(row)


## The free camera framed afresh (`free_reset`), then zoomed by `factor` once `stats().free_frames`
## has advanced and its rig is back; asserts that the camera distance changed in the direction of
## `factor`. The zoom before and after (voxels) lands in `info[key + "_zoom"]`.
func reset_then_zoom(factor: float, key: String) -> bool:
	var f0 := int(stats().get("free_frames", 0))
	view.renderer.free_reset()
	var back: bool = await until(func():
		return int(stats().get("free_frames", 0)) > f0 and not view.renderer.free_camera().is_empty(), 10.0)
	var z0: float = float(view.renderer.free_camera().get("zoom", -1.0)) if back else -1.0
	view.renderer.free_zoom(factor)
	await wait_s(2.0)
	var f1 := int(stats().get("free_frames", 0))
	await until(func(): return int(stats().get("free_frames", 0)) > f1, 5.0)
	var cam1: Dictionary = view.renderer.free_camera()
	var z1: float = float(cam1.get("zoom", -1.0))
	var dz1: float = float(cam1.get("drawn_zoom", z1))
	info[key + "_zoom"] = [z0, z1, dz1]
	var changed := back and z0 > 0.0 and (
		(factor > 1.0 and z1 > z0 * 1.05 and dz1 > z0 * 1.05)
		or (factor < 1.0 and z1 > 0.0 and z1 < z0 * 0.95 and dz1 > 0.0 and dz1 < z0 * 0.95)
	)
	assert(changed, "%s: free_zoom(%.2f) did not change camera distance (z0=%.3f, z1=%.3f, drawn=%.3f)" % [key, factor, z0, z1, dz1])
	if not changed:
		say("%s: free_zoom(%.2f) did not take effect (z0=%.3f, z1=%.3f, drawn=%.3f)" % [key, factor, z0, z1, dz1])
		finish(7)
		return false
	return true


func wait_s(seconds: float) -> void:
	var end := Time.get_ticks_msec() + int(seconds * 1000.0)
	while Time.get_ticks_msec() < end:
		await process_frame


func until(cond: Callable, timeout_s: float) -> bool:
	var deadline := Time.get_ticks_msec() + int(timeout_s * 1000.0)
	while not cond.call():
		if Time.get_ticks_msec() > deadline:
			return false
		await process_frame
	return true


func handoff_counts() -> Array:
	if view == null or view.get("handoff_frames") == null:
		return [0, 0, 0]
	return [int(view.handoff_frames), int(view.verify_same), int(view.verify_differ)]


func finish(code: int) -> void:
	info["exit"] = code
	if view != null and view.get("handoff_state") != null:
		info["handoff_end"] = {"state": str(view.handoff_state), "frames": int(view.handoff_frames),
			"same": int(view.verify_same), "differ": int(view.verify_differ),
			"first_differ": view.verify_first_differ, "stats": {}}
		if view.renderer != null and view.renderer.has_method("handoff_probe"):
			info["handoff_end"]["probe"] = view.renderer.handoff_probe()
		var st := stats()
		for k in st.keys():
			if str(k).begins_with("handoff"):
				info["handoff_end"]["stats"][str(k)] = st[k]
	var f := FileAccess.open(out_path, FileAccess.WRITE)
	if f != null:
		f.store_string(JSON.stringify({"info": info, "phases": rows}, "  "))
		f.close()
	print("PERF-INFO " + JSON.stringify(info))
	preload("res://ui/saves.gd").remove_tree(saves_dir)
	DirAccess.remove_absolute(saves_dir + ".cfg")
	quit(code)
