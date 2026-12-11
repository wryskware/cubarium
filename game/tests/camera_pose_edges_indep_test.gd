extends SceneTree
## CAM-POSE-TESTS (independent pass): the edges of "a loaded world opens where its save left the
## camera" (Wrysk 2026-12-10, card 20261210-55wqs): a kept view that cannot be read opens the
## world framed, silently, and the next save keeps a good view again; a load that fails leaves
## the world on screen as it was, camera included, and the next world founded opens framed; a
## save made in the drone view opens in the regular view where leaving the drone view would have
## put it; a save made in the locked view opens as before, never at a stale view of that slot.
##
##   XDG_DATA_HOME=DIR/xdg scripts/hidden.sh godot --path game --script res://tests/camera_pose_edges_indep_test.gd -- DIR
## Prints PASS or FAIL per check; exits 0 only when every check passed.
##
## Expectations are cameras read from the running world (the framed view Home gives, the view
## before a save, the regular view on leaving the drone view), never the save's file. The kept
## view's file is written by hand only to break it (its name from ui/save_camera.gd, its fields
## from that file's header); one well-formed file written the same way must open, so each broken
## one differs from a working file in the one thing named. Tolerances as in
## camera_pose_paths_indep_test.gd.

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
const WATCH_FRAMES := 40

var main
var view
var session
var failed := false
var folder := ""
var config := ""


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


func settle() -> void:
	await frames_for(0.8)


func tap(code: Key) -> void:
	for down in [true, false]:
		var e := InputEventKey.new()
		e.physical_keycode = code
		e.keycode = code
		e.pressed = down
		Input.parse_input_event(e)
	Input.flush_buffered_events()


func asked() -> Dictionary:
	var c: Dictionary = view.renderer.free_camera()
	return {} if c.is_empty() else {"focus": c["focus"], "yaw": c["yaw"], "pitch": c["pitch"], "zoom": c["zoom"],
		"slice": c["slice"]}


func drawn() -> Dictionary:
	var c: Dictionary = view.renderer.free_camera()
	return {} if not c.has("drawn_focus") else {"focus": c["drawn_focus"], "yaw": c["drawn_yaw"],
		"pitch": c["drawn_pitch"], "zoom": c["drawn_zoom"], "slice": c["slice"]}


func here() -> Dictionary:
	return {"asked": asked(), "drawn": drawn()}


static func same(a: Dictionary, b: Dictionary, voxels: float, degrees: float, share: float) -> bool:
	if a.is_empty() or b.is_empty():
		return false
	var turn := absf(fposmod(float(a["yaw"]) - float(b["yaw"]) + 180.0, 360.0) - 180.0)
	return (Vector3(a["focus"]) - Vector3(b["focus"])).length() <= voxels and turn <= degrees \
		and absf(float(a["pitch"]) - float(b["pitch"])) <= degrees \
		and absf(float(a["zoom"]) / float(b["zoom"]) - 1.0) <= share and int(a.get("slice", -1)) == int(b.get("slice", -1))


static func same_asked(a: Dictionary, b: Dictionary) -> bool:
	return same(a, b, 1e-3, 1e-3, 1e-5)


static func same_drawn(a: Dictionary, b: Dictionary) -> bool:
	return same(a, b, 0.05, 0.05, 0.002)


static func away(a: Dictionary, b: Dictionary) -> bool:
	return not same(a, b, 2.0, 5.0, 0.1)


func idle() -> bool:
	return main.busy() == "" and not main.overlay_open() and view.frame_free and main.pending_save.is_empty() \
		and main.pending_autosave == "" and not main.loading.visible and view.input_enabled


func watch(start: Callable) -> Dictionary:
	var before: int = session.status().generation
	start.call()
	var first := {}
	var frames := []
	var last := -1
	var end := Time.get_ticks_msec() + 90000
	while frames.size() <= WATCH_FRAMES and Time.get_ticks_msec() < end:
		await process_frame
		var g: int = session.status().generation
		if g > before and view.frame_generation == g and view.frame_free and view.frames_shown != last:
			last = view.frames_shown
			if first.is_empty():
				first = asked()
			frames.append(drawn())
	await until(idle, 30.0)
	return {"asked": first, "frames": frames, "drone": view.drone}


