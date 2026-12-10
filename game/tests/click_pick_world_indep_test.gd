extends SceneTree
## CLICK-TESTS, the renderer half: clicking an animal picks it (Wrysk 12-10, card 20261210-sym9h),
## against a founded world and the real render core (needs a graphics card; no window: headless
## Godot, the renderer draws off screen). Written from the requirements, not from the code or the
## worker's measurement (animal_pick_triage.gd).
##
##   XDG_DATA_HOME=<scratch> godot --headless --path game --script res://tests/click_pick_world_indep_test.gd
##
## Real time (no --fixed-fps; frames capped at 60 a second), as a player clicks. A bare world view
## over a founded seed-5 terrarium, paused, with one grazer placed in view; clicks go in through
## the viewport (`push_input`). The truth for a pixel is the render core's own settled pick there
## (the pointer rests on it until a pick of that very pixel comes back): what the player sees.
## - A1: press and release on the animal without moving picks it, the button held for no frame,
##   one frame, 0.1 s or 0.4 s; one click, one pick.
## - A2: the pointer resting on the animal, then moved to empty ground and clicked at once, picks
##   nothing (the ground); resting on the ground, moved to the animal and clicked at once, picks it.
## Prints PASS/FAIL lines; exits 0 only if all passed.

const View := preload("res://world/world_view.gd")
const CONFIG := "config/desktop/terrarium.toml"
const REPS := 3

var failures := 0
var session
var view
var received: Array[int] = []


func _initialize() -> void:
	Engine.max_fps = 60
	run.call_deferred()


func check(ok: bool, message: String) -> void:
	print(("PASS " if ok else "FAIL ") + message)
	if not ok:
		failures += 1


func frames(n: int) -> void:
	for i in n:
		await process_frame


## Real time: wait until `ready`, at most `seconds`.
func until(ready: Callable, seconds: float) -> bool:
	var end := Time.get_ticks_msec() + int(seconds * 1000.0)
	while Time.get_ticks_msec() < end:
		if ready.call():
			return true
		await process_frame
	return ready.call()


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


## The pointer rests at `at` until the render core's pick is of that pixel; that pick ({} if none
## came within 2 s).
func rest(at: Vector2) -> Dictionary:
	move(at)
	var px := Vector2i(view.picture_at(at))
	if await until(func(): return view.free_pick().get("at") == px, 2.0):
		return view.free_pick()
	return {}


## A click at `at` with the button held `hold` ("none": press and release in one frame; "frame":
## released the next frame; or seconds). `moved`: the pointer arrives at `at` with the press.
## The animals reported, collected for 1.5 s after the release.
func click(at: Vector2, hold, moved := false) -> Array[int]:
	received.clear()
	if moved:
		move(at)
	button(true, at)
	if hold is String and hold == "frame":
		await frames(1)
	elif not (hold is String):
		await create_timer(float(hold)).timeout
	button(false, at)
	var end := Time.get_ticks_msec() + 1500
	while Time.get_ticks_msec() < end:
		await process_frame
	return received.duplicate()


func place(lineage: String, columns: Array) -> int:
	for col in columns:
		var before := {}
		for row in session.query("animals", null):
			before[int(row.id)] = true
		var reply = session.edit({"op": "place_animal", "lineage": lineage, "at": {"x": col.x, "z": col.y}})
		if typeof(reply) != TYPE_DICTIONARY or not reply.get("ok", false):
			continue
		var found := [-1]
		if await until(func():
				for row in session.query("animals", null):
					if row.species == lineage and not before.has(int(row.id)):
						found[0] = int(row.id)
						return true
				return false, 3.0):
			return found[0]
	return -1


func settled_camera() -> bool:
	return await until(func():
		var c: Dictionary = view.renderer.free_camera()
		return c.has("drawn_focus") and Vector3(c.focus).distance_to(Vector3(c.drawn_focus)) < 0.05 \
				and absf(float(c.zoom) - float(c.drawn_zoom)) < 0.05 \
				and absf(angle_difference(deg_to_rad(c.yaw), deg_to_rad(c.drawn_yaw))) < 0.001 \
				and absf(float(c.pitch) - float(c.drawn_pitch)) < 0.05, 6.0)


## A pixel the core's settled pick calls the animal, near its drawn anchor.
func body_pixel(id: int) -> Vector2:
	var c: Vector2 = view.animal_screen(id)
	if c.x < 0.0:
		return Vector2(-1, -1)
	c = c.floor() + Vector2(0.5, 0.5)
	for d in [Vector2.ZERO, Vector2(0, -3), Vector2(0, 3), Vector2(-3, 0), Vector2(3, 0), Vector2(0, -6), Vector2(-5, -5), Vector2(5, -5)]:
		if int((await rest(c + d)).get("animal", -1)) == id:
			return c + d
	return Vector2(-1, -1)


