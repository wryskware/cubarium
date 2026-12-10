extends SceneTree
## CLICK-TESTS: an independent pass on "a click only picks" (Wrysk 12-10, card 20261210-49sdw) and
## on the click rules of "clicking an animal picks it" (card 20261210-sym9h) that need no real
## picture: the real shell (main.tscn) in colony mode, with a session and a renderer double at the
## engine boundary. Clicks and keys go in through the viewport (`push_input`), as a player's do.
## Written from the requirements, not from the code or the worker's own tests.
##
##   godot --headless --fixed-fps 60 --path game --script res://tests/click_follow_indep_test.gd -- DIR
##
## DIR: an empty scratch directory (settings and saves go there). `--fixed-fps 60`: each frame is
## 1/60 s, so "about a second" is about 60 frames.
##
## The renderer double answers the pick like the render core does: one frame behind the pointer
## it was given, with the picture pixel the answer is for (`at`); animals are rectangles in the
## picture (960 x 540 under a 1920 x 1080 view). It can be told to stop answering.
## What it protects (the brief's numbering):
## A3 a drag pans, picks nothing, keeps an open panel open (also a drag that comes back to its press);
## A4 no answer within about a second: nothing picked, nothing late, the pointer free, a later click
##    works; an answer half a second late is still honoured;
## A5 a colony tool that takes the click: no animal picked;
## A6 a click on empty ground closes the panel;
## B1 a world click opens and highlights, the camera does not move and does not follow;
## B2 the Follow button (a real click) and F start and stop following; lit exactly while the camera
##    follows the panel's animal; the button's click does not reach the world;
## B3 a drag pan, a key pan, closing the panel, the animal dying, picking another: each stops it;
## B4 F does nothing under the menu, a full-screen page, a dialog, in a text field, in the drone view;
## B5 the rail's row, a log line, Show in world and the Colonists tab's Follow still follow;
## B6 at 1920x1080 and 1280x720 the panel and both buttons are on screen and overlap no HUD frame.
## Prints PASS/FAIL lines and the engine errors logged; exits 0 only if all passed.

const Main := preload("res://main.tscn")
const Indep := preload("res://tests/drone_screen_indep_test.gd")
const FIXTURES := "res://tests/colony_fixtures/"

var failures := 0
var main
var view
var session
var renderer
var errors := Indep.ErrorLog.new()
## Every animal the world view reported clicked, in order.
var clicked: Array[int] = []


## An in-memory session: the drone test's double (animals by id, the colony's reply, a clock and a
## pause), with `query` untyped so that the list of animals is an array, as the real session's is.
class Session extends RefCounted:
	var generation := 0
	var loaded_home := ""
	var paused := false
	var speed := 1.0
	var colonists := 0
	var animals := {}
	var colony_reply := {}
	var edits: Array = []
	var notices: Array[Dictionary] = []
	var _replies := {}
	var _ticket := 100

	func status() -> Dictionary:
		return {"running": generation > 0, "generation": generation, "paused": paused, "speed": speed,
			"view_held": false}

	func home() -> String:
		return loaded_home

	func load_with_home(_slot: String, next_home: String) -> void:
		loaded_home = next_home
		generation += 1
		notices.append({"kind": "loaded"})

	func autosave() -> String:
		return ""

	func take_notices() -> Array:
		var out := notices.duplicate()
		notices.clear()
		return out

	func take_save_notices() -> Array:
		return []

	func pause() -> void:
		paused = true

	func resume() -> void:
		paused = false

	func set_speed(x: float) -> void:
		speed = x

	func tick_costs() -> Dictionary:
		return {"stepped": 0, "step_ns": 0, "worst_ms": 0.0}

	func query(kind: String, args):
		match kind:
			"animal":
				var id := int(args.get("id", -1)) if args is Dictionary else -1
				return {"animal": animals[id].duplicate()} if animals.has(id) else {"error": "no animal %d" % id}
			"animals":
				var out := []
				for id in animals:
					out.append(animals[id].duplicate())
				return out
			"clock":
				return {"day": 3, "hour": 6.4, "year": {"number": 0, "phase": 0.25}, "year_days": 40.0,
					"dry_season": false, "season": {"state": "wet", "cycle": 1, "days_in": 2.5, "days_long": 12.0}}
			"environment":
				return {"rain": "none", "rain_mm_per_h": 0.0, "temperature_c": 24.3, "rh": 0.5,
					"cloud_cover": 0.2, "fog": 0.0, "front_depth_c": null}
			"populations":
				return {"animals": [{"species": "colonist", "alive": colonists}]}
		return {"animals": []}

	func query_send(kind: String, _args) -> int:
		_ticket += 1
		_replies[_ticket] = colony_reply.duplicate(true) if kind == "colony" else {"ready": false}
		return _ticket

	func edit_send(p: Dictionary) -> int:
		edits.append(p.duplicate(true))
		_ticket += 1
		_replies[_ticket] = {"ok": true, "id": 70, "count": 1, "error": null, "ids": [70]}
		return _ticket

	func edit(p) -> Dictionary:
		edits.append(p)
		return {"ok": true, "id": 70, "count": 1, "error": null, "ids": [70]}

	func take_reply(ticket: int) -> Dictionary:
		if _replies.has(ticket):
			var r = _replies[ticket]
			_replies.erase(ticket)
			return {"state": "ready", "reply": r}
		return {"state": "lost", "why": "unknown ticket"}

	func close() -> void:
		generation = 0


