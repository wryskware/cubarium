extends SceneTree
## CAM-POSE-TESTS (independent pass): a loaded world opens where its save left the regular camera
## (Wrysk 2026-12-10, card 20261210-55wqs: "Open where you left it. A loaded world shows the same
## view you had when it was saved (place, turn, tilt, zoom). Home still takes you back to the
## framed view."), through the paths a player uses: named saves (each its own view, an overwrite
## replacing it), the running world's autosave, loading another save and coming back, and
## quitting then Continue on the title menu in a new app. Every load is watched frame by frame:
## the first frame of the loaded world is at the saved view and no later frame glides anywhere.
## Nothing may be written outside the save folders.
##
## Two runs, one folder (a new process for Continue, as a real restart is):
##   XDG_DATA_HOME=DIR/xdg scripts/hidden.sh godot --path game --script res://tests/camera_pose_paths_indep_test.gd -- DIR
##   XDG_DATA_HOME=DIR/xdg scripts/hidden.sh godot --path game --script res://tests/camera_pose_paths_indep_test.gd -- DIR continue
## Prints PASS or FAIL per check; exits 0 only when every check of that run passed.
##
## Expectations are the cameras the test itself read from the running world just before each
## save (asked and drawn), never the save's file. Tolerances: the asked camera a thousandth of a
## voxel or degree (it is stored as numbers); the drawn camera 0.05 voxel or degree and 0.2 % of
## the zoom (the drawn picture eases and is lifted clear of terrain); "away from" means more than
## 2 voxels, 5 degrees or 10 % of the zoom off. A glide from or to the framed view moves the
## drawn camera by tens of voxels and degrees.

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
## Frames of the loaded world watched after its first.
const WATCH_FRAMES := 40
const QUIT_RECORD := "quit_views.json"

var main
var view
var session
var failed := false
var folder := ""
var quit_seen := false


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


## The cameras now: what is asked and what the newest frame drew.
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


## Start `start` (a Callable that begins a load) and watch the loaded world's frames: the asked
## camera at its first frame, and the drawn camera of that frame and the next WATCH_FRAMES.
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


## Load `what` (a Callable starting it) and check it opens at `at` (here()'s cameras): the first
## frame's asked and drawn cameras, and no frame after it drawn anywhere else.
func check_opens(what: String, start: Callable, at: Dictionary) -> void:
	var seen := await watch(start)
	var frames: Array = seen["frames"]
	check(frames.size() > WATCH_FRAMES, "%s: the loaded world draws (%d frames seen)" % [what, frames.size()])
	check(same_asked(seen["asked"], at["asked"]), "%s: its first frame asks the saved view: %s vs %s" % [what, seen["asked"], at["asked"]])
	check(not frames.is_empty() and same_drawn(frames[0], at["drawn"]),
		"%s: its first frame is drawn at the saved view: %s vs %s" % [what, frames[0] if not frames.is_empty() else {}, at["drawn"]])
	var strays := frames.filter(func(f): return not same_drawn(f, at["drawn"]))
	check(strays.is_empty(), "%s: no frame after the first glides off it (%d of %d off; first off %s)" % [what, strays.size(),
		frames.size(), strays[0] if not strays.is_empty() else {}])
	check(not seen["drone"], "%s: opens in the regular view" % what)


func save_named(name: String) -> void:
	check(main.save_slot(name) == "", "the save \"%s\" starts" % name)
	check(await until(func(): return main.pending_save.is_empty() and main.saves.exists(name), 30.0) and await until(idle, 30.0),
		"the save \"%s\" completes" % name)


## Move the camera with the renderer's own controls and let it land; the cameras then.
func move(dyaw: float, dpitch: float, zoom: float, right: float, forward: float) -> Dictionary:
	view.renderer.free_orbit(dyaw, dpitch)
	view.renderer.free_zoom(zoom)
	view.renderer.free_pan_views(right, forward)
	await settle()
	return here()


## Every file under `dir`, as paths.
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


