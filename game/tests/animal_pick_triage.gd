extends SceneTree
## PICK-MEASURE: how often a left click through the view's real input path picks what is under
## it, per case. A founded seed-5 terrarium with a small flyer (bellwing) and a large grazer
## (frondgrazer) placed by world edits, since the founding itself has only burrow colonies.
## Each paused click's expectation is the renderer's own settled pick of that pixel (the body
## or empty ground the player sees there); running clicks expect the animal aimed at.
## Run through labd and hidden.sh with private XDG directories (scratch pick-check.sh).

const View := preload("res://world/world_view.gd")
const CONFIG := "config/desktop/terrarium.toml"
const NO_REPLY := -2
## A human click: the button is down for about six frames.
const HUMAN_HOLD_S := 0.1
const HELD_S := 0.4
const REPS := 3
var session
var view
var received: Array[int] = []
var counts := {}
var skipped := {}
var notes := {}
var samples := 0
var started := 0
var required := ["paused", "running", "near", "far", "standing", "moving", "small", "large",
	"fine", "voxel", "centre", "edge", "orbit", "drone", "turned, pointer still",
	"turned, then aimed", "empty ground", "settled tap", "instant tap", "quick move",
	"held press"]


func _initialize() -> void:
	Engine.max_fps = 60
	run.call_deferred()


func until(check: Callable, seconds: float) -> bool:
	var end := Time.get_ticks_msec() + int(seconds * 1000)
	while not check.call():
		if Time.get_ticks_msec() >= end:
			return false
		await process_frame
	return true


func frames(n: int) -> void:
	for i in n:
		await process_frame


func fail(why: String) -> void:
	printerr("SETUP FAILED ", why)
	quit(1)


func move(at: Vector2) -> void:
	var e := InputEventMouseMotion.new()
	e.position = at
	e.global_position = at
	root.push_input(e, true)


func button(down: bool, at: Vector2) -> void:
	var e := InputEventMouseButton.new()
	e.button_index = MOUSE_BUTTON_LEFT
	e.button_mask = MOUSE_BUTTON_MASK_LEFT if down else 0
	e.pressed = down
	e.position = at
	e.global_position = at
	root.push_input(e, true)


## The settled pick at `at`: the pointer goes there and waits for a pick of that very pixel.
## `fresh`: first make the renderer pick somewhere else, so the answer cannot be an old one.
func probe(at: Vector2, fresh := false, away := Vector2(-1, -1)) -> Dictionary:
	if fresh:
		var off: Vector2 = away if away.x >= 0.0 else Vector2(8, 8)
		move(off)
		var opx := Vector2i(view.picture_at(off))
		await until(func(): return view.free_pick().get("at") == opx, 0.8)
	move(at)
	var pixel := Vector2i(view.picture_at(at))
	if await until(func(): return view.free_pick().get("at") == pixel, 0.8):
		return view.free_pick()
	return {}


func skip(reason: String) -> void:
	skipped[reason] = skipped.get(reason, 0) + 1


func note(what: String) -> void:
	notes[what] = notes.get(what, 0) + 1


## A hit is the reply that names `wanted`; counts carry [hits, clicks, no replies].
func record(tags: Array, wanted: int, reply: int) -> void:
	samples += 1
	for tag in tags:
		var c: Vector3i = counts.get(tag, Vector3i.ZERO)
		counts[tag] = c + Vector3i(int(wanted == reply), 1, int(reply == NO_REPLY))
	print("CLICK ", tags, " expected=", wanted, " received=", reply)


## A click at `at` through the viewport's input. `hold`: seconds the button stays down (0: the
## release comes in the same frame as the press). `moved`: the pointer arrives with the press.
func click(at: Vector2, hold: float, moved := true) -> int:
	received.clear()
	if moved:
		move(at)
	button(true, at)
	if hold > 0.0:
		await create_timer(hold).timeout
	button(false, at)
	await until(func(): return not received.is_empty(), 1.5)
	return received[0] if received.size() == 1 else NO_REPLY