## A copy of dev_panel_test.gd's RendererDouble with the session untyped (that double types it
## as its own session class, whose `query` cannot list animals as an array).
class BaseRenderer:
	extends RefCounted
	var live
	var generation_drawn := -1
	var free := false
	var locked := false
	var calls: Array = []
	var motion := {"movement": "smooth", "subpixel": true}
	var sun := "map"
	var aa := "smooth"
	var scale := 100
	var vines := true
	var counted := 0
	## DEV-ROWS: the presentation options, as a config gives them (the double's own values,
	## not the defaults: the panel must show what the renderer says, whatever it is).
	var options := {"render.rock_look": "slate", "render.rock_strata": "none", "render.rock.cap": 0.4,
		"render.rock.grain": 0.28, "render.rock.flecks": 0.125, "render.rock.strata": 0.5,
		"render.meadow.strength_calm": 0.4, "render.meadow.strength_breezy": 1.0,
		"render.meadow.strength_lively": 2.0, "render.meadow.sheen": 0.8, "render.meadow.cover_looks": true,
		"light.torus_haze_enabled": true, "light.torus_haze_start_worlds": 1.25, "light.horizon": "curve",
		"light.horizon_distance_m": 96.0, "drape.cords": false,
		"render.fine.colonist_bodies": true}
	var cap := 60.0
	var buildings := true
	var hdr := {"enabled": false, "paper_white_nits": 200.0, "peak_nits": 1000.0}

	func attach(session) -> void:
		live = session

	func detach() -> void:
		live = null

	func take_frame():
		var generation: int = live.generation if live != null else 0
		if generation == 0 or generation_drawn == generation:
			return null
		generation_drawn = generation
		return {"width": 2, "height": 2, "rgba": PackedByteArray([0, 0, 0, 255,
			0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255]),
			"view_x": 0, "generation": generation, "tick": 0, "free": free}

	func set_still_lighting(_tier: String) -> String:
		return ""

	func set_core_only(_on: bool) -> void:
		pass

	func free_only() -> bool:
		return false

	func set_free(on: bool) -> void:
		free = on

	func free_set_locked(on: bool) -> void:
		locked = on
		calls.append(["free_set_locked", on])

	func free_set_size(_size: Vector2i) -> void:
		pass

	func free_set_pointer(_at: Vector2, _radius: float) -> void:
		pass

	func free_set_stream(value: String) -> void:
		calls.append(["free_set_stream", value])

	func free_set_water(value: String) -> String:
		calls.append(["free_set_water", value])
		return ""

	func free_camera() -> Dictionary:
		return {"locked": locked, "side": 0, "top": false}

	func free_follow(_id: int) -> void:
		pass

	func free_reset() -> void:
		pass

	func free_pan_begin(_at: Vector2) -> void:
		pass

	func free_pan_to(_at: Vector2) -> void:
		pass

	func free_pan_end() -> void:
		pass

	func free_orbit(_yaw: float, _pitch: float) -> void:
		pass

	func free_pan_views(_right: float, _forward: float) -> void:
		pass

	func free_pick() -> Dictionary:
		return {"animal": -1}

	func set_camera(_zoom: float, _center: Vector2, _size: Vector2i) -> void:
		pass

	func pick(_x: int, _y: int, _radius: float) -> int:
		return -1

	func set_animal_motion(movement: String, subpixel: bool, _startup := false) -> String:
		motion = {"movement": movement, "subpixel": subpixel}
		calls.append(["set_animal_motion", movement, subpixel])
		return ""

	func animal_motion() -> Dictionary:
		return motion

	func set_particle_level(level: String) -> String:
		calls.append(["set_particle_level", level])
		return ""

	func particle_level() -> String:
		return "off"

	func set_fine_enabled(on: bool) -> void:
		calls.append(["set_fine_enabled", on])

	func fine_enabled() -> bool:
		return false

	func set_fine_detail(detail: String) -> void:
		calls.append(["set_fine_detail", detail])

	func fine_detail() -> String:
		return "normal"

	func set_fine_animal_draw(draw: String) -> void:
		calls.append(["set_fine_animal_draw", draw])

	func fine_animal_draw() -> String:
		return "skin"

	func set_sun_shadows(choice: String) -> void:
		sun = choice
		calls.append(["set_sun_shadows", choice])

	func sun_shadows() -> String:
		return sun

	func set_antialiasing(choice: String) -> void:
		aa = choice
		calls.append(["set_antialiasing", choice])

	func antialiasing() -> String:
		return aa

	func set_render_scale(percent: int) -> void:
		scale = percent
		calls.append(["set_render_scale", percent])

	func render_scale() -> int:
		return scale

	func set_vine_fine(on: bool) -> void:
		vines = on
		calls.append(["set_vine_fine", on])

	func vine_fine() -> bool:
		return vines

	func set_plan_view(_on: bool) -> void:
		pass

	func set_render_option(key: String, value) -> String:
		calls.append(["set_render_option", key, value])
		if not options.has(key):
			return "the presentation config has no option \"%s\"" % key
		options[key] = value
		return ""

	func render_option(key: String):
		return options.get(key)

	func set_frame_cap(fps: float) -> void:
		cap = fps
		calls.append(["set_frame_cap", fps])

	func frame_cap() -> float:
		return cap

	func free_set_edges(value: String) -> String:
		calls.append(["free_set_edges", value])
		return ""

	func free_set_primary(value: String) -> String:
		calls.append(["free_set_primary", value])
		return ""

	func free_set_sync(value: bool) -> void:
		calls.append(["free_set_sync", value])

	func set_buildings_enabled(on: bool) -> void:
		buildings = on
		calls.append(["set_buildings_enabled", on])

	func buildings_enabled() -> bool:
		return buildings

	func set_hdr_output(enabled: bool, paper_white_nits: float, peak_nits: float) -> void:
		hdr = {"enabled": enabled, "paper_white_nits": paper_white_nits, "peak_nits": peak_nits}
		calls.append(["set_hdr_output", enabled, paper_white_nits, peak_nits])

	func hdr_output() -> Dictionary:
		return hdr.duplicate()

	func stats() -> Dictionary:
		counted += 1
		return {"free_frames": counted * 30, "frames": counted * 30, "gpu_ms": counted * 30 * 4.0}