## A terrain pixel at least 60 px from every drawn animal, whose settled pick names no animal.
func ground_pixel() -> Vector2:
	var rows: Array = session.query("animals", null)
	for fy in [0.75, 0.6, 0.85, 0.4]:
		for fx in [0.2, 0.8, 0.35, 0.65]:
			var at: Vector2 = (view.size * Vector2(fx, fy)).floor() + Vector2(0.5, 0.5)
			if rows.any(func(r):
					var s: Vector2 = view.animal_screen(int(r.id))
					return s.x >= 0.0 and at.distance_to(s) < 60.0):
				continue
			var p := await rest(at)
			if int(p.get("kind", 0)) == 1 and int(p.get("animal", -2)) == -1:
				return at
	return Vector2(-1, -1)


func run() -> void:
	var data := OS.get_environment("XDG_DATA_HOME")
	if data.is_empty() or data == OS.get_environment("HOME").path_join(".local/share") or not OS.get_user_data_dir().begins_with(data + "/"):
		printerr("A private XDG_DATA_HOME is required")
		quit(2)
		return
	root.size = Vector2i(800, 450)
	session = CubariumSession.new()
	var cfg := ProjectSettings.globalize_path("res://../" + CONFIG).simplify_path()
	check(session.generate_candidates({"config": cfg, "seed": "5"}, 1) == "", "fixture: a terrarium candidate asked for")
	var ok := await until(func(): return not session.candidates().is_empty() and session.candidates()[0].state in ["ready", "failed"], 60.0)
	var promoted := "not ready"
	if ok and session.candidates()[0].state == "ready":
		promoted = session.promote(0)
	ok = promoted == "" and await until(func(): return session.status().get("generation", 0) > 0, 45.0)
	check(ok, "fixture: the world founded (%s)" % promoted)
	if not ok:
		return finish()
	var id := await place("frondgrazer", [Vector2i(128, 24), Vector2i(120, 30), Vector2i(140, 30)])
	check(id >= 0, "fixture: a grazer placed above ground")
	if id < 0:
		return finish()
	session.pause()
	view = View.new()
	view.config_path = CONFIG
	view.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	root.add_child(view)
	view.animal_clicked.connect(func(a): received.append(a))
	view.set_free_camera(true)
	view.attach(session)
	ok = await until(func(): return view.frame_free and view.renderer.free_camera().has("drawn_zoom"), 80.0)
	check(ok, "fixture: the free camera draws the world")
	if not ok:
		return finish()
	view.renderer.free_set_perspective(true)
	var row: Dictionary = {}
	for r in session.query("animals", null):
		if int(r.id) == id:
			row = r
	view.set_focus(Vector3(row.x_m, row.y_m, row.z_m) / 0.125 + Vector3(0, 0.5, 0))
	view.renderer.free_zoom(24.0 / float(view.renderer.free_camera().zoom))
	await settled_camera()
	await frames(6)
	var body := await body_pixel(id)
	var ground := await ground_pixel()
	print("FIXTURE grazer %d: body pixel %s, ground pixel %s, view %s, picture %s" % [id, body, ground, view.size, view.raster_size])
	check(body.x >= 0.0, "fixture: a pixel the render core's pick calls the grazer")
	check(ground.x >= 0.0, "fixture: a pixel of empty ground")
	if body.x < 0.0 or ground.x < 0.0:
		return finish()

	# A1: on the animal, not moving, held for each length.
	for hold in ["none", "frame", 0.1, 0.4]:
		var got: Array = []
		for r in REPS:
			await rest(body)
			got.append(await click(body, hold))
		check(got.all(func(g): return g == [id]), "A1 a click on the animal held %s picks it, once, each time (%s, wanted [%d] x%d)" % [hold, got, id, REPS])

	# A2: a quick move then a click: the pick is of the release pixel.
	for hold in ["none", 0.1]:
		var to_ground: Array = []
		var to_body: Array = []
		for r in REPS:
			await rest(body)
			to_ground.append(await click(ground, hold, true))
			await rest(ground)
			to_body.append(await click(body, hold, true))
		check(to_ground.all(func(g): return g == [-1]), "A2 resting on the animal, moved to empty ground and clicked (held %s): no animal picked (%s)" % [hold, to_ground])
		check(to_body.all(func(g): return g == [id]), "A2 resting on the ground, moved to the animal and clicked (held %s): the animal picked (%s)" % [hold, to_body])
	view.detach()
	finish()


func finish() -> void:
	print("CLICK-PICK world independent test: %d failed" % failures)
	quit(1 if failures else 0)
