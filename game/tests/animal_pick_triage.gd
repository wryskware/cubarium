extends SceneTree
## Counts actual viewport clicks separately from the GPU probe used to locate the edge
## of a paused silhouette. Run through labd and hidden.sh with private XDG directories.

const View := preload("res://world/world_view.gd")
const CONFIG := "config/desktop/terrarium.toml"
const NO_REPLY := -2
var session
var view
var received: Array[int] = []
var counts := {}
var skipped := {}
var samples := 0
var required := ["paused", "running", "near", "far", "standing", "moving", "small", "large",
	"fine", "voxel", "centre", "edge", "orbit", "drone", "first turned frame", "empty ground",
	"settled tap", "quick move", "held press"]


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


func fail(why: String) -> void:
	printerr("SETUP FAILED ", why)
	quit(1)


func move(at: Vector2) -> void:
	var e := InputEventMouseMotion.new()
	e.position = at
	root.push_input(e, true)


func button(down: bool, at: Vector2) -> void:
	var e := InputEventMouseButton.new()
	e.button_index = MOUSE_BUTTON_LEFT
	e.button_mask = MOUSE_BUTTON_MASK_LEFT if down else 0
	e.pressed = down
	e.position = at
	root.push_input(e, true)


func probe(at: Vector2) -> Dictionary:
	move(at)
	var pixel := Vector2i(view.picture_at(at))
	if await until(func(): return view.free_pick().get("at") == pixel, 0.8):
		return view.free_pick()
	return {}


func skip(reason: String) -> void:
	skipped[reason] = skipped.get(reason, 0) + 1


func record(tags: Array, wanted: int, reply: int) -> void:
	samples += 1
	for tag in tags:
		var c: Vector2i = counts.get(tag, Vector2i.ZERO)
		counts[tag] = c + Vector2i(int(wanted == reply), 1)
	print("CLICK ", tags, " expected=", wanted, " received=", reply)


func trial(at: Vector2, id: int, held: bool, tags: Array) -> void:
	if not Rect2(Vector2.ZERO, view.size).grow(-1).has_point(at):
		skip("off screen")
		return
	received.clear()
	move(at)
	button(true, at)
	if held:
		await create_timer(0.12).timeout
	button(false, at)
	await until(func(): return not received.is_empty(), 1.2)
	record(tags, id, received[0] if received.size() == 1 else NO_REPLY)


func position(row: Dictionary) -> Vector3:
	return Vector3(row.x_m, row.y_m, row.z_m)


func animal(id: int) -> Dictionary:
	for row in session.query("animals", null):
		if int(row.id) == id:
			return row
	return {}


## The sample just inside the right boundary on a horizontal row of actual figure texels.
## Centre trials include every projected anchor, including ones with no direct body texel.
func edge(id: int) -> Vector2:
	var centre: Vector2 = view.animal_screen(id).floor() + Vector2(0.5, 0.5)
	for dy in [0, -3, 3, -8, 8]:
		var at := centre + Vector2(0, dy)
		var p := await probe(at)
		if p.get("kind") != 3 or p.get("animal") != id:
			continue
		for dx in range(1, 65):
			var q := await probe(at + Vector2(dx, 0))
			if q.is_empty():
				break
			if q.get("kind") != 3 or q.get("animal") != id:
				return at + Vector2(dx - 1, 0)
	return Vector2(-1, -1)


## Verify terrain and clearance from every projected anchor before the empty-ground control.
func ground(rows: Array) -> Vector2:
	for fy in [0.72, 0.6, 0.8, 0.55]:
		for fx in [0.22, 0.8, 0.37, 0.67]:
			var at: Vector2 = view.size * Vector2(fx, fy)
			var clear := true
			for row in rows:
				if at.distance_to(view.animal_screen(int(row.id))) < 32:
					clear = false
					break
			if clear and (await probe(at)).get("kind") == 1:
				return at
	return Vector2(-1, -1)


func toggle_drone() -> void:
	for down in [true, false]:
		var e := InputEventKey.new()
		e.keycode = KEY_V
		e.physical_keycode = KEY_V
		e.pressed = down
		root.push_input(e, true)