## The drone test's renderer (drone_screen_indep_test.gd), on the copy above: a 960 x 540
## picture, a flying camera, bodies' bounds.
class DroneRenderer extends BaseRenderer:
	var drone_on := false
	var yaw := 0.0
	var pitch := 10.0
	var height := 52.0
	var bounds := {}
	var under := -1
	var flown: Array[Vector3] = []
	var picture := Vector2i(960, 540)
	var highlight := -1
	var fresh := 0
	var _rgba := PackedByteArray()

	func take_frame():
		var generation: int = live.generation if live != null else 0
		if generation == 0 or (generation_drawn == generation and fresh <= 0):
			return null
		generation_drawn = generation
		fresh = maxi(0, fresh - 1)
		if _rgba.size() != picture.x * picture.y * 4:
			_rgba.resize(picture.x * picture.y * 4)
			_rgba.fill(0)
		return {"width": picture.x, "height": picture.y, "rgba": _rgba, "view_x": 0,
			"generation": generation, "tick": 0, "free": true}

	func free_only() -> bool:
		return true

	func free_set_drone(on: bool) -> bool:
		drone_on = on
		return true

	func free_drone() -> bool:
		return drone_on

	func free_reset() -> void:
		drone_on = false

	func free_camera() -> Dictionary:
		var focus := Vector3(100, 40, 100)
		return {"focus": focus, "yaw": yaw, "pitch": pitch, "zoom": 48.0, "perspective": true,
			"slice": -1, "locked": locked, "side": -1, "top": false, "drone": drone_on,
			"drawn_zoom": 48.0, "drawn_yaw": yaw, "drawn_pitch": pitch, "drawn_focus": focus}

	func free_drone_height() -> float:
		return height

	func free_fly(right: float, up: float, forward: float) -> void:
		flown.append(Vector3(right, up, forward))

	func free_orbit(dyaw: float, dpitch: float) -> void:
		yaw = fposmod(yaw + dyaw, 360.0)
		pitch += dpitch

	func free_animal_bounds(id: int) -> Rect2:
		return bounds.get(id, Rect2())

	func free_animal_screen(id: int) -> Vector2:
		var b: Rect2 = bounds.get(id, Rect2())
		return b.get_center() if b.has_area() else Vector2(-1, -1)

	func free_pick() -> Dictionary:
		return {"animal": under, "cell": Vector3i(100, 30, 100), "sky": false, "stand": -1,
			"face": 1, "kind": 1, "material": 1, "depth": 20.0}

	func set_highlight(id: int) -> void:
		highlight = id


