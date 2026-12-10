extends SceneTree
## CAM-POSE: a loaded world opens where its save left the regular camera (Wrysk 2026-12-10, card
## 20261210-55wqs), through the app's real save and load. Needs the renderer's frames: run on a
## private display (scripts/hidden.sh) with XDG_DATA_HOME inside DIR:
##   scripts/hidden.sh godot --path game --script res://tests/camera_pose_test.gd -- DIR
## Prints PASS or FAIL per check; exits 0 only when every check passed.

const SaveCamera := preload("res://ui/save_camera.gd")
const WORLD := """threads = 2
lighting = 'lit'
[world]
width = 128
height = 64
depth = 48
voxel_m = 0.125
[world.landform]
preset = 'default'
[world.landform.water]
min_lake_m2 = 0.0
min_tier_pools = 0
[world.founding]
water_preroll = 'simulate'
"""
## The world's depth in voxels (a ring: z has walls).
const DEPTH := 48.0

var main
var view
var session
var failed := false
var folder := ""


func _initialize() -> void:
	Engine.max_fps = 60
	run.call_deferred()


func check(ok: bool, what: String) -> void:
	print(("PASS " if ok else "FAIL ") + what)
	failed = failed or not ok


func until(predicate: Callable, seconds: float) -> bool:
	var end := Time.get_ticks_msec() + int(seconds * 1000)
	while not predicate.call():
		if Time.get_ticks_msec() >= end:
			return false
		await process_frame
	return true


func frames_for(seconds: float) -> void:
	var end := Time.get_ticks_usec() + int(seconds * 1e6)
	while Time.get_ticks_usec() < end:
		await process_frame


func tap(code: Key) -> void:
	for down in [true, false]:
		var e := InputEventKey.new()
		e.physical_keycode = code
		e.keycode = code
		e.pressed = down
		Input.parse_input_event(e)
	Input.flush_buffered_events()


## The asked camera as a pose (free_camera's focus, yaw, pitch, zoom, slice).
func asked() -> Dictionary:
	var c: Dictionary = view.renderer.free_camera()
	return {} if c.is_empty() else {"focus": c["focus"], "yaw": c["yaw"], "pitch": c["pitch"], "zoom": c["zoom"],
		"slice": c["slice"]}


## The newest frame's camera, the same keys.
func drawn() -> Dictionary:
	var c: Dictionary = view.renderer.free_camera()
	return {} if not c.has("drawn_focus") else {"focus": c["drawn_focus"], "yaw": c["drawn_yaw"],
		"pitch": c["drawn_pitch"], "zoom": c["drawn_zoom"], "slice": c["slice"]}


## Whether poses `a` and `b` agree: focus within `voxels`, turn and tilt within `degrees`, zoom
## within `share` of itself, the same slice.
static func same(a: Dictionary, b: Dictionary, voxels: float, degrees: float, share: float) -> bool:
	if a.is_empty() or b.is_empty():
		return false
	var turn := absf(fposmod(float(a["yaw"]) - float(b["yaw"]) + 180.0, 360.0) - 180.0)
	return (Vector3(a["focus"]) - Vector3(b["focus"])).length() <= voxels and turn <= degrees \
		and absf(float(a["pitch"]) - float(b["pitch"])) <= degrees \
		and absf(float(a["zoom"]) / float(b["zoom"]) - 1.0) <= share and int(a.get("slice", -1)) == int(b.get("slice", -1))


func idle() -> bool:
	return main.busy() == "" and not main.overlay_open() and view.frame_free and main.pending_save.is_empty() \
		and main.pending_autosave == "" and not main.loading.visible and view.input_enabled


## Load slot `name` and return the asked and drawn cameras when the new world's first frame is
## shown ({} if it never is).
func load_first(name: String) -> Dictionary:
	var before: int = session.status().generation
	main.load_slot(name)
	# Filled in place: a lambda's own copy of a local would not reach here.
	var seen := {}
	var shown := func():
		var g: int = session.status().generation
		if g > before and view.frame_generation == g and view.frame_free:
			seen.merge({"asked": asked(), "drawn": drawn(), "drone": view.renderer.free_drone()})
			return true
		return false
	if not await until(shown, 60.0):
		printerr("load of ", name, " never showed a frame")
		return {}
	await until(idle, 30.0)
	return seen


func settle() -> void:
	await frames_for(0.8)