func position(row: Dictionary) -> Vector3:
	return Vector3(row.x_m, row.y_m, row.z_m)


func animal(id: int) -> Dictionary:
	for row in session.query("animals", null):
		if int(row.id) == id:
			return row
	return {}


func on_view(at: Vector2, margin := 4.0) -> bool:
	return Rect2(Vector2.ZERO, view.size).grow(-margin).has_point(at)


## The anchor, or the nearest sampled pixel round it whose settled pick is the animal.
func body_pixel(id: int) -> Vector2:
	var c: Vector2 = view.animal_screen(id)
	if not on_view(c, 10):
		return Vector2(-1, -1)
	c = c.floor() + Vector2(0.5, 0.5)
	for d in [Vector2.ZERO, Vector2(0, -2), Vector2(0, 2), Vector2(-2, 0), Vector2(2, 0),
			Vector2(0, -4), Vector2(0, 4), Vector2(0, -7), Vector2(-4, -4), Vector2(4, -4)]:
		var p := await probe(c + d)
		if p.get("animal", -1) == id:
			if d != Vector2.ZERO:
				note("anchor off its body, a nearby pixel used")
			return c + d
	note("no body pixel near the anchor")
	return Vector2(-1, -1)


## The last body pixel on the row through `at`, going right.
func rim(at: Vector2, id: int) -> Vector2:
	var last := at
	for dx in range(2, 80, 2):
		var q := await probe(at + Vector2(dx, 0))
		if q.is_empty():
			return Vector2(-1, -1)
		if q.get("animal", -1) != id:
			break
		last = at + Vector2(dx, 0)
	if (await probe(last + Vector2(1, 0))).get("animal", -1) == id:
		last += Vector2(1, 0)
	return last if last != at else Vector2(-1, -1)


## A terrain pixel at least 40 px from every drawn animal, whose settled pick names none.
func ground() -> Vector2:
	var rows: Array = session.query("animals", null)
	for fy in [0.72, 0.6, 0.8, 0.4]:
		for fx in [0.2, 0.8, 0.35, 0.65]:
			var at: Vector2 = (view.size * Vector2(fx, fy)).floor() + Vector2(0.5, 0.5)
			var clear := true
			for row in rows:
				var s: Vector2 = view.animal_screen(int(row.id))
				if s.x >= 0.0 and at.distance_to(s) < 40:
					clear = false
					break
			if not clear:
				continue
			var p := await probe(at)
			if p.get("kind", 0) == 1 and p.get("animal", -1) == -1:
				return at
	return Vector2(-1, -1)


## Wait until the drawn camera has stood still for a few frames.
func settle_camera(seconds := 3.0) -> bool:
	var still := 0
	var key = view.shown_camera_key()
	var end := Time.get_ticks_msec() + int(seconds * 1000)
	while Time.get_ticks_msec() < end:
		await process_frame
		var now = view.shown_camera_key()
		still = still + 1 if now == key and now != null else 0
		key = now
		if still >= 4:
			return true
	return false


## One paused click of `kind` at body or ground pixel `at` whose settled pick is `wanted`.
func paused_click(kind: String, at: Vector2, wanted: int, tags: Array, g: Vector2) -> void:
	match kind:
		"settled tap":
			await probe(at)
			record(tags + ["settled tap"], wanted, await click(at, HUMAN_HOLD_S, false))
		"instant tap":
			await probe(at)
			record(tags + ["instant tap"], wanted, await click(at, 0.0, false))
		"held press":
			await probe(at)
			record(tags + ["held press"], wanted, await click(at, HELD_S, false))
		"quick move":
			# Settled elsewhere, the pointer arrives with the press.
			var from := g if wanted >= 0 else Vector2(8, 8)
			await probe(from)
			record(tags + ["quick move"], wanted, await click(at, 0.0, true))
		"quick move, human":
			var from := g if wanted >= 0 else Vector2(8, 8)
			await probe(from)
			record(tags + ["quick move", "quick move, human"], wanted, await click(at, HUMAN_HOLD_S, true))