## The drone renderer, picking as the render core does: the answer is for the pointer it
## was given the call before (a frame behind), carries that pixel as `at`, and names the animal
## whose picture rectangle holds it. Every call that moves the camera is recorded.
class PickRenderer extends DroneRenderer:
	var rects := {}
	var answering := true
	var pointer := Vector2(-1, -1)
	var reply := {}
	var followed := -1
	var follow_calls: Array[int] = []
	var moves: Array[String] = []

	func free_set_pointer(at: Vector2, _radius: float) -> void:
		if answering:
			reply = pick_of(pointer)
		pointer = at

	func pick_of(p: Vector2) -> Dictionary:
		if p.x < 0.0 or p.y < 0.0:
			return {}
		var px := Vector2i(p)
		var id := -1
		for k in rects:
			if (rects[k] as Rect2).has_point(Vector2(px)):
				id = int(k)
		return {"at": px, "animal": id, "cell": Vector3i(px.x, 30, px.y), "sky": false, "stand": -1,
			"face": 1, "kind": 1, "material": 1, "depth": 20.0}

	func free_pick() -> Dictionary:
		return reply

	func free_animal_bounds(id: int) -> Rect2:
		return rects.get(id, Rect2())

	func free_animal_screen(id: int) -> Vector2:
		var b: Rect2 = rects.get(id, Rect2())
		return b.get_center() if b.has_area() else Vector2(-1, -1)

	func free_follow(id: int) -> void:
		followed = id
		follow_calls.append(id)

	# A pan's grab and let go (free_pan_begin / free_pan_end) move nothing: only these do.
	func free_pan_to(_at: Vector2) -> void:
		moves.append("pan_to")

	func free_pan_pixels(_d: Vector2) -> void:
		moves.append("pan_pixels")

	func free_pan_views(_right: float, _forward: float) -> void:
		moves.append("pan_views")

	func free_orbit(dyaw: float, dpitch: float) -> void:
		moves.append("orbit")
		super.free_orbit(dyaw, dpitch)

	func free_zoom(_factor: float) -> void:
		moves.append("zoom")

	func free_set_focus(_p: Vector3) -> void:
		moves.append("focus")

	func free_reset() -> void:
		moves.append("reset")
		super.free_reset()


func _initialize() -> void:
	OS.add_logger(errors)
	run.call_deferred()


func check(ok: bool, message: String) -> void:
	print(("PASS " if ok else "FAIL ") + message)
	if not ok:
		failures += 1


func frames(count: int) -> void:
	for i in count:
		await process_frame


func until(ready: Callable, limit := 600) -> bool:
	for i in limit:
		if ready.call():
			return true
		await frames(1)
	return ready.call()


func tap(code: Key) -> void:
	for down in [true, false]:
		var e := InputEventKey.new()
		e.keycode = code
		e.physical_keycode = code
		e.pressed = down
		root.push_input(e, true)


func hold_key(code: Key, down: bool) -> void:
	var e := InputEventKey.new()
	e.keycode = code
	e.physical_keycode = code
	e.pressed = down
	Input.parse_input_event(e)
	Input.flush_buffered_events()


func move(at: Vector2, held := false) -> void:
	var m := InputEventMouseMotion.new()
	m.position = at
	m.global_position = at
	if held:
		m.button_mask = MOUSE_BUTTON_MASK_LEFT
	root.push_input(m, true)


func button(at: Vector2, down: bool) -> void:
	var e := InputEventMouseButton.new()
	e.button_index = MOUSE_BUTTON_LEFT
	e.pressed = down
	e.position = at
	e.global_position = at
	if down:
		e.button_mask = MOUSE_BUTTON_MASK_LEFT
	root.push_input(e, true)


## A left click at `at`: the pointer goes there, then press and release in the same frame.
func click(at: Vector2, settle := 6) -> void:
	move(at)
	button(at, true)
	button(at, false)
	await frames(settle)


## A press at `from`, the pointer dragged through `path` with the button held, released at the last.
func drag(from: Vector2, path: Array) -> void:
	move(from)
	button(from, true)
	await frames(2)
	var last := from
	for p in path:
		move(p, true)
		await frames(1)
		last = p
	button(last, false)
	await frames(6)


## A Control's middle, in viewport pixels.
func middle(c: Control) -> Vector2:
	return c.get_global_rect().get_center()


## The screen point over the middle of animal `id`'s picture rectangle.
func at_animal(id: int) -> Vector2:
	var r: Rect2 = renderer.rects[id]
	return r.get_center() * (view.size / Vector2(view.raster_size))


func ground() -> Vector2:
	return Vector2(1100, 760)


func follow_button() -> BaseButton:
	return main.inspect.get_node("Margin/Stack/Actions/Follow")


func close_button() -> BaseButton:
	return main.inspect.get_node("Margin/Stack/Actions/Close")


func lit() -> bool:
	return follow_button().button_pressed


func panel_on(id: int) -> bool:
	return main.inspect.visible and main.inspect.animal_id == id


func following() -> int:
	return view.following


## Open the panel on `id` by a world click, not following.
func open_on(id: int) -> void:
	await click(at_animal(id))
	if view.following >= 0:
		view.stop_follow()
		await frames(2)