## Requirement 9: the views are written into save folders only (the saves root and the staging
## folder beside it, where every save is first written), and no half-written file is left.
func check_nothing_outside_the_saves(when: String) -> void:
	var root: String = main.saves.root
	var staging: String = main.saves.staging
	var stray := []
	for f in files_under(folder):
		var name: String = f.get_file()
		var in_saves: bool = f.begins_with(root + "/") or f.begins_with(staging + "/")
		if name.begins_with("camera") and not in_saves:
			stray.append(f)
		if name.ends_with(".next"):
			stray.append(f)
	for f in ["res://camera.json", "user://camera.json", OS.get_user_data_dir().path_join("camera.json")]:
		if FileAccess.file_exists(f):
			stray.append(f)
	check(stray.is_empty(), "%s: no view file outside the save folders, none half-written: %s" % [when, stray])


func found_first_world() -> bool:
	var config := folder.path_join("world.toml")
	var writer := FileAccess.open(config, FileAccess.WRITE)
	writer.store_string(WORLD)
	writer.close()
	view.config_path = config
	var result: String = session.generate_candidates({"config": config, "seed": "5"}, 1)
	if result == "":
		if not await until(func(): return not session.candidates().is_empty() and session.candidates()[0].state in ["ready", "failed", "rejected"], 45.0):
			printerr("Terrain candidate timed out")
			return false
		result = main.found_candidate(0) if session.candidates()[0].state == "ready" else "candidate failed"
	if result != "" or not await until(func(): return session.status().running or session.founding().state == "failed", 50.0) or not session.status().running:
		printerr("Founding failed ", result)
		return false
	main.on_founded(session.founding())
	if not await until(idle, 100.0):
		printerr("No live frame ", view.problem())
		return false
	await settle()
	return true


func make_main() -> void:
	main = load("res://main.tscn").instantiate()
	main.saves_root = folder.path_join("worlds")
	main.settings_path = folder.path_join("settings.cfg")
	main.autoload = false
	main.quit_hook = func(): quit_seen = true
	root.add_child(main)
	root.grab_focus()
	view = main.world_view
	session = main.session


func run() -> void:
	var args := OS.get_cmdline_user_args()
	folder = args[0].simplify_path() if not args.is_empty() else ""
	if not folder.is_absolute_path() or not OS.get_user_data_dir().simplify_path().begins_with(folder + "/"):
		printerr("Pass a scratch DIR after -- and set XDG_DATA_HOME inside it.")
		quit(2)
		return
	DirAccess.make_dir_recursive_absolute(folder)
	make_main()
	if args.size() > 1 and args[1] == "continue":
		await run_continue()
	else:
		await run_paths()
	view.detach()
	session.close()
	print("CAMERA POSE PATHS TEST (%s) " % ("continue" if args.size() > 1 else "paths"), "FAILED" if failed else "PASSED")
	quit(1 if failed else 0)