## Load `name` and check it opens at `at` (here()'s cameras) from its first frame on, without
## gliding, in the regular view.
func check_opens(what: String, name: String, at: Dictionary) -> void:
	var seen := await watch(main.load_slot.bind(name))
	var frames: Array = seen["frames"]
	check(frames.size() > WATCH_FRAMES, "%s: the loaded world draws (%d frames seen)" % [what, frames.size()])
	check(same_asked(seen["asked"], at["asked"]), "%s: its first frame asks %s; got %s" % [what, at["asked"], seen["asked"]])
	var strays := frames.filter(func(f): return not same_drawn(f, at["drawn"]))
	check(not frames.is_empty() and strays.is_empty(), "%s: every frame drawn there from the first (%d of %d off; first off %s)"
		% [what, strays.size(), frames.size(), strays[0] if not strays.is_empty() else {}])
	check(not seen["drone"], "%s: opens in the regular view" % what)


func save_named(name: String) -> void:
	check(main.save_slot(name) == "", "the save \"%s\" starts" % name)
	check(await until(func(): return main.pending_save.is_empty() and main.saves.exists(name), 30.0) and await until(idle, 30.0),
		"the save \"%s\" completes" % name)


func move(dyaw: float, dpitch: float, zoom: float, right: float, forward: float) -> Dictionary:
	view.renderer.free_orbit(dyaw, dpitch)
	view.renderer.free_zoom(zoom)
	view.renderer.free_pan_views(right, forward)
	await settle()
	return here()


## The framed view Home gives in the running world (the camera is left there).
func home_view() -> Dictionary:
	await until(idle, 10.0)
	tap(KEY_HOME)
	await settle()
	return here()


func write_text(path: String, text: String) -> void:
	var f := FileAccess.open(path, FileAccess.WRITE)
	f.store_string(text)
	f.close()


static func files_under(dir: String) -> Array:
	var out := []
	var d := DirAccess.open(dir)
	if d == null:
		return out
	d.include_hidden = true
	for f in d.get_files():
		out.append(dir.path_join(f))
	for sub in d.get_directories():
		out.append_array(files_under(dir.path_join(sub)))
	return out


func check_nothing_outside_the_saves(when: String) -> void:
	var stray := []
	for f in files_under(folder):
		var name: String = f.get_file()
		var in_saves: bool = f.begins_with(main.saves.root + "/") or f.begins_with(main.saves.staging + "/")
		if (name.begins_with("camera") and not in_saves) or name.ends_with(".next"):
			stray.append(f)
	check(stray.is_empty(), "%s: no view file outside the save folders, none half-written: %s" % [when, stray])


## Found a world of WORLD from `seed`, run it and wait for its frames.
func found(seed: String) -> bool:
	var before: int = session.status().generation
	var result: String = session.generate_candidates({"config": config, "seed": seed}, 1)
	if result == "":
		if not await until(func(): return not session.candidates().is_empty() and session.candidates()[0].state in ["ready", "failed", "rejected"], 45.0):
			printerr("Terrain candidate timed out")
			return false
		result = main.found_candidate(0) if session.candidates()[0].state == "ready" else "candidate failed"
	var installed := func(): return (session.status().running and session.status().generation > before) or session.founding().state == "failed"
	if result != "" or not await until(installed, 60.0) or not session.status().running:
		printerr("Founding failed ", result, " ", session.founding())
		return false
	main.on_founded(session.founding())
	if not await until(idle, 100.0):
		printerr("No live frame ", view.problem())
		return false
	await settle()
	return true


func run() -> void:
	var args := OS.get_cmdline_user_args()
	folder = args[0].simplify_path() if not args.is_empty() else ""
	if not folder.is_absolute_path() or not OS.get_user_data_dir().simplify_path().begins_with(folder + "/"):
		printerr("Pass a scratch DIR after -- and set XDG_DATA_HOME inside it.")
		quit(2)
		return
	DirAccess.make_dir_recursive_absolute(folder)
	config = folder.path_join("world.toml")
	write_text(config, WORLD)
	main = load("res://main.tscn").instantiate()
	main.saves_root = folder.path_join("worlds")
	main.settings_path = folder.path_join("settings.cfg")
	main.autoload = false
	main.quit_hook = func(): pass
	root.add_child(main)
	root.grab_focus()
	view = main.world_view
	view.config_path = config
	session = main.session
	if await found("5"):
		await run_edges()
	else:
		check(false, "the test's world is founded and drawn")
	view.detach()
	session.close()
	print("CAMERA POSE EDGES TEST ", "FAILED" if failed else "PASSED")
	quit(1 if failed else 0)