func run() -> void:
	var args := OS.get_cmdline_user_args()
	if args.is_empty() or not args[0].is_absolute_path():
		printerr("Pass an empty scratch directory after --")
		quit(2)
		return
	var dir: String = args[0]
	if FileAccess.file_exists(dir.path_join("settings.cfg")):
		printerr("The test needs an unused scratch directory")
		quit(2)
		return
	for slot in ["First (autosave)", "Second"]:
		DirAccess.make_dir_recursive_absolute(dir.path_join("saves").path_join(slot))
	root.size = Vector2i(1920, 1080)
	main = Main.instantiate()
	main.autoload = false
	main.settings_path = dir.path_join("settings.cfg")
	main.saves_root = dir.path_join("saves")
	root.add_child(main)
	session = Session.new()
	session.colonists = 2
	session.colony_reply = JSON.parse_string(FileAccess.get_file_as_string(FIXTURES + "reply_colony.json"))
	var stats := {"age_s": 7200.0, "lifespan_s": 32400.0, "energy": 0.81, "fullness": 0.71, "pack": null,
		"x_m": 12.0, "y_m": 4.0, "z_m": 12.0}
	session.animals = {
		12: {"id": 12, "species": "seedporter", "label": "Seedporter", "stage": "adult", "activity": "grazing", "state": "cropping"},
		14: {"id": 14, "species": "frondgrazer", "label": "Frondgrazer", "stage": "adult", "activity": "resting", "state": "standing"},
		9001: {"id": 9001, "species": "colonist", "label": "Colonist", "stage": "adult", "activity": "walking", "state": "walking"},
		9002: {"id": 9002, "species": "colonist", "label": "Colonist", "stage": "adult", "activity": "walking", "state": "walking"},
	}
	for id in session.animals:
		session.animals[id].merge(stats)
	main.session = session
	main.top_bar.setup(session, main)
	renderer = PickRenderer.new()
	# Picture pixels (the picture is 960 x 540): 12 and 14 in the middle band, clear of the HUD.
	renderer.rects = {12: Rect2(440, 240, 30, 30), 14: Rect2(600, 240, 30, 30), 9001: Rect2(700, 330, 16, 30)}
	view = main.world_view
	view.renderer = renderer
	view.attach(session)
	main.colony.setup(session, view)
	view.animal_clicked.connect(func(id): clicked.append(id))
	await frames(2)
	main.load_slot("First (autosave)")
	await frames(4)
	if main.menu.visible:
		main.close_menu()
	var ready := await until(func(): return main.has_world() and not main.overlay_open() and view.free_camera \
			and view.frame_free and main.colony.active, 600)
	check(ready, "fixture: a world in colony mode, drawn by the free camera, nothing over it")
	if not ready:
		return finish()
	main.set_player_paused(true)
	await frames(10)
	check(view.picture_at(at_animal(12)) == renderer.rects[12].get_center(), "fixture: screen and picture agree (%s)" % view.picture_at(at_animal(12)))
	var base_errors := errors.count()

	await world_click()
	await follow_button_and_key()
	await stops_following()
	await drags()
	await no_answer()
	await tool_takes_click()
	await ground_closes()
	await f_ignored()
	await go_there_follows()
	await layouts()

	var later := errors.lines.slice(base_errors)
	check(later.is_empty(), "no engine or script errors after the fixture (%d)" % later.size())
	for line in later.slice(0, 12):
		print("  ERROR " + line)
	finish()


# --- B1 ------------------------------------------------------------------------------------------

func world_click() -> void:
	clicked.clear()
	var moves: int = renderer.moves.size()
	var follows: Array[int] = renderer.follow_calls.duplicate()
	await click(at_animal(12))
	check(clicked == [12], "B1/A1 a world click on an animal reports it once (%s)" % [clicked])
	check(panel_on(12), "B1 a world click opens the panel on the animal")
	check(view.highlighted == 12 and renderer.highlight == 12, "B1 and highlights it (view %d, renderer %d)" % [view.highlighted, renderer.highlight])
	check(following() == -1 and renderer.followed == -1 and not renderer.follow_calls.slice(follows.size()).any(func(i): return i >= 0),
		"B1 the view is not following (following %d, renderer told %s)" % [following(), renderer.follow_calls.slice(follows.size())])
	check(renderer.moves.size() == moves, "B1 the camera's pose is not changed (%s)" % [renderer.moves.slice(moves)])
	check(not lit(), "B1 Follow is not lit")


# --- B2 ------------------------------------------------------------------------------------------

