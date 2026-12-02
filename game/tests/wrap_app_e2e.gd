extends SceneTree
## **WRAP-APP end to end on the 512² torus** (the app shell, its real session and renderer;
## never a window on the screen):
##
##   CUBARIUM_GODOT_GPU=0 scripts/hidden.sh scripts/run-game.sh --resolution 1920x1080 \
##       --script res://tests/wrap_app_e2e.gd -- --out DIR [--seed N] [--dig-s S] [--edit-s S]
##
## Founds `w512` from the new-world picker (one candidate), checks it opened in the free
## camera and that the fixed view is refused there (`free_only`; `set_free_camera(false)` keeps
## it free). Then, looking straight down, picks the top of corner column (0, 0) from beside it
## and from across the x seam, the z seam and the corner: each pick must name the same cell.
## Then lands colonists by the corner (the HUD's Spawn: the party with its store and
## provisions), designates a 6 × 6 dump by the landing in slices from two cells under the
## corner's top to three over it (uneven ground: each column takes loads in the slice over its
## own top; WRAP-APP-4: dug soil goes to a dump designation, never a store; with none the
## digger sets its loads down and the dig waits `no_store_room` for ever, as a player who digs
## without a dump would see), and digs the top of a 4 × 4 box straddling both seams
## (`box_payload` with the torus's z), each edit sent as the HUD sends it (`edit_send`, its
## reply within `--edit-s`, logged with how long it took and the loop's state), waits up to
## `--dig-s` wall seconds for the dig, and picks the
## corner again. Stills go to DIR/*.png and every check to DIR/e2e.log. Exits 0 only if every
## check passed. The stills are evidence for Wrysk, never a look decision.

const Dev := preload("res://ui/colony/colony_dev.gd")
const V := 0.125

var out := ""
var seed := "7"
var dig_s := 900.0
## How long an edit's reply may take: the app's own bound, a reply ticket's life
## (`cubarium_session::replies::KEEP`, 60 s).
var edit_s := 60.0
var main
var view
var failures := 0
var lines := PackedStringArray()


func say(s: String) -> void:
	print(s)
	lines.append(s)


func check(ok: bool, what: String) -> void:
	say(("PASS " if ok else "FAIL ") + what)
	if not ok:
		failures += 1


func _initialize() -> void:
	var args := OS.get_cmdline_user_args()
	for i in args.size() - 1:
		match args[i]:
			"--out": out = args[i + 1]
			"--seed": seed = args[i + 1]
			"--dig-s": dig_s = float(args[i + 1])
			"--edit-s": edit_s = float(args[i + 1])
	if out == "":
		out = OS.get_user_data_dir().path_join("wrap-app-e2e")
	DirAccess.make_dir_recursive_absolute(out)
	Engine.max_fps = 60
	run()


func frames(n: int) -> void:
	for i in n:
		await process_frame


## Wait until `f` holds, at most `timeout_s` wall seconds.
func until(f: Callable, timeout_s: float) -> bool:
	var t0 := Time.get_ticks_msec()
	while not f.call():
		if Time.get_ticks_msec() - t0 > timeout_s * 1000.0:
			return false
		await process_frame
	return true


## The loop's state, as `status()` reads it without waiting on the loop.
func loop_state() -> String:
	var st = main.session.status()
	if not (st is Dictionary):
		return str(st)
	return "tick %s, paused %s, stepped %s, step %.1f ms, feed %.1f ms, saving %s" % [str(st.get("tick")), str(st.get("paused")), str(st.get("stepped")), float(st.get("step_ms", 0.0)), float(st.get("feed_ms", 0.0)), str(st.get("saving"))]