func run_paths() -> void:
	if not await found_first_world():
		check(false, "the test's world is founded and drawn")
		return
	var framed := here()

	# Requirement 4: a new world opens framed (on the view Home gives).
	await move(35.0, 10.0, 0.7, 0.2, 0.0)
	await until(idle, 10.0)
	tap(KEY_HOME)
	await settle()
	check(same_drawn(asked(), framed["asked"]), "a new world opens on the framed view Home gives: %s vs %s" % [framed["asked"], asked()])

	# Requirement 3: two saves of one world at two views each open at their own.
	var alpha := await move(55.0, 14.0, 0.6, 0.25, 0.15)
	check(away(alpha["asked"], framed["asked"]), "the first view is away from the framed view")
	await save_named("Alpha")
	var beta := await move(-110.0, -6.0, 1.9, -0.3, 0.1)
	check(away(beta["asked"], alpha["asked"]) and away(beta["asked"], framed["asked"]), "the second view is away from the first and the framed")
	await save_named("Beta")
	var left := await move(120.0, 4.0, 0.8, 0.0, -0.2)
	await check_opens("\"Alpha\" loaded from the running world", main.load_slot.bind("Alpha"), alpha)
	await check_opens("\"Beta\" loaded from \"Alpha\"", main.load_slot.bind("Beta"), beta)

	# Requirement 4: Home frames a loaded world as a new world opens.
	await until(idle, 10.0)
	tap(KEY_HOME)
	await settle()
	check(same_drawn(asked(), framed["asked"]), "after a load, Home frames the world as a new world opens: %s vs %s" % [asked(), framed["asked"]])

	# Requirement 2: loading another save and coming back to the world left (its autosave).
	var gone_from := await move(-40.0, 12.0, 0.75, 0.1, 0.1)
	var home_autosave: String = main.running_autosave()
	check(home_autosave != "" and main.saves.exists(home_autosave), "the running world has its autosave: \"%s\"" % home_autosave)
	await check_opens("\"Alpha\" again", main.load_slot.bind("Alpha"), alpha)
	await move(90.0, 0.0, 1.3, 0.0, 0.0)
	await check_opens("coming back to the world left, \"%s\"" % home_autosave, main.load_slot.bind(home_autosave), gone_from)

	# Requirement 3: saving over a named save replaces its view.
	var alpha2 := await move(-75.0, 8.0, 0.65, -0.2, 0.2)
	check(away(alpha2["asked"], alpha["asked"]), "the new view for \"Alpha\" is away from its old one")
	await save_named("Alpha")
	await check_opens("\"Beta\" after \"Alpha\" was saved over", main.load_slot.bind("Beta"), beta)
	await check_opens("\"Alpha\" saved over", main.load_slot.bind("Alpha"), alpha2)

	# Requirement 2: the running world's autosave (as the periodic one: asked, not for a load or
	# a quit), then loaded back.
	var at_autosave := await move(30.0, -10.0, 1.2, 0.3, -0.1)
	main._request_autosave("periodic")
	check(await until(func(): return main.pending_autosave == "", 30.0) and await until(idle, 30.0), "the running world's autosave completes")
	await move(-150.0, 5.0, 0.7, 0.0, 0.0)
	await check_opens("the running world's autosave, \"%s\"" % main.running_autosave(), main.load_slot.bind(main.running_autosave()), at_autosave)
	check_nothing_outside_the_saves("after the saves and loads")

	# Requirement 2: quitting saves the world; the next app's Continue opens it (run 2).
	var at_quit := await move(65.0, 9.0, 0.85, -0.15, 0.05)
	var record := FileAccess.open(folder.path_join(QUIT_RECORD), FileAccess.WRITE)
	record.store_var({"quit": at_quit, "framed": framed}, false)
	record.close()
	main.request_quit()
	check(await until(func(): return quit_seen, 60.0), "quitting saves the world and leaves")
	check_nothing_outside_the_saves("after quitting")


func run_continue() -> void:
	var record := FileAccess.open(folder.path_join(QUIT_RECORD), FileAccess.READ)
	if record == null:
		check(false, "the paths run left its record %s (run it first)" % QUIT_RECORD)
		return
	var views: Dictionary = record.get_var(false)
	record.close()
	check(await until(func(): return main.menu.visible and main.menu.startup, 30.0), "a new app opens on the title menu")
	var button: BaseButton = main.menu.buttons["resume"]
	check(await until(func(): return button.is_visible_in_tree() and not button.disabled, 30.0), "the title menu offers Continue")
	await check_opens("Continue after quitting", button.pressed.emit, views["quit"])
	await until(idle, 10.0)
	tap(KEY_HOME)
	await settle()
	var home_framed := asked()
	# The framed view in this app: the same save loaded with no kept view opens on it (as every
	# load did before this change). The first run's framed view is printed beside it: the
	# framing follows the world's state and the app, so it is not the oracle here.
	var name: String = main.running_autosave()
	DirAccess.remove_absolute(main.saves.path_of(name).path_join(SaveCamera.FILE))
	var plain := await watch(main.load_slot.bind(name))
	check(same_drawn(home_framed, plain["asked"]), "after Continue, Home frames the world as a load with no kept view opens: %s vs %s (first run's framed view %s)"
		% [home_framed, plain["asked"], views["framed"]["asked"]])
	check_nothing_outside_the_saves("after Continue")