func follow_button_and_key() -> void:
	check(panel_on(12) and follow_button().is_visible_in_tree(), "fixture: the panel open on 12 with its Follow button")
	clicked.clear()
	await click(middle(follow_button()))
	check(following() == 12 and renderer.followed == 12, "B2 a click on Follow follows the panel's animal (%d, renderer %d)" % [following(), renderer.followed])
	check(lit(), "B2 Follow is lit while following")
	check(clicked.is_empty() and panel_on(12), "B2 the click on Follow does not reach the world (%s) and the panel stays" % [clicked])
	await click(middle(follow_button()))
	check(following() == -1 and renderer.followed == -1, "B2 Follow again stops following (%d)" % following())
	check(not lit(), "B2 and Follow unlights")
	tap(KEY_F)
	await frames(3)
	check(following() == 12 and lit(), "B2 F follows the panel's animal and lights Follow (%d, lit %s)" % [following(), lit()])
	tap(KEY_F)
	await frames(3)
	check(following() == -1 and not lit(), "B2 F again stops and unlights (%d, lit %s)" % [following(), lit()])
	# Lit exactly while the camera follows the panel's animal, whoever started it.
	view.follow(14)
	await frames(3)
	check(not lit(), "B2 the camera following another animal leaves Follow unlit")
	view.stop_follow()
	view.follow(12)
	await frames(3)
	check(lit(), "B2 the camera following the panel's animal lights Follow, however it started")
	view.stop_follow()
	await frames(3)
	check(not lit(), "B2 and the follow ending unlights it")


# --- B3 ------------------------------------------------------------------------------------------

func stops_following() -> void:
	# A key pan.
	tap(KEY_F)
	await frames(3)
	check(following() == 12, "fixture: following 12")
	hold_key(KEY_A, true)
	await frames(10)
	hold_key(KEY_A, false)
	await frames(3)
	check(following() == -1 and not lit(), "B3 a pan by keys stops following and unlights (%d, lit %s)" % [following(), lit()])
	# A drag pan (A3 too: picks nothing, the panel stays open).
	tap(KEY_F)
	await frames(3)
	clicked.clear()
	var moves: int = renderer.moves.size()
	await drag(ground(), [ground() + Vector2(20, 0), ground() + Vector2(60, 10)])
	check(following() == -1 and not lit(), "B3 a drag pan stops following and unlights (%d, lit %s)" % [following(), lit()])
	check(renderer.moves.slice(moves).has("pan_to") or renderer.moves.slice(moves).has("pan_views"),
		"A3 the drag pans the camera (%s)" % [renderer.moves.slice(moves)])
	check(clicked.is_empty(), "A3 the drag picks nothing (%s)" % [clicked])
	check(panel_on(12), "A3 the drag does not close the open panel")
	# Picking another animal: the follow stops, the camera stays.
	tap(KEY_F)
	await frames(3)
	check(following() == 12, "fixture: following 12 again")
	moves = renderer.moves.size()
	var calls: int = renderer.follow_calls.size()
	await click(at_animal(14))
	check(panel_on(14), "B3 a click on another animal opens the panel on it")
	check(following() == -1 and not lit(), "B3 and stops following (%d, lit %s)" % [following(), lit()])
	check(renderer.moves.size() == moves and not renderer.follow_calls.slice(calls).has(14),
		"B3 and the camera stays (moves %s, follows %s)" % [renderer.moves.slice(moves), renderer.follow_calls.slice(calls)])
	# Closing the panel (its Close button, clicked).
	tap(KEY_F)
	await frames(3)
	check(following() == 14, "fixture: following 14")
	await click(middle(close_button()))
	check(not main.inspect.visible, "fixture: Close closes the panel")
	check(following() == -1, "B3 closing the panel stops following (%d)" % following())
	# The animal dying.
	await open_on(12)
	tap(KEY_F)
	await frames(3)
	check(following() == 12, "fixture: following 12 before it dies")
	var body: Dictionary = session.animals[12]
	session.animals.erase(12)
	var stopped := await until(func(): return following() == -1, 180)
	check(stopped and not lit(), "B3 the animal dying stops following and unlights (%d, lit %s)" % [following(), lit()])
	tap(KEY_F)
	await frames(3)
	check(following() == -1, "B3 F on a dead animal does not follow it")
	session.animals[12] = body
	main.inspect.close()
	await frames(2)


# --- A3 ------------------------------------------------------------------------------------------

func drags() -> void:
	await open_on(12)
	clicked.clear()
	# Pressed on 14, dragged well past the click distance and back onto the press point.
	var p := at_animal(14)
	await drag(p, [p + Vector2(30, 0), p + Vector2(60, 0), p + Vector2(30, 0), p])
	check(clicked.is_empty(), "A3 a drag that comes back to its press point picks nothing (%s)" % [clicked])
	check(panel_on(12), "A3 and leaves the open panel as it was (on %d)" % main.inspect.animal_id)
	# Within the click distance it is still a click.
	clicked.clear()
	await drag(p, [p + Vector2(2, 1)])
	check(clicked == [14] and panel_on(14), "A3 a press that moves 2 px is still a click and picks (%s)" % [clicked])


# --- A4 ------------------------------------------------------------------------------------------

