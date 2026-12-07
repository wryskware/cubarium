extends SceneTree
## EDITOR-VANISH-TESTS (independent): in the Map Editor the world does not run, and an edit
## made with the editor's own controls shows at once (the owner, 2026-11-30: "yes make them
## vanish"). Through the real extension and session, the smallest catalog size, Blank and Add
## water as the editor runs them; a mound raised on a ground face the view picks (the
## package's own test's fixture). Then, all through the editor's own `edit`: an animal (a
## frondgrazer) placed is picked at a still pointer within FRAMES process frames; removed, the
## pick names no animal within FRAMES; Undo brings it back within FRAMES; and a plant
## (an umbrellafrond) placed on the mound once the animal is removed again is picked within FRAMES. The session's tick
## never moves. Expectations come from the requirement; the frame bound is the package's.
## The plant is a stand drawn as a plant: since the cover looks are on by default (712b531f7,
## COVER-WIRE-2 54e66f074) a velvetpad stand is drawn only as ground cover by the fine pass,
## which no pick names a stand of. Not a vaulttree: after Add water the editor refuses it on
## the mound ("the soil is waterlogged", its establish_saturated_max 0.2); an umbrellafrond
## takes saturated soil (1.0) and needs no standing water.
##
##   godot --headless --path game --script res://tests/map_editor_vanish_indep_test.gd -- [--maps DIR]

const FRAMES := 30

var failures := 0
var editor
var view
var main
var maps := ""


func _initialize() -> void:
	var args := OS.get_cmdline_user_args()
	var at := args.find("--maps")
	maps = args[at + 1] if at >= 0 and at + 1 < args.size() else OS.get_cache_dir().path_join("map-editor-vanish-indep-test")
	run.call_deferred()


func check(ok: bool, what: String) -> void:
	print(("PASS " if ok else "FAIL ") + what)
	if not ok:
		failures += 1


func until_idle(timeout_s := 120.0) -> bool:
	var end := Time.get_ticks_msec() + int(timeout_s * 1000.0)
	while editor._working():
		if Time.get_ticks_msec() >= end:
			return false
		await process_frame
		editor.refresh()
	return true


## Process frames until `ok` holds or `limit_s` passes; the frames it took, or -1.
func frames_until(ok: Callable, limit_s: float) -> int:
	var end := Time.get_ticks_msec() + int(limit_s * 1000.0)
	var n := 0
	while Time.get_ticks_msec() < end:
		if ok.call():
			return n
		await process_frame
		n += 1
	return -1


func tick() -> int:
	return int(main.session.status().get("tick", -1))


## The view's pointer held on voxel point `p` (the view's own pointer path, as a still mouse).
func point_at(p: Vector3) -> bool:
	var s: Vector2 = view.world_screen(p)
	if s.x < 0.0:
		return false
	view._mouse = s
	return true