func run() -> void:
	var args := OS.get_cmdline_user_args()
	folder = args[0].simplify_path() if not args.is_empty() else ""
	if not folder.is_absolute_path() or not OS.get_user_data_dir().simplify_path().begins_with(folder + "/"):
		printerr("Pass a scratch DIR after -- and set XDG_DATA_HOME inside it.")
		quit(2)
		return
	DirAccess.make_dir_recursive_absolute(folder)
	var config := folder.path_join("world.toml")
	var writer := FileAccess.open(config, FileAccess.WRITE)
	writer.store_string(WORLD)
	writer.close()
	main = load("res://main.tscn").instantiate()
	main.saves_root = folder.path_join("worlds")
	main.settings_path = folder.path_join("settings.cfg")
	main.autoload = false
	root.add_child(main)
	root.grab_focus()
	view = main.world_view
	view.config_path = config
	session = main.session
	var result: String = session.generate_candidates({"config": config, "seed": "5"}, 1)
	if result == "":
		if not await until(func(): return not session.candidates().is_empty() and session.candidates()[0].state in ["ready", "failed", "rejected"], 45.0):
			printerr("Terrain candidate timed out")
			quit(2)
			return
		result = main.found_candidate(0) if session.candidates()[0].state == "ready" else "candidate failed"
	if result != "" or not await until(func(): return session.status().running or session.founding().state == "failed", 50.0) or not session.status().running:
		printerr("Founding failed ", result)
		quit(2)
		return
	main.on_founded(session.founding())
	if not await until(idle, 100.0):
		printerr("No live frame ", view.problem())
		quit(2)
		return
	await settle()
	# A new world opens on the framed view: Home's, below.
	var founded := asked()

	# Move the camera well away from the framed view, then save.
	view.renderer.free_orbit(55.0, 14.0)
	view.renderer.free_zoom(0.6)
	view.renderer.free_pan_views(0.25, 0.15)
	await settle()
	var saved: Dictionary = view.orbit_pose()
	var saved_drawn := drawn()
	check(not saved.is_empty() and same(saved, asked(), 1e-4, 1e-4, 1e-6), "the orbit pose is the asked camera")
	check(not same(saved, founded, 2.0, 5.0, 0.1), "the moved camera is away from the framed view")
	check(main.save_slot("Pose test") == "", "a named save starts")
	check(await until(func(): return main.pending_save.is_empty() and main.saves.exists("Pose test"), 30.0), "the named save completes")
	var slot: String = main.saves.path_of("Pose test")
	var kept := SaveCamera.read(slot)
	check(same(kept, saved, 1e-3, 1e-3, 1e-5), "the save keeps the camera's pose in %s: %s vs %s" % [SaveCamera.FILE, kept, saved])

	# Move elsewhere; loading the save puts the camera back on its first frame.
	view.renderer.free_orbit(-90.0, -8.0)
	view.renderer.free_zoom(1.7)
	await settle()
	var elsewhere: Dictionary = view.orbit_pose()
	var left_autosave: String = main.saves.path_of(main.running_autosave())
	var first := await load_first("Pose test")
	check(same(first.get("asked", {}), saved, 1e-3, 1e-3, 1e-5), "loaded, the first frame asks the saved pose: %s vs %s" % [first.get("asked"), saved])
	check(same(first.get("drawn", {}), saved_drawn, 0.05, 0.05, 0.002), "loaded, the first frame is drawn where it was saved: %s vs %s" % [first.get("drawn"), saved_drawn])
	check(same(SaveCamera.read(left_autosave), elsewhere, 1e-3, 1e-3, 1e-5), "the autosave made on leaving keeps the camera as it was left")

	# Home still frames the world.
	# (The view takes keys again a frame after the loading screen goes: `idle` waits for it.)
	await until(idle, 10.0)
	tap(KEY_HOME)
	await settle()
	var framed := asked()
	check(same(framed, founded, 0.05, 0.05, 0.002), "Home frames the world as a new world opens: %s vs %s" % [framed, founded])
	check(not same(framed, saved, 2.0, 5.0, 0.1), "Home leaves the saved pose")

	# A save with no pose file, one outside the world, or one that does not read: framed, silently.
	var bad := saved.duplicate()
	# Further off the ring's wall than the furthest zoom (4096 voxels) reaches.
	bad["focus"] = Vector3(saved["focus"].x, saved["focus"].y, DEPTH + 5000.0)
	for case in [["no file", ""], ["a pose outside the world", "outside"], ["a file that does not read", "{not json"]]:
		DirAccess.remove_absolute(slot.path_join(SaveCamera.FILE))
		if case[1] == "outside":
			SaveCamera.write(slot, bad)
		elif case[1] != "":
			var f := FileAccess.open(slot.path_join(SaveCamera.FILE), FileAccess.WRITE)
			f.store_string(case[1])
			f.close()
		var said_before: int = main.notices.said.size()
		var opened := await load_first("Pose test")
		check(same(opened.get("asked", {}), founded, 0.05, 0.05, 0.002), "%s: opens on the framed view: %s" % [case[0], opened.get("asked")])
		var said: Array = main.notices.said.slice(said_before)
		check(said.all(func(t): return t.begins_with("Loaded") or t.begins_with("Autosave ready")), "%s: nothing said but the load: %s" % [case[0], said])

	# Saved in the drone view: the orbit pose as on leaving it; loaded, the regular view.
	view.renderer.free_orbit(30.0, 10.0)
	await settle()
	check(view.set_drone(true) if view.has_method("set_drone") else view.renderer.free_set_drone(true), "the drone view is on")
	await settle()
	var flying: Dictionary = view.orbit_pose()
	check(view.renderer.free_drone() and not flying.is_empty() and float(flying["zoom"]) <= 48.0 + 1e-3,
		"in the drone view the pose kept is the orbit camera's on leaving it (zoom %s)" % flying.get("zoom"))
	check(main.save_slot("Drone pose") == "", "a save in the drone view starts")
	check(await until(func(): return main.pending_save.is_empty() and main.saves.exists("Drone pose"), 30.0), "the save in the drone view completes")
	check(same(SaveCamera.read(main.saves.path_of("Drone pose")), flying, 1e-3, 1e-3, 1e-5), "the drone save keeps that pose")
	var from_drone := await load_first("Drone pose")
	check(same(from_drone.get("asked", {}), flying, 1e-3, 1e-3, 1e-5), "loaded, it opens at that pose: %s vs %s" % [from_drone.get("asked"), flying])
	check(not from_drone.get("drone", true) and not view.drone, "loaded, it opens in the regular view")

	view.detach()
	session.close()
	print("CAMERA POSE TEST ", "FAILED" if failed else "PASSED")
	quit(1 if failed else 0)