func no_answer() -> void:
	await open_on(12)
	clicked.clear()
	renderer.answering = false
	await click(at_animal(14), 2)
	await frames(100)
	check(not clicked.any(func(i): return i >= 0) and not panel_on(14), "A4 no pick answer for 1.7 s: the click on 14 picks nothing, no older answer either (%s, panel on %d)" % [clicked, main.inspect.animal_id])
	renderer.answering = true
	await frames(20)
	check(not clicked.any(func(i): return i >= 0) and not panel_on(14), "A4 an answer coming after the click gave up does not pick late (%s)" % [clicked])
	var free_at := Vector2(1000, 700)
	move(free_at)
	await frames(4)
	check(renderer.pointer == view.picture_at(free_at), "A4 the pick follows the pointer again (%s, pointer at %s)" % [renderer.pointer, view.picture_at(free_at)])
	clicked.clear()
	await click(at_animal(14))
	check(clicked == [14] and panel_on(14), "A4 a later click works (%s)" % [clicked])
	# An answer half a second late is still the click's.
	clicked.clear()
	renderer.answering = false
	await click(at_animal(12), 2)
	await frames(30)
	check(clicked.is_empty(), "fixture: no answer yet, nothing picked yet (%s)" % [clicked])
	renderer.answering = true
	await frames(6)
	check(clicked == [12] and panel_on(12), "A4 an answer 0.5 s late still picks the clicked animal (%s)" % [clicked])


# --- A5 ------------------------------------------------------------------------------------------

func tool_takes_click() -> void:
	await open_on(12)
	tap(KEY_B)
	await frames(3)
	check(main.colony.brush.armed, "fixture: the brush is equipped")
	clicked.clear()
	await click(at_animal(14))
	check(not clicked.has(14) and not panel_on(14), "A5 with a tool equipped a click on an animal picks nothing (%s, panel on %d)" % [clicked, main.inspect.animal_id])
	tap(KEY_B)
	await frames(3)
	check(not main.colony.brush.armed, "fixture: the brush put away")
	clicked.clear()
	await click(at_animal(14))
	check(clicked == [14] and panel_on(14), "A5 with no tool the same click picks (%s)" % [clicked])


# --- A6 ------------------------------------------------------------------------------------------

func ground_closes() -> void:
	await open_on(12)
	await click(ground())
	check(not main.inspect.visible, "A6 a click on empty ground closes the animal panel")
	check(view.highlighted == -1, "A6 and takes the highlight off (%d)" % view.highlighted)


# --- B4 ------------------------------------------------------------------------------------------

func f_ignored() -> void:
	await open_on(12)
	main.open_menu()
	await frames(3)
	tap(KEY_F)
	await frames(3)
	check(following() == -1, "B4 F under the menu does nothing (%d)" % following())
	main.close_menu()
	await frames(3)
	check(following() == -1 and not lit(), "B4 and nothing after the menu closes")

	await open_on(12)
	main.open_tabbed("colonists")
	await frames(3)
	check(main.tabbed.visible, "fixture: a full-screen page open")
	tap(KEY_F)
	await frames(3)
	check(following() == -1, "B4 F on a full-screen page does nothing (%d)" % following())
	main.close_tabbed()
	await frames(3)

	await open_on(12)
	main.dialog.ask("Name the world", "OK", func(): pass, false)
	await frames(3)
	check(main.dialog.is_open(), "fixture: a dialog open")
	tap(KEY_F)
	await frames(3)
	check(following() == -1, "B4 F under a dialog does nothing (%d)" % following())
	main.dialog.cancel()
	await frames(3)

	await open_on(12)
	var field := LineEdit.new()
	field.position = Vector2(900, 40)
	field.size = Vector2(200, 30)
	main.add_child(field)
	field.grab_focus()
	await frames(2)
	check(root.gui_get_focus_owner() == field, "fixture: a text field has the input")
	tap(KEY_F)
	await frames(3)
	check(following() == -1, "B4 F typed in a text field does nothing (%d)" % following())
	field.queue_free()
	await frames(2)

	await open_on(12)
	tap(KEY_V)
	await frames(3)
	check(view.drone, "fixture: the drone view on")
	tap(KEY_F)
	await frames(3)
	check(following() == -1 and view.drone, "B4 F in the drone view does nothing (following %d, drone %s)" % [following(), view.drone])
	tap(KEY_V)
	await frames(3)
	check(not view.drone and following() == -1 and not lit(), "B4 and back from the drone view nothing follows")
	main.inspect.close()
	await frames(2)


# --- B5 ------------------------------------------------------------------------------------------