func run() -> void:
	root.size = Vector2i(1280, 720)
	main = load("res://main.tscn").instantiate()
	main.settings_path = maps.path_join("shell.cfg")
	main.saves_root = maps.path_join("world-saves")
	main.quit_hook = func(): pass
	root.add_child(main)
	editor = main.map_editor
	view = main.world_view
	if DirAccess.dir_exists_absolute(maps.path_join("maps")):
		OS.execute("rm", ["-rf", maps.path_join("maps")])
	DirAccess.make_dir_recursive_absolute(maps.path_join("maps"))
	editor.maps_root = maps.path_join("maps")
	check(not editor.using_fake, "the real session is used")
	main.menu.buttons["map"].pressed.emit()
	await process_frame
	var smallest := 0
	for i in editor.sizes.size():
		var a: Array = editor.sizes[i]["size"]
		var b: Array = editor.sizes[smallest]["size"]
		if a[0] * a[1] * a[2] < b[0] * b[1] * b[2]:
			smallest = i
	editor.size_choice.index = smallest
	editor.ground.text = ""
	editor.blank()
	check(await until_idle(), "Blank finishes")
	editor.add_water()
	check(await until_idle(300.0), "Add water finishes")
	# A ground face the view picks with a mound raised on it (the editor's brush op through
	# the session, as the package's own test does, 16 cells high to stand clear of Add water's
	# flood): the animal and the plant go on its top.
	var cell := Vector3i(-1, -1, -1)
	var tried := {}
	var last := {}
	# The walk is bounded by time, not a count: until the render core for the new world is
	# built (45 s in a cold headless run) every pick says sky, and 400 steps of 3 frames had
	# ended before then with no face tried.
	var walk_end := Time.get_ticks_msec() + 150000
	var k := -1
	while Time.get_ticks_msec() < walk_end:
		k += 1
		var col := 0.5 + 0.08 * float((k / 25) % 5 - 2)
		view._mouse = Vector2(view.size.x * col, view.size.y * (0.25 + 0.03 * float(k % 25)))
		for f in 3:
			await process_frame
		var d: Dictionary = view.free_pick()
		if not d.has("cell") or d.get("sky", true) or int(d.get("stand", -1)) >= 0 or int(d.get("animal", -1)) >= 0 \
				or int(d.get("face", -1)) != 1 or tried.has(d["cell"]):
			continue
		tried[d["cell"]] = true
		var c: Vector3i = d["cell"]
		last = await reply_of(main.session.map_edit({"op": "sculpt", "kind": "raise", "stroke": 900 + k,
			"samples": [[c.x, c.y, c.z]], "radius": 3, "strength": 16.0 / 0.0625, "falloff": "flat", "dt_s": 0.0625, "end": true}))
		if not last.has("error"):
			cell = Vector3i(c.x, c.y + 16, c.z)
			break
	check(cell.x >= 0, "fixture: a mound on a ground face the view picks (%d faces tried; last %s)" % [tried.size(), str(last)])
	if cell.x < 0:
		await finish()
		return
	var body := Vector3(cell.x + 0.5, cell.y + 1.5, cell.z + 0.5)
	view.set_focus(body)
	var zoom := float(view.renderer.free_camera().get("zoom", 40.0))
	view.renderer.free_zoom(40.0 / maxf(zoom, 1.0))
	var settled := await frames_until(func():
		var c: Dictionary = view.renderer.free_camera()
		return c.has("drawn_zoom") and absf(float(c["drawn_zoom"]) - float(c["zoom"])) < 0.5 \
			and (c["drawn_focus"] as Vector3).distance_to(c["focus"] as Vector3) < 0.1, 60.0)
	check(settled >= 0, "fixture: the camera settles on the mound (%s)" % str(view.renderer.free_camera()))
	# The pick at a point's pixel, re-aimed each frame: the pick's dictionary, or {} when the
	# point is off the picture or the pick is not of that pixel yet.
	var pick_at := func(p: Vector3) -> Dictionary:
		if not point_at(p):
			return {}
		var d: Dictionary = view.free_pick()
		if d.get("at", Vector2i(-9, -9)) != Vector2i(view._screen_to_picture(view._mouse)):
			return {}
		return d
	var animal_at := func() -> int:
		return int(pick_at.call(body).get("animal", -2))
	var before := tick()
	editor.edit({"op": "life_place", "kind": "animal", "code": "frondgrazer", "at": {"face": [cell.x, cell.y, cell.z]}})
	var came := await frames_until(func(): return animal_at.call() >= 0, 10.0)
	check(came >= 0 and came <= FRAMES, "an animal placed with the editor is drawn and picked within %d frames, the world paused (%d frames; %s; %s)" % [FRAMES, came, editor.status_label.text, str(view.free_pick())])
	if came < 0:
		await finish()
		return
	var runtime := int(animal_at.call())
	var entry := int(main.session.map_life_pick({"animal": runtime}).get("id", -1))
	check(entry >= 0, "fixture: the editor names the placed animal (runtime %d)" % runtime)
	editor.edit({"op": "life_remove", "id": entry})
	var gone := await frames_until(func(): return animal_at.call() == -1, 10.0)
	check(gone >= 0 and gone <= FRAMES, "the removed animal leaves the pick within %d frames, the world paused (%d frames; %s)" % [FRAMES, gone, str(view.free_pick())])
	editor.edit({"op": "undo"})
	var back := await frames_until(func(): return animal_at.call() >= 0, 10.0)
	check(back >= 0 and back <= FRAMES, "Undo brings the animal back within %d frames (%d frames; %s)" % [FRAMES, back, str(view.free_pick())])
	# The animal removed again (the pick near it would name it first), then a plant placed with
	# the editor two faces off, on the mound.
	entry = int(main.session.map_life_pick({"animal": int(animal_at.call())}).get("id", -1))
	editor.edit({"op": "life_remove", "id": entry})
	gone = await frames_until(func(): return animal_at.call() == -1, 10.0)
	check(gone >= 0 and gone <= FRAMES, "removed again, the animal leaves the pick within %d frames (%d frames; %s)" % [FRAMES, gone, str(view.free_pick())])
	var site := Vector3i(cell.x + 2, cell.y, cell.z)
	var plant := Vector3(site.x + 0.5, site.y + 1.5, site.z + 0.5)
	editor.edit({"op": "life_place", "kind": "plant", "code": "umbrellafrond", "at": {"face": [site.x, site.y, site.z]}})
	var grew := await frames_until(func(): return int(pick_at.call(plant).get("stand", -2)) >= 0, 10.0)
	check(grew >= 0 and grew <= FRAMES, "a plant placed with the editor is drawn and picked within %d frames, the world paused (%d frames; %s; %s)" % [FRAMES, grew, editor.status_label.text, str(view.free_pick())])
	check(tick() == before, "no world step: the tick is %d before and %d after" % [before, tick()])
	await finish()


## The ready reply of session ticket `t` (its `reply`), waited for over process frames.
func reply_of(t: int) -> Dictionary:
	for i in 600:
		var a: Dictionary = main.session.take_reply(t)
		if a.get("state") != "pending":
			var r = a.get("reply", {})
			return r if r is Dictionary else {"error": str(a)}
		await process_frame
	return {"error": "no reply"}


func finish() -> void:
	print("MAP EDITOR VANISH %s (%d failures)" % ["OK" if failures == 0 else "FAILED", failures])
	main.queue_free()
	await process_frame
	quit(0 if failures == 0 else 1)
