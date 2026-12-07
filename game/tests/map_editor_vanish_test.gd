extends SceneTree
## EDITOR-VANISH (the owner, 2026-11-30: "yes make them vanish"): in the Map Editor the world
## does not run, and a plant removed there leaves the picture at once. Through the real
## extension: the real session, the real world view and its renderer (headless; the renderer
## draws on the RTX 5090 through Vulkan, not Godot's GL), the smallest catalog size, Blank and
## Add water as the editor runs them. A mound is raised and an umbrellafrond placed on it (through
## the session, for the reply's editor id) on a ground face the view's pick finds; the camera
## closes in and the view's pointer is held on the plant's cell until the free pick names its
## stand; then the editor's own `edit` sends `life_remove`, and the pick at the still pointer
## must stop naming it within FRAMES process frames, the session's tick unchanged; Undo
## brings it back within FRAMES frames. With the renderer half of the fix reverted, the placed
## plant was never drawn (it grows in on the paused frame clock) and this test failed there.
## A stand drawn as a plant (an umbrellafrond, as the renderer's own vanish tests use): since
## the cover looks are on by default (712b531f7, COVER-WIRE-2 54e66f074) a velvetpad, springturf
## or stonecushion stand is drawn only as ground cover by the fine pass, which no pick names a
## stand of. Not a vaulttree: after Add water the editor refuses it even on the raised mound
## ("the soil is waterlogged", its establish_saturated_max 0.2); an umbrellafrond takes
## saturated soil (1.0) and needs no standing water.
##
##   godot --headless --path game --script res://tests/map_editor_vanish_test.gd -- [--maps DIR]

const FRAMES := 30

var failures := 0
var editor
var view
var main
var maps := ""


func _initialize() -> void:
	var args := OS.get_cmdline_user_args()
	var at := args.find("--maps")
	maps = args[at + 1] if at >= 0 and at + 1 < args.size() else OS.get_cache_dir().path_join("map-editor-vanish-test")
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
	# A dry ground face: the pointer walks down the picture's middle column, then the columns
	# beside it, a pixel a few frames; each ground face picked is tried with the editor's
	# placement (a plant refuses deep water) until one takes. Placed through the session to
	# read its reply's editor id; the removal and the undo below go through the editor's own
	# `edit` (its life_remove).
	var cell := Vector3i(-1, -1, -1)
	var id := -1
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
		# A blank map's Add water floods low ground: a mound raised there first (the editor's
		# brush op, 8 cells in one step, radius 3) stands the plant clear of the water.
		var raised: Dictionary = await reply_of(main.session.map_edit({"op": "sculpt", "kind": "raise", "stroke": 900 + k,
			"samples": [[c.x, c.y, c.z]], "radius": 3, "strength": 8.0 / 0.0625, "falloff": "flat", "dt_s": 0.0625, "end": true}))
		if raised.has("error"):
			last = raised
			continue
		c.y += 8
		last = await reply_of(main.session.map_edit({"op": "life_place", "kind": "plant", "code": "umbrellafrond", "at": {"face": [c.x, c.y, c.z]}}))
		if int(last.get("id", -1)) >= 0:
			cell = c
			id = int(last["id"])
			break
	check(id >= 0, "an umbrellafrond is placed on a ground face the view picks (%d faces tried; last %s)" % [tried.size(), str(last)])
	if id < 0:
		await finish()
		return
	var got := 0
	var plant := Vector3(cell.x + 0.5, cell.y + 1.5, cell.z + 0.5)
	# Close in on it: the focus on the plant's cell, the eye 40 voxels off.
	view.set_focus(plant)
	var zoom := float(view.renderer.free_camera().get("zoom", 40.0))
	view.renderer.free_zoom(40.0 / maxf(zoom, 1.0))
	var settled := await frames_until(func():
		var c: Dictionary = view.renderer.free_camera()
		return c.has("drawn_zoom") and absf(float(c["drawn_zoom"]) - float(c["zoom"])) < 0.5 \
			and (c["drawn_focus"] as Vector3).distance_to(c["focus"] as Vector3) < 0.1, 60.0)
	check(settled >= 0, "fixture: the camera settles on the plant (%s)" % str(view.renderer.free_camera()))
	# The pick at the plant's pixel, re-aimed each frame (the camera may still be easing in):
	# its stand id, -1 none, -2 when the plant is off the picture.
	var stand_at := func() -> int:
		if not point_at(plant):
			return -2
		var d: Dictionary = view.free_pick()
		if d.get("at", Vector2i(-9, -9)) != Vector2i(view._screen_to_picture(view._mouse)):
			return -2
		return int(d.get("stand", -1))
	got = await frames_until(func(): return stand_at.call() >= 0, 60.0)
	check(got >= 0, "the placed umbrellafrond is drawn and picked at the still pointer (%s; %s; camera %s)" % [editor.status_label.text, str(view.free_pick()), str(view.renderer.free_camera())])
	if got < 0:
		await finish()
		return
	# The camera settled: the plant still picked a few frames on.
	var held := [0]
	var steady := await frames_until(func():
		held[0] = held[0] + 1 if stand_at.call() >= 0 else 0
		return held[0] >= 10, 10.0)
	check(steady >= 0, "fixture: the umbrellafrond stays picked for 10 frames before the removal (%s)" % str(view.free_pick()))
	var before := tick()
	editor.edit({"op": "life_remove", "id": id})
	var gone := await frames_until(func(): return stand_at.call() == -1, 10.0)
	check(gone >= 0 and gone <= FRAMES, "the removed plant leaves the pick within %d frames, the world paused (%d frames; %s)" % [FRAMES, gone, str(view.free_pick())])
	check(tick() == before, "no world step: the tick is %d before and %d after" % [before, tick()])
	editor.edit({"op": "undo"})
	var back := await frames_until(func(): return stand_at.call() >= 0, 10.0)
	check(back >= 0 and back <= FRAMES, "Undo brings it back within %d frames (%d frames; %s)" % [FRAMES, back, str(view.free_pick())])
	check(tick() == before, "no world step on undo either (tick %d)" % tick())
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