func go_there_follows() -> void:
	main.colony.refresh()
	await frames(3)
	var row: Control = main.colony.rail_rows.get_node_or_null("Colonist_9001")
	check(row != null and row.is_visible_in_tree(), "fixture: the rail shows colonist 9001's row")
	if row != null:
		await click(middle(row))
		check(following() == 9001, "B5 a click on a colonist's row in the rail follows it (%d)" % following())
		view.stop_follow()
		main.colony.pick_colonist(-1)
		await frames(3)

	# A log line: colonist 9002 takes order 58 between two reads of the colony.
	var before: Dictionary = session.colony_reply.duplicate(true)
	var after: Dictionary = session.colony_reply.duplicate(true)
	for d in before.designations:
		if int(d.id) == 58:
			d.by = null
	for d in after.designations:
		if int(d.id) == 58:
			d.by = 9002
	session.colony_reply = before
	main.colony.refresh()
	await frames(3)
	main.colony.refresh()
	await frames(3)
	session.colony_reply = after
	main.colony.refresh()
	await frames(3)
	main.colony.refresh()
	await frames(3)
	var line: BaseButton = null
	for r in main.colony.log_rows.get_children():
		if r.has_meta("entry") and r.get_meta("entry").get("key", "") == "taken" and int(r.get_meta("entry").get("colonist", -1)) == 9002:
			line = r
	check(line != null, "fixture: a log line says 9002 took an order")
	if line != null:
		# The log may be folded: the line's own button, pressed as a click presses it.
		line.pressed.emit()
		await frames(3)
		check(following() == 9002, "B5 a colonist's log line follows it (%d)" % following())
		view.stop_follow()
		main.colony.pick_colonist(-1)
		await frames(3)

	main.guide.show_in_world.emit("frondgrazer")
	await frames(3)
	check(following() == 14 and panel_on(14) and lit(), "B5 Show in world follows the animal with its panel open, Follow lit (%d, panel %d, lit %s)" % [following(), main.inspect.animal_id, lit()])
	view.stop_follow()
	main.inspect.close()
	await frames(2)

	main.tabbed.colonists.follow.emit(9001)
	await frames(3)
	check(following() == 9001 and panel_on(9001) and lit(), "B5 the Colonists tab's Follow follows with the panel open, Follow lit (%d, panel %d, lit %s)" % [following(), main.inspect.animal_id, lit()])
	view.stop_follow()
	main.inspect.close()
	main.colony.pick_colonist(-1)
	await frames(3)


# --- B6 ------------------------------------------------------------------------------------------

func hud_frames() -> Dictionary:
	var out := {}
	var parts := {"top bar": main.top_bar, "rail": main.colony.rail, "tools": main.colony.tools,
		"log line": main.colony.log_line, "goal line": main.colony.goal_line, "Paused badge": main.paused_label,
		"colony window": main.colony.window}
	for k in parts:
		var c: Control = parts[k]
		if c != null and c.is_visible_in_tree() and c.size.x > 0 and c.size.y > 0:
			out[k] = c.get_global_rect()
	return out


func layout(state: String) -> void:
	await frames(4)
	var screen := root.get_visible_rect()
	var panel: Rect2 = main.inspect.get_global_rect()
	var bad: Array[String] = []
	if not screen.encloses(panel):
		bad.append("panel %s off the screen %s" % [panel, screen])
	for b in [follow_button(), close_button()]:
		var r: Rect2 = b.get_global_rect()
		if not b.is_visible_in_tree() or not r.has_area():
			bad.append("%s not shown" % b.name)
		elif not panel.encloses(r) or not screen.encloses(r):
			bad.append("%s %s outside the panel %s or the screen" % [b.name, r, panel])
	if follow_button().get_global_rect().intersects(close_button().get_global_rect()):
		bad.append("Follow and Close overlap")
	var others := hud_frames()
	for k in others:
		if panel.intersects(others[k]):
			bad.append("panel %s overlaps the %s %s" % [panel, k, others[k]])
	check(bad.is_empty(), "B6 %s (%dx%d): the panel %s with both buttons wholly on screen, over no HUD frame (%s): %s" % [state,
		int(screen.size.x), int(screen.size.y), panel, others, "ok" if bad.is_empty() else "; ".join(bad)])


func layouts() -> void:
	for size in [Vector2i(1920, 1080), Vector2i(1280, 720)]:
		root.size = size
		await frames(6)
		check(main.colony.active and not main.overlay_open(), "fixture: colony mode at %s" % size)
		await open_on(12)
		await layout("an animal's panel")
		# A colonist picked: the rail slides out to its table.
		main.inspect.close()
		await frames(2)
		await open_on(9001)
		check(panel_on(9001) and main.colony.picked == 9001, "fixture: the panel open on colonist 9001 and the rail out on it at %s" % size)
		await layout("a colonist's panel, the rail out")
		main.inspect.close()
		main.colony.pick_colonist(-1)
		await frames(3)
	root.size = Vector2i(1920, 1080)


func finish() -> void:
	print("CLICK-FOLLOW independent test: %d failed (%d errors logged in all)" % [failures, errors.count()])
	quit(1 if failures else 0)