## A turn of the camera, then at once a click: at the pointer's unmoved pixel, or at the
## animal where the newest frame draws it. Both expectations are the settled pick afterwards.
func turned_clicks(id: int, at: Vector2, g: Vector2, tags: Array, turn: float) -> void:
	for aimed in [false, true, false, true, false, true]:
		await probe(at)
		var target: float = view.renderer.free_camera().get("yaw", 0.0) + 12.0 * turn
		view.renderer.free_orbit(12.0 * turn, 0.0)
		if not await until(func(): return absf(wrapf(view.renderer.free_camera().get("drawn_yaw", 0.0) - target, -180.0, 180.0)) < 0.05, 3):
			skip("turn not drawn")
			continue
		var p := at
		if aimed:
			p = view.animal_screen(id)
			if not on_view(p, 10):
				skip("turned off screen")
				continue
		var reply := await click(p, 0.0, aimed)
		await settle_camera(1.0)
		var truth: int = (await probe(p, true, g)).get("animal", NO_REPLY)
		var label := "turned, then aimed" if aimed else "turned, pointer still"
		record(tags + [label], truth, reply)
		turn = -turn


func scenario(id: int, size_label: String, fine: bool, near: bool, drone: bool) -> void:
	session.pause()
	if not await until(func(): return session.status().get("paused", false), 2):
		return skip("pause not acknowledged")
	view.set_drone(false)
	view.set_fine_enabled(fine)
	var row := animal(id)
	if row.is_empty():
		return skip("animal gone")
	view.set_focus(position(row) / 0.125 + Vector3(0, 0.5, 0))
	var cam: Dictionary = view.renderer.free_camera()
	var zoom := 24.0 if near else 80.0
	view.renderer.free_zoom(zoom / float(cam.zoom))
	if not await until(func(): return absf(view.renderer.free_camera().get("drawn_zoom", -1.0) - zoom) < 1.0, 6):
		return skip("zoom not reached")
	if drone and not view.set_drone(true):
		return skip("drone refused")
	await settle_camera()
	await frames(6)
	var tags := [size_label, "fine" if fine else "voxel", "near" if near else "far", "drone" if drone else "orbit"]
	var paused := tags + ["paused", "standing"]
	var c := await body_pixel(id)
	if c.x < 0:
		return skip("no body pixel")
	var g := await ground()
	if g.x < 0:
		skip("no clear ground")
	var edge := await rim(c, id)
	print("SCENARIO ", tags, " centre=", c, " rim=", edge, " ground=", g, " t=", (Time.get_ticks_msec() - started) / 1000.0)
	for r in REPS:
		for kind in ["settled tap", "instant tap", "held press", "quick move", "quick move, human"]:
			if kind.begins_with("quick move") and g.x < 0:
				continue
			await paused_click(kind, c, id, paused + ["centre"], g)
		if edge.x >= 0:
			var want: int = (await probe(edge)).get("animal", -1)
			await paused_click("settled tap" if r != 1 else "quick move, human", edge, want, paused + ["edge"], g)
		if g.x >= 0:
			await paused_click("settled tap" if r != 1 else "quick move, human", g, -1, ["empty ground", "paused"] + tags, g)
	await turned_clicks(id, edge if edge.x >= 0 else c, g, paused, 1.0)
	await settle_camera()
	session.resume()
	session.command("speed 4")
	if not await until(func(): return not session.status().get("paused", true), 2):
		return skip("resume not acknowledged")
	for i in 8:
		var before := animal(id)
		await create_timer(0.2).timeout
		var after := animal(id)
		if before.is_empty() or after.is_empty():
			skip("animal gone while running")
			continue
		var motion := "moving" if position(before).distance_to(position(after)) > 0.005 else "standing"
		var at: Vector2 = view.animal_screen(id)
		if not on_view(at, 10):
			skip("running animal off screen")
			continue
		# Aim at a pixel the renderer's own pick calls the body, as a player aims at what they see.
		var aimed := false
		for d in [Vector2.ZERO, Vector2(0, -4), Vector2(0, -7), Vector2(0, 4), Vector2(-4, 0), Vector2(4, 0)]:
			if (await probe(at + d)).get("animal", -1) == id:
				at += d
				aimed = true
				break
		if not aimed:
			skip("running: no body pixel near the anchor")
			continue
		var reply := await click(at, HUMAN_HOLD_S if i % 2 == 0 else 0.0, false)
		record(tags + ["running", motion, "centre", "settled tap" if i % 2 == 0 else "instant tap"], id, reply)