func scenario(row: Dictionary, size_label: String, fine: bool, near: bool, drone: bool) -> void:
	session.pause()
	if not await until(func(): return session.status().get("paused", false), 2):
		return skip("pause not acknowledged")
	if view.drone:
		toggle_drone()
	view.set_fine_enabled(fine)
	var id := int(row.id)
	row = animal(id)
	if row.is_empty():
		return skip("animal gone")
	view.set_focus(position(row) / 0.125)
	var cam: Dictionary = view.renderer.free_camera()
	var zoom := 26.0 if near else 90.0
	view.renderer.free_zoom(zoom / float(cam.zoom))
	if not await until(func(): return absf(view.renderer.free_camera().get("drawn_zoom", -1.0) - zoom) < 1.0, 3):
		return skip("zoom not reached")
	if drone:
		toggle_drone()
		if not view.drone:
			return skip("drone unavailable")
	var tags := [size_label, "fine" if fine else "voxel", "near" if near else "far", "drone" if drone else "orbit"]
	var fixed := tags + ["paused", "standing"]
	var centre: Vector2 = view.animal_screen(id)
	if not Rect2(Vector2.ZERO, view.size).grow(-10).has_point(centre):
		return skip("anchor off screen")
	await probe(centre)
	await trial(centre, id, false, fixed + ["centre", "settled tap"])
	await trial(centre, id, true, fixed + ["centre", "held press"])
	var rim := await edge(id)
	if rim.x >= 0:
		await trial(rim, id, false, fixed + ["edge", "quick move"])
	else:
		skip("no visible edge on sampled rows")
	var floor_at := await ground(session.query("animals", null))
	if floor_at.x >= 0:
		await trial(view.animal_screen(id), id, false, fixed + ["centre", "quick move"])
		await probe(view.animal_screen(id))
		await trial(floor_at, -1, false, ["empty ground", tags[1], tags[3]])
	else:
		skip("no clear ground")
	var yaw: float = view.renderer.free_camera().drawn_yaw
	view.renderer.free_orbit(5.0, 0.0)
	if await until(func(): return absf(view.renderer.free_camera().drawn_yaw - yaw) > 0.1, 2):
		await trial(view.animal_screen(id), id, false, fixed + ["centre", "first turned frame"])
	else:
		skip("no turned frame")
	session.resume()
	if not await until(func(): return not session.status().get("paused", true), 2):
		return skip("resume not acknowledged")
	for i in 3:
		var before := animal(id)
		await create_timer(0.2).timeout
		var after := animal(id)
		if before.is_empty() or after.is_empty() or before.age_s == after.age_s:
			skip("no fresh animal samples")
			continue
		var motion := "moving" if position(before).distance_to(position(after)) > 0.001 else "standing"
		await trial(view.animal_screen(id), id, i == 1, tags + ["running", motion, "centre"])


func run() -> void:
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
	session.pause()
	view = View.new()
	view.config_path = CONFIG
	view.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	root.add_child(view)
	view.animal_clicked.connect(func(id): received.append(id))
	view.set_free_camera(true)
	view.attach(session)
	if not await until(func(): return view.frame_free and view.renderer.free_camera().has("drawn_zoom"), 45):
		return fail("no free frame")
	view.renderer.free_set_perspective(true)
	var rows: Array = session.query("animals", null)
	for i in 2:
		var species := ["bellwing", "frondgrazer"][i] as String
		var target := {}
		for row in rows:
			if row.species == species or (species == "frondgrazer" and str(row.label).to_lower() == species):
				target = row
				break
		if target.is_empty():
			skip("no " + species)
			continue
		for fine in [false, true]:
			for near in [true, false]:
				await scenario(target, "small" if i == 0 else "large", fine, near, (i == 0) == near)
	var covered := 0
	for label in required:
		var c: Vector2i = counts.get(label, Vector2i.ZERO)
		print("RATE %s %d/%d" % [label, c.x, c.y])
		covered += int(c.y > 0)
	print("COVERAGE %d/%d groups, %d clicks, skips %s" % [covered, required.size(), samples, skipped])
	view.detach()
	quit(0 if covered == required.size() else 1)