## An edit as the app's HUD sends it: `edit_send`, its reply taken on a later frame, within
## `timeout_s`. Says when it went and how long the loop took to answer. The reply, or
## {"ok": false, "error": why} when none came (lost, or not within the bound).
func edit_timed(what: String, payload: Dictionary, timeout_s: float) -> Variant:
	say("%s sent (%s)" % [what, loop_state()])
	var ticket: int = main.session.edit_send(payload)
	var t0 := Time.get_ticks_msec()
	while Time.get_ticks_msec() - t0 < timeout_s * 1000.0:
		var r = main.session.take_reply(ticket)
		var state := str(r.get("state", "")) if r is Dictionary else ""
		if state == "ready":
			say("%s answered after %.1f s (%s)" % [what, (Time.get_ticks_msec() - t0) / 1000.0, loop_state()])
			return r.get("reply")
		if state == "lost":
			say("%s lost after %.1f s: %s (%s)" % [what, (Time.get_ticks_msec() - t0) / 1000.0, str(r.get("why")), loop_state()])
			return {"ok": false, "error": "lost: %s" % str(r.get("why"))}
		await process_frame
	say("%s: no answer within %.0f s (%s)" % [what, timeout_s, loop_state()])
	return {"ok": false, "error": "no answer within %.0f s" % timeout_s}


func still(name: String) -> void:
	await frames(20)
	var img: Image = view.capture(Vector2i(1920, 1080))
	var path := out.path_join(name + ".png")
	img.save_png(path)
	say("STILL " + path)


## The drawn camera landed where it was asked: the asked focus unchanged and its place in the
## newest shown frame (`world_screen`, through the drawn camera) still to a quarter pixel, for
## 20 process frames spanning at least 5 newly shown frames; at most 30 s.
func settle() -> void:
	var last = null
	var last_s := Vector2(-9, -9)
	var same := 0
	var shown0 := -1
	var t0 := Time.get_ticks_msec()
	while Time.get_ticks_msec() - t0 < 30000:
		await process_frame
		var f = view.free_focus()
		var s: Vector2 = view.world_screen(f) if f != null else Vector2(-1, -1)
		if f != null and last != null and s.x >= 0.0 and (f - last).length() < 1e-3 and s.distance_to(last_s) < 0.25:
			same += 1
		else:
			same = 0
			shown0 = view.frames_shown
		last = f
		last_s = s
		if same >= 20 and view.frames_shown - shown0 >= 5:
			return
	say("settle: not landed within 30 s")


## The pick under screen point `s` (the view's own coordinates), driven as the app drives it:
## the view hands its `_mouse` to the renderer as the pointer every frame (and clears the
## pointer when there is none, so a pointer set on the renderer directly is gone a frame
## later). The newest pick at that picture pixel with a cell, within 20 s; else the last pick
## at that pixel (a sky pick: no cell), or {} if none came.
func pick_screen(s: Vector2) -> Dictionary:
	var at := Vector2i(view._screen_to_picture(s))
	if at.x < 0:
		return {}
	var got := {}
	var t0 := Time.get_ticks_msec()
	while Time.get_ticks_msec() - t0 < 20000:
		view._mouse = s
		await process_frame
		var p: Dictionary = view.renderer.free_pick()
		if p.get("at") == at:
			got = p
			if p.has("cell"):
				break
	view._mouse = Vector2(-1, -1)
	return got


## The pick under voxel point `p` projected at its copy nearest the focus.
func pick_point(p: Vector3) -> Dictionary:
	var s: Vector2 = view.world_screen(p)
	if s.x < 0.0:
		return {}
	return await pick_screen(s)