func place(lineage: String, columns: Array) -> int:
	for col in columns:
		var before := {}
		for row in session.query("animals", null):
			before[int(row.id)] = true
		var reply = session.edit({"op": "place_animal", "lineage": lineage, "at": {"x": col.x, "z": col.y}})
		if typeof(reply) != TYPE_DICTIONARY or not reply.get("ok", false):
			print("PLACE ", lineage, " at ", col, " refused: ", reply)
			continue
		var found := [-1]
		if await until(func():
				for row in session.query("animals", null):
					if row.species == lineage and not before.has(int(row.id)):
						found[0] = int(row.id)
						return true
				return false, 3):
			print("PLACE ", lineage, " id=", found[0], " at ", col)
			return found[0]
	return -1


func run() -> void:
	started = Time.get_ticks_msec()
	var data := OS.get_environment("XDG_DATA_HOME")
	if data.is_empty() or data == OS.get_environment("HOME").path_join(".local/share") or not OS.get_user_data_dir().begins_with(data + "/"):
		return fail("private XDG_DATA_HOME required")
	root.size = Vector2i(640, 360)
	session = CubariumSession.new()
	var cfg := ProjectSettings.globalize_path("res://../" + CONFIG).simplify_path()
	var error: String = session.generate_candidates({"config": cfg, "seed": "5"}, 1)
	if error != "":
		return fail(error)
	if not await until(func(): return not session.candidates().is_empty() and session.candidates()[0].state == "ready", 30):
		return fail("candidate unavailable")
	error = session.promote(0)
	if error != "" or not await until(func(): return session.status().get("generation", 0) > 0, 45):
		return fail("founding %s %s" % [error, session.founding()])
	var large := await place("frondgrazer", [Vector2i(128, 24), Vector2i(120, 30), Vector2i(140, 30)])
	var small := await place("bellwing", [Vector2i(112, 24), Vector2i(144, 24), Vector2i(128, 40)])
	session.pause()
	view = View.new()
	view.config_path = CONFIG
	view.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	root.add_child(view)
	view.animal_clicked.connect(func(id): received.append(id))
	view.set_free_camera(true)
	view.attach(session)
	if not await until(func(): return view.frame_free and view.renderer.free_camera().has("drawn_zoom"), 90):
		return fail("no free frame")
	view.renderer.free_set_perspective(true)
	print("READY t=", (Time.get_ticks_msec() - started) / 1000.0, " small=", small, " large=", large)
	for pair in [[small, "small"], [large, "large"]]:
		if pair[0] < 0:
			skip("no " + pair[1] + " animal placed")
			continue
		for fine in [true, false]:
			for near in [true, false]:
				await scenario(pair[0], pair[1], fine, near, near != fine)
	var covered := 0
	for label in required + ["quick move, human"]:
		var c: Vector3i = counts.get(label, Vector3i.ZERO)
		print("RATE %s %d/%d (no reply %d)" % [label, c.x, c.y, c.z])
		covered += int(c.y > 0 and required.has(label))
	print("NOTES ", notes)
	print("COVERAGE %d/%d groups, %d clicks, skips %s, t=%.1f s" % [covered, required.size(), samples, skipped, (Time.get_ticks_msec() - started) / 1000.0])
	view.detach()
	quit(0 if covered == required.size() else 1)