func run_edges() -> void:
	var framed := here()

	# --- Requirement 5: a kept view that cannot be read opens the world framed, silently. -------
	var kept := await move(55.0, 14.0, 0.6, 0.25, 0.15)
	check(away(kept["asked"], framed["asked"]), "the kept view is away from the framed view")
	await save_named("Kept")
	var slot: String = main.saves.path_of("Kept")
	var file := slot.path_join(SaveCamera.FILE)
	var a: Dictionary = kept["asked"]
	var f: Vector3 = a["focus"]
	var fields := func(version: String, focus: String, zoom: String) -> String:
		var parts := ["\"version\": %s" % version, "\"focus\": %s" % focus, "\"yaw\": %.6f" % float(a["yaw"]),
			"\"pitch\": %.6f" % float(a["pitch"]), "\"slice\": -1"]
		if zoom != "":
			parts.append("\"zoom\": %s" % zoom)
		return "{" + ", ".join(parts) + "}"
	var xyz := "[%.6f, %.6f, %.6f]" % [f.x, f.y, f.z]
	var zoom := "%.6f" % float(a["zoom"])
	# The control: a well-formed file written the same way opens at its view.
	write_text(file, fields.call("1", xyz, zoom))
	await move(25.0, 0.0, 1.0, 0.0, 0.0)
	await check_opens("a well-formed kept view written by hand", "Kept", kept)
	var cases := [
		["an empty file", ""],
		["a file that is not JSON", "{\"version\": 1, \"focus\": [%.3f," % f.x],
		["another version", fields.call("2", xyz, zoom)],
		["a view missing its zoom", fields.call("1", xyz, "")],
		["a focus missing a number", fields.call("1", "[%.6f, %.6f]" % [f.x, f.y], zoom)],
		["a zoom given as text", fields.call("1", xyz, "\"%s\"" % zoom)],
		["a focus not finite", fields.call("1", "[1e999, %.6f, %.6f]" % [f.y, f.z], zoom)],
		["a zoom not finite", fields.call("1", xyz, "-1e999")],
	]
	for case in cases:
		write_text(file, case[1])
		await move(25.0, 0.0, 1.0, 0.0, 0.0)
		var said_before: int = main.notices.said.size()
		var seen := await watch(main.load_slot.bind("Kept"))
		var frames: Array = seen["frames"]
		check(same_drawn(seen["asked"], framed["asked"]), "%s: opens on the framed view: %s" % [case[0], seen["asked"]])
		var strays := frames.filter(func(d): return not same_drawn(d, framed["drawn"]))
		check(frames.size() > WATCH_FRAMES and strays.is_empty(), "%s: drawn framed from its first frame (%d of %d off)" % [case[0], strays.size(), frames.size()])
		var said: Array = main.notices.said.slice(said_before)
		check(said.all(func(t): return t.begins_with("Loaded") or t.begins_with("Autosave ready")),
			"%s: nothing said but the load: %s" % [case[0], said])
	# The next save of that world keeps a good view again: a named save over it, and its autosave.
	var next := await move(-80.0, 6.0, 0.7, -0.2, 0.1)
	await save_named("Kept")
	await move(25.0, 0.0, 1.0, 0.0, 0.0)
	await check_opens("\"Kept\" saved again after a bad view", "Kept", next)
	var auto_next := await move(40.0, -4.0, 1.3, 0.1, 0.0)
	main._request_autosave("periodic")
	check(await until(func(): return main.pending_autosave == "", 30.0) and await until(idle, 30.0), "the running world's autosave completes")
	await move(25.0, 0.0, 1.0, 0.0, 0.0)
	await check_opens("its autosave after a bad view", main.running_autosave(), auto_next)

	# --- Requirement 6: a load that fails leaves the world as it was, camera included. ----------
	var broken := await move(-120.0, 10.0, 0.55, 0.3, -0.1)
	await save_named("Broken")
	var bad_dir: String = main.saves.path_of("Broken")
	var spoiled := 0
	for name in DirAccess.get_files_at(bad_dir):
		if name.begins_with("world-") and name.ends_with(".voxel"):
			write_text(bad_dir.path_join(name), "not a world")
			spoiled += 1
	check(spoiled > 0, "the save \"Broken\" has its world file spoiled")
	var stay := await move(70.0, -8.0, 1.4, -0.1, 0.2)
	check(away(stay["asked"], broken["asked"]), "the view before the failed load is away from the broken save's")
	var generation: int = session.status().generation
	var said_before: int = main.notices.said.size()
	main.load_slot("Broken")
	var told := func(): return main.notices.said.slice(said_before).any(func(t): return t.begins_with("Couldn't load"))
	check(await until(told, 90.0), "the load of \"Broken\" fails and says so: %s" % [main.notices.said.slice(said_before)])
	var after := []
	var last := -1
	var end := Time.get_ticks_msec() + 10000
	while after.size() < WATCH_FRAMES and Time.get_ticks_msec() < end:
		await process_frame
		if view.frames_shown != last:
			last = view.frames_shown
			after.append({"generation": session.status().generation, "asked": asked(), "drawn": drawn()})
	check(after.size() >= WATCH_FRAMES and after.all(func(s): return s["generation"] == generation), "after the failed load the same world is on screen")
	check(after.all(func(s): return same_asked(s["asked"], stay["asked"]) and same_drawn(s["drawn"], stay["drawn"])),
		"after the failed load the camera is where it was: %s vs %s" % [after[-1] if not after.is_empty() else {}, stay])
	# A world founded afterwards opens framed (as Home frames it), not at the failed load's view.
	await until(idle, 30.0)
	if await found("6"):
		var opened := here()
		var home := await home_view()
		check(same_drawn(opened["asked"], home["asked"]), "a world founded after the failed load opens framed: %s vs %s" % [opened["asked"], home["asked"]])
		check(away(opened["asked"], broken["asked"]), "it does not take the failed load's view")
	else:
		check(false, "a second world is founded after the failed load")
		return
	var framed2 := here()

	# --- Requirement 7: saved in the drone view. --------------------------------------------------
	# On the opening view, the drone turned in place: what the player sees is the drone's eye
	# and look; the regular view on leaving the drone view is the oracle.
	check(view.set_drone(true) and view.renderer.free_drone(), "the drone view is on")
	view.renderer.free_orbit(40.0, 0.0)
	await settle()
	await save_named("Drone")
	check(view.set_drone(false) and not view.renderer.free_drone(), "the drone view is left")
	await settle()
	var left := here()
	check(away(left["asked"], framed2["asked"]), "the regular view left from the drone is away from the framed view")
	await move(-60.0, 10.0, 1.2, 0.0, 0.0)
	await check_opens("saved in the drone view", "Drone", left)

	# --- Requirement 7: saved in the locked view. -------------------------------------------------
	var free_view := await move(65.0, 12.0, 0.65, -0.2, 0.1)
	await save_named("Locked")
	view.set_camera_locked(true)
	await settle()
	check(view.locked_view(), "the view is locked")
	await save_named("Locked")
	# Locked, it opens as before: on the locked view's framing, as Home gives it.
	var locked_open := await watch(main.load_slot.bind("Locked"))
	var locked_home := await home_view()
	check(same_drawn(locked_open["asked"], locked_home["asked"]), "saved locked, a locked load opens on the locked framing: %s vs %s"
		% [locked_open["asked"], locked_home["asked"]])
	# Freed, the slot's earlier view (saved before the lock) is stale and is not used.
	view.set_camera_locked(false)
	await settle()
	await move(-30.0, 5.0, 1.1, 0.0, 0.0)
	var freed_open := await watch(main.load_slot.bind("Locked"))
	var freed_home := await home_view()
	check(away(freed_open["asked"], free_view["asked"]), "saved locked, loaded free: not the stale view saved before the lock: %s vs %s"
		% [freed_open["asked"], free_view["asked"]])
	check(same_drawn(freed_open["asked"], freed_home["asked"]), "saved locked, loaded free: opens framed: %s vs %s"
		% [freed_open["asked"], freed_home["asked"]])
	check_nothing_outside_the_saves("at the end")