func run() -> void:
	var saves_dir := OS.get_user_data_dir().path_join("wrap-app-e2e-saves")
	preload("res://ui/saves.gd").remove_tree(saves_dir)
	main = load("res://main.tscn").instantiate()
	main.saves_root = saves_dir
	main.settings_path = saves_dir + ".cfg"
	main.autoload = false
	main.quit_hook = func(): pass
	root.add_child(main)
	await frames(3)

	# The picker offers the square world plainly, and founds it.
	main._on_menu("new")
	await frames(2)
	main.picker.select("w512", "terrarium")  # the terrarium square; the stacked one is its default
	var entry = main.picker._selected_entry(main.picker.sizes, main.picker._size)
	check(entry != null and entry["id"] == "w512", "the picker offers w512 (%s: %s)" % [entry.get("label", "") if entry else "", entry.get("description", "") if entry else ""])
	check(main.picker.world_dimensions() == [512, 128, 512], "w512 is 512 × 128 × 512")
	main.picker._seed.text = seed
	var refused: String = main.picker.generate(1)
	check(refused == "", "a w512 candidate asked for (%s)" % refused)
	var t0 := Time.get_ticks_msec()
	check(await until(func(): return main.picker._pickable(0), 2400.0), "the candidate drawn (%.0f s)" % ((Time.get_ticks_msec() - t0) / 1000.0))
	var gen0 := int(main.session.status().get("generation", 0))
	main.picker._pick(0)
	t0 = Time.get_ticks_msec()
	view = main.world_view
	var opened: bool = await until(func(): return int(main.session.status().get("generation", 0)) > gen0 and view.frame_free and view.frames_shown > 5, 2400.0)
	check(opened, "the torus world founded and drawn (%.0f s)" % ((Time.get_ticks_msec() - t0) / 1000.0))
	var summary = main.session.query("summary", null)
	check(summary is Dictionary and str(summary.get("topology", "")) == "torus" and int(summary.get("depth", 0)) == 512, "the session says torus, 512 deep (%s)" % str(summary.get("topology", "") if summary is Dictionary else summary))

	# Free camera only.
	check(view.free_camera and view.frame_free, "it opened in the free camera")
	check(view.free_only(), "the renderer says free camera only")
	view.set_free_camera(false)
	await frames(30)
	check(view.free_camera and view.renderer.free_on() and view.frame_free, "the fixed view refused: still the free camera")
	await still("01-opened")

	# Picks from straight above: the top of corner column (0, 0) beside it, then across the
	# seams.
	main.session.pause()
	var r = view.renderer
	# CAM: the app opens in the free camera (Settings' Fixed Camera off); these picks steer it.
	if view.has_method("set_camera_locked"):
		check(not bool(r.free_camera().get("locked", true)), "it opened in the free camera")
		view.set_camera_locked(false)
		await frames(5)
	r.free_orbit(0.0, 90.0)
	view.set_focus(Vector3(0.5, 64.0, 0.5))
	await settle()
	# About 8 px a voxel at the focus.
	for k in 3:
		var a: Vector2 = view.world_screen(Vector3(0.5, 64.0, 0.5))
		var b: Vector2 = view.world_screen(Vector3(1.5, 64.0, 0.5))
		var px := (a - b).length() * float(view.raster_size.x) / maxf(view.size.x, 1.0)
		if px > 0.0:
			r.free_zoom(px / 8.0)
		await settle()
	var top := await pick_screen((view.size * 0.5).floor())
	check(top.has("cell"), "a pick at the picture's centre from straight above (%s; input %s)" % [str(top), str(view.input_enabled)])
	await still("02-pick-centre")
	if not top.has("cell"):
		return finish()
	var corner: Vector3i = top["cell"]
	say("corner cell %s (kind %s)" % [str(corner), str(top.get("kind"))])
	check(corner.x <= 1 and corner.z <= 1, "the centre ray lands on the corner's column")
	var head := Vector3(corner.x + 0.5, corner.y + 1.0, corner.z + 0.5)
	var sides := {
		"beside": Vector3(corner.x + 2.5, corner.y + 1.0, corner.z + 2.5),
		"across x": Vector3(510.5, corner.y + 1.0, corner.z + 1.5),
		"across z": Vector3(corner.x + 1.5, corner.y + 1.0, 510.5),
		"across the corner": Vector3(510.5, corner.y + 1.0, 510.5),
	}
	var n := 3
	for name in sides:
		view.set_focus(sides[name])
		await settle()
		var p := await pick_point(head)
		check(p.get("cell") == corner, "%s: the pick names %s (got %s)" % [name, str(corner), str(p.get("cell"))])
		await still("%02d-pick-%s" % [n, name.replace(" ", "-")])
		n += 1

	# A dig straddling both seams: colonists by the corner, a 4 × 4 top box from (510, 510)
	# to (1, 1).
	view.set_focus(Vector3(0.5, corner.y + 1.0, 0.5))
	r.free_orbit(0.0, -45.0)
	await settle()
	var land := [(corner.x + 3.5) * V, (corner.y + 1.0) * V, (corner.z + 3.5) * V]
	var spawned = await edit_timed("the landing", Dev.spawn_payload(land, 3), edit_s)
	check(spawned is Dictionary and spawned.get("ok", false), "colonists landed by the corner (%s)" % str(spawned))
	for dy in [-2, -1, 0, 1, 2, 3]:
		var y: int = corner.y + dy
		var dump := Dev.box_payload("dump", [corner.x + 7, y, corner.z + 7], [corner.x + 12, y, corner.z + 12], "slice", [0, 1, 0], 512, 512, true)
		dump["colony"]["instant"] = true
		var dumped = await edit_timed("the dump at y %d" % y, dump, edit_s)
		check(dumped is Dictionary and dumped.get("ok", false), "a dump slice at y %d by the landing (%s)" % [y, str(dumped)])
	var a := [510, corner.y, 510]
	var b := [1, corner.y, 1]
	var dig := Dev.box_payload("dig", a, b, "top", [0, 1, 0], 512, 512, true)
	dig["colony"]["instant"] = true
	say("dig payload %s" % JSON.stringify(dig))
	check(dig["colony"]["box"]["x"] == [510, 4] and dig["colony"]["box"]["z"] == [510, 4], "the box straddles both seams as one box")
	var reply = await edit_timed("the dig", dig, edit_s)
	check(reply is Dictionary and reply.get("ok", false), "the dig designated (%s)" % str(reply))
	var ids: Array = reply.get("ids", []) if reply is Dictionary else []
	await still("07-dig-designated")
	main.session.set_speed(4.0)
	main.session.resume()
	t0 = Time.get_ticks_msec()
	# Done only on a colony read that answered (a read that timed out is an `error`) with
	# every designated id in it done; no ids, nothing to finish.
	var done_fn := func() -> bool:
		var c = main.session.query("colony", null)
		if ids.is_empty() or not (c is Dictionary) or c.has("error"):
			return false
		var seen := 0
		for d in c.get("designations", []):
			if ids.has(int(d.get("id", -1))):
				seen += 1
		if seen < ids.size():
			return false
		for d in c.get("designations", []):
			if ids.has(int(d.get("id", -1))) and str(d.get("status", "")) != "done":
				return false
		return true
	var dug: bool = await until(done_fn, dig_s)
	var colony = main.session.query("colony", null)
	var rows := []
	if colony is Dictionary:
		for d in colony.get("designations", []):
			if ids.has(int(d.get("id", -1))):
				rows.append({"id": d.get("id"), "status": d.get("status"), "blocked": d.get("blocked"), "cells": d.get("cells")})
	say("dig rows %s" % JSON.stringify(rows))
	check(dug, "the dig across both seams completed (%.0f s wall)" % ((Time.get_ticks_msec() - t0) / 1000.0))
	await still("08-dig-after")
	main.session.pause()
	r.free_orbit(0.0, 45.0)
	view.set_focus(sides["across the corner"])
	await settle()
	var after := await pick_point(Vector3(corner.x + 0.5, corner.y, corner.z + 0.5))
	say("corner after the dig %s" % str(after.get("cell")))
	await still("09-pick-after-dig-across-the-corner")
	if dug:
		check(after.has("cell") and int(after["cell"].y) < corner.y, "the corner's top is lower after the dig")
	finish()


func finish() -> void:
	say("finished: %d failures" % failures)
	var f := FileAccess.open(out.path_join("e2e.log"), FileAccess.WRITE)
	if f:
		f.store_string("\n".join(lines) + "\n")
		f.close()
	quit(1 if failures > 0 else 0)
