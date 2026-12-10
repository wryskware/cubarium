extends SceneTree
## DRONE-SCREEN-TESTS: an independent pass on the drone view's own screen (Wrysk 12-10, card
## 20261210-yy7wx), written from the requirements, not from the code or its own test. The real
## shell (main.tscn) with a session and a renderer double at the engine boundary; keys and clicks
## go in through the viewport (`push_input` / `Input.parse_input_event`), as a player's do.
##
##   godot --headless --fixed-fps 60 --path game --script res://tests/drone_screen_indep_test.gd -- DIR
##
## DIR: an empty scratch directory (settings and saves go there). `--fixed-fps 60` makes every
## frame 1/60 s, so the 8 s of key hints pass in 480 frames instead of 8 real seconds; the test
## times them by the deltas the shell's nodes are given, so it is right either way.
## What it protects (the requirement numbers are the brief's):
## 1. V hides the standard interface (top bar, rail, tools, log line, goal line, Paused badge,
##    animal panel, colony window); V or Home restores each as it was (open on the same subject,
##    closed stays closed, the equipped tool still equipped).
## 2. Watching only: clicks and tool keys in the drone view send no edit and open no tool; a
##    stroke in progress when V is pressed is dropped, not applied.
## 3. Picking: brackets round the picked body, its species and one line; a second click opens
##    the facts, a third closes them; another animal picks closed; empty ground clears; a
##    colonist shows its name and what it is doing; the pack predator reads Veilhound.
## 4. Esc clears a pick, else opens the menu; the menu or a full-screen page hides the screen.
## 5. The key hints show on entering and are gone 8 s later; entering again shows them again.
## 6. Day and time equal the top bar's; height and speed in metres from voxels (0.125 m); speed is
##    the rate the drone is actually flown at and 0.0 at rest; the tape's centre is the facing,
##    East where the sun rises; PAUSED with the player's pause.
## 7. Layout: 40 px from the edges and 24 px between plates in every state, the picked body near
##    each edge and larger than the screen; at 1920x1080 and at 1920x720 (a 2560x720 display).
## 8. Nothing breaks when the picked animal dies or leaves the picture, a different world loads,
##    the player goes back to the main screen, or V is pressed with no world.
## 9. One colour from one value (#42C5F8 by default): no part carries a colour of its own.
## Prints PASS/FAIL lines and the engine errors logged; exits 0 only if all passed.

const Main := preload("res://main.tscn")
const FIXTURES := "res://tests/colony_fixtures/"
## The sun's rising azimuth (crates/cubarium-gpu/src/weather.rs AZ_RISE_DEG): degrees from -Z
## ("straight toward the camera"), positive toward +X; its direction is
## (sin az, 0, -cos az) (weather.rs `direction`).
const SUNRISE_AZ_DEG := -80.0
const VOXEL_M := 0.125

var failures := 0
var main
var view
var screen
var session
var renderer
var errors := ErrorLog.new()
## Seconds of the shell's own process deltas since `clock_from()`.
var elapsed := 0.0


## Every engine and script error logged while the test runs (Godot's Logger).
class ErrorLog extends Logger:
	var lines: Array[String] = []
	var _lock := Mutex.new()

	func _log_error(function: String, file: String, line: int, code: String, rationale: String,
			_editor_notify: bool, error_type: int, _backtraces: Array[ScriptBacktrace]) -> void:
		if error_type == ERROR_TYPE_WARNING:
			return
		_lock.lock()
		lines.append("%s:%d %s: %s %s" % [file, line, function, code, rationale])
		_lock.unlock()

	func _log_message(_message: String, _error: bool) -> void:
		pass

	func count() -> int:
		_lock.lock()
		var n: int = lines.size()
		_lock.unlock()
		return n


## The top bar test's session (clock, pause, speed, colonists), with animals to pick, the
## colony's reply, a brush that gets one job on a press, and every edit recorded.
class Session extends "res://tests/top_bar_test.gd".Session:
	var animals := {}
	var colony_reply := {}
	var clock := {"day": 3, "hour": 6.4}
	var edits: Array = []
	var asked: Array = []
	var closed := 0
	var _replies := {}
	var _ticket := 100

	func query(kind: String, args) -> Dictionary:
		if kind == "animal":
			var id := int(args.get("id", -1)) if args is Dictionary else -1
			return {"animal": animals[id].duplicate()} if animals.has(id) else {"error": "no animal %d" % id}
		if kind == "clock":
			var c: Dictionary = super.query(kind, args)
			c.merge(clock, true)
			return c
		return super.query(kind, args)

	func query_send(kind: String, _args) -> int:
		asked.append(kind)
		_ticket += 1
		match kind:
			"colony":
				_replies[_ticket] = colony_reply.duplicate(true)
			"jobs_at":
				_replies[_ticket] = {"jobs": ["fell"], "target": "stand", "species": "Vaulttree"}
			_:
				_replies[_ticket] = {"ready": false}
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
		closed += 1
		generation = 0


## The dev panel test's renderer, flying as a drone: a picture of `picture` pixels, a camera at
## `yaw`, the eye `height` voxels above the ground, a body's bounds in picture pixels by id,
## the animal a click picks (`under`), and every `free_fly` step recorded.
class Renderer extends "res://tests/dev_panel_test.gd".RendererDouble:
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
		var generation := live.generation if live != null else 0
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
		elapsed += main.get_process_delta_time() if main != null else 0.0


## Frames until `ready` says so, at most `limit`.
func until(ready: Callable, limit := 600) -> bool:
	for i in limit:
		if ready.call():
			return true
		await frames(1)
	return ready.call()


func tap(code: Key, shift := false) -> void:
	for down in [true, false]:
		var e := InputEventKey.new()
		e.keycode = code
		e.physical_keycode = code
		e.shift_pressed = shift
		e.pressed = down
		root.push_input(e, true)


## A key held through Godot's input, so it reads pressed (`Input.is_key_pressed`) until let go.
func hold_key(code: Key, down: bool) -> void:
	var e := InputEventKey.new()
	e.keycode = code
	e.physical_keycode = code
	e.pressed = down
	Input.parse_input_event(e)
	Input.flush_buffered_events()


func button(at: Vector2, down: bool, index := MOUSE_BUTTON_LEFT) -> void:
	var m := InputEventMouseMotion.new()
	m.position = at
	m.global_position = at
	root.push_input(m, true)
	var e := InputEventMouseButton.new()
	e.button_index = index
	e.pressed = down
	e.position = at
	e.global_position = at
	if down:
		e.button_mask = MOUSE_BUTTON_MASK_LEFT if index == MOUSE_BUTTON_LEFT else MOUSE_BUTTON_MASK_RIGHT
	root.push_input(e, true)


func click(at: Vector2) -> void:
	button(at, true)
	button(at, false)
	await frames(2)


## The screen's plates: its visible rectangles (direct children), in its own coordinates.
func plates() -> Array:
	var out := []
	for c in screen.get_children():
		if c is ColorRect and c.visible and c.size.x > 0 and c.size.y > 0:
			out.append(c)
	return out


## The gap between two rectangles: 0 or less when they touch or overlap.
func gap(a: Rect2, b: Rect2) -> float:
	var dx := maxf(b.position.x - a.end.x, a.position.x - b.end.x)
	var dy := maxf(b.position.y - a.end.y, a.position.y - b.end.y)
	return maxf(dx, dy)


## Requirement 7 in the state now: every plate 40 px inside the screen, 24 px from every other.
func layout(state: String) -> void:
	var size: Vector2 = screen.size
	var bad: Array[String] = []
	var list := plates()
	for p in list:
		var r: Rect2 = p.get_rect()
		var edge := minf(minf(r.position.x, r.position.y), minf(size.x - r.end.x, size.y - r.end.y))
		if edge < 40.0 - 0.01:
			bad.append("%s %s is %.0f px from an edge" % [p.name, r, edge])
	for i in list.size():
		for j in range(i + 1, list.size()):
			var g := gap(list[i].get_rect(), list[j].get_rect())
			if g < 24.0 - 0.01:
				bad.append("%s %s and %s %s %.0f px apart" % [list[i].name, list[i].get_rect(), list[j].name, list[j].get_rect(), g])
	check(bad.is_empty(), "layout %s (%dx%d, %d plates): %s" % [state, int(size.x), int(size.y), list.size(),
		"ok" if bad.is_empty() else "; ".join(bad)])


## The visible words in `node` and under it.
func words(node: Node) -> Array[String]:
	var out: Array[String] = []
	if node is CanvasItem and not node.is_visible_in_tree():
		return out
	if node is Label and node.text.strip_edges() != "":
		out.append(node.text.strip_edges())
	for c in node.get_children():
		out.append_array(words(c))
	return out


func says(node: Node, needle: String) -> bool:
	for w in words(node):
		if w.to_lower().contains(needle.to_lower()):
			return true
	return false


## The plate showing the picked body's read-out: the visible plate with `name_word` in it.
func readout(name_word: String) -> Control:
	for p in plates():
		if says(p, name_word):
			return p
	return null


## A picture-pixel rect as the screen's coordinates (the view fills the 1920 × 1080 screen here).
func on_screen(r: Rect2) -> Rect2:
	var stretch: Vector2 = view.size / Vector2(view.raster_size)
	var into: Transform2D = screen.get_global_transform().affine_inverse() * view.get_global_transform()
	return into * Rect2(r.position * stretch, r.size * stretch)


func drone_on() -> bool:
	return view.drone and screen.visible


func standard_parts() -> Dictionary:
	return {"top bar": main.top_bar, "colonist rail": main.colony.rail, "tools": main.colony.tools,
		"log line": main.colony.log_line, "goal line": main.colony.goal_line,
		"Paused badge": main.paused_label, "animal panel": main.inspect, "colony window": main.colony.window}


func shown(parts: Dictionary) -> Dictionary:
	var out := {}
	for k in parts:
		out[k] = parts[k].is_visible_in_tree()
	return out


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
	session.colonists = 1
	var colony: Dictionary = JSON.parse_string(FileAccess.get_file_as_string(FIXTURES + "reply_colony.json"))
	for c in colony.get("colonists", []):
		if int(c.get("id", -1)) == 9001:
			c["name"] = "Rin"
			c["job"] = "haul"
			c["phase"] = "deliver"
			c.erase("doing")
	session.colony_reply = colony
	var stats := {"age_s": 7200.0, "lifespan_s": 32400.0, "energy": 0.81, "fullness": 0.71, "pack": null,
		"x_m": 12.0, "y_m": 4.0, "z_m": 12.0}
	session.animals = {
		12: {"id": 12, "species": "seedporter", "label": "Seedporter", "stage": "adult", "activity": "grazing", "state": "cropping"},
		# The pack predator: its code name is the species field; the player's name is its label.
		30: {"id": 30, "species": "chorister", "label": "Veilhound", "stage": "juvenile", "activity": "stalking", "state": "walking"},
		9001: {"id": 9001, "species": "colonist", "label": "Colonist", "stage": "adult", "activity": "walking", "state": "walking"},
	}
	for id in session.animals:
		session.animals[id].merge(stats)
	main.session = session
	main.top_bar.setup(session, main)
	renderer = Renderer.new()
	view = main.world_view
	view.renderer = renderer
	view.attach(session)
	main.colony.setup(session, view)
	screen = main.drone_screen
	await frames(2)
	main.load_slot("First (autosave)")
	await frames(4)
	if main.menu.visible:
		main.close_menu()
	var ready := await until(func(): return main.has_world() and not main.overlay_open() and view.free_camera \
			and view.frame_free and main.colony.active and main.top_bar.is_visible_in_tree(), 600)
	check(ready, "fixture: a world in colony mode, drawn by the free camera, nothing over it")
	if not ready:
		return finish()
	await frames(10)
	var base_errors := errors.count()

	await standard_interface()
	await watching_only()
	await picking()
	await escape_and_pages()
	await hints()
	await readings()
	await layouts()
	await colour()
	await robustness()
	var later := errors.lines.slice(base_errors)
	check(later.is_empty(), "no engine or script errors after the fixture (%d)" % later.size())
	for line in later.slice(0, 12):
		print("  ERROR " + line)
	finish()


# --- 1 and 2 -----------------------------------------------------------------------------------

func standard_interface() -> void:
	var parts := standard_parts()
	# An animal panel open on 12 (a click in the world), the colony window open (its key), the
	# brush equipped (its key).
	renderer.under = 12
	await click(Vector2(900, 500))
	check(main.inspect.visible and main.inspect.animal_id == 12, "fixture: a click opens the animal panel on 12")
	tap(KEY_3)
	await frames(2)
	check(main.colony.window_open(), "fixture: the colony window is open")
	tap(KEY_B)
	await frames(2)
	check(main.colony.brush.armed, "fixture: the brush is equipped")
	await frames(30)
	var before := shown(parts)
	print("STANDARD before V: ", before)
	tap(KEY_V)
	await frames(3)
	check(drone_on(), "V turns the drone view on and shows its screen")
	var still := []
	var now := shown(parts)
	for k in now:
		if now[k]:
			still.append(k)
	check(still.is_empty(), "V hides the standard interface (still shown: %s)" % [still])
	check(not main.tooltip.visible, "no hover tooltip over the drone view")
	tap(KEY_V)
	await frames(3)
	check(not view.drone and not screen.visible, "V again leaves the drone view")
	check(shown(parts) == before, "V restores each part as it was (%s, was %s)" % [shown(parts), before])
	check(main.inspect.visible and main.inspect.animal_id == 12, "the animal panel is open again on the same animal (%d)" % main.inspect.animal_id)
	check(main.colony.window_open() and main.colony.brush.armed, "the colony window still open, the brush still equipped")

	# The other way round: panel and window closed, no tool; Home leaves.
	main.inspect.close()
	tap(KEY_3)
	tap(KEY_B)
	await frames(30)
	check(not main.inspect.visible and not main.colony.window_open() and not main.colony.brush.armed,
		"fixture: panel and window closed, no tool")
	before = shown(parts)
	tap(KEY_V)
	await frames(3)
	check(drone_on(), "V again turns the drone view on")
	tap(KEY_HOME)
	await frames(3)
	check(not view.drone and not screen.visible, "Home leaves the drone view")
	check(shown(parts) == before, "Home restores each part as it was (%s, was %s)" % [shown(parts), before])
	check(not main.inspect.visible and not main.colony.window_open() and not main.colony.brush.armed,
		"a closed panel stays closed, no tool is equipped by it")


func watching_only() -> void:
	tap(KEY_B)
	await frames(2)
	var brush = main.colony.brush
	check(brush.armed, "fixture: the brush is equipped")
	renderer.under = -1
	# A stroke begun in the standard view: the press asks what can be done and starts painting.
	var asked: int = session.asked.count("jobs_at")
	button(Vector2(900, 500), true)
	await frames(3)
	var drag := InputEventMouseMotion.new()
	drag.position = Vector2(940, 520)
	drag.global_position = drag.position
	drag.relative = Vector2(40, 20)
	drag.button_mask = MOUSE_BUTTON_MASK_LEFT
	root.push_input(drag, true)
	await frames(2)
	check(session.asked.count("jobs_at") > asked and brush.state == brush.State.PAINTING,
		"fixture: a press with the brush starts a stroke (state %d)" % brush.state)
	tap(KEY_V)
	await frames(2)
	button(Vector2(960, 540), false)
	await frames(10)
	check(session.edits.is_empty(), "a stroke in progress when V is pressed is not applied (edits sent: %d)" % session.edits.size())
	check(brush.state == brush.State.IDLE, "and the stroke is dropped (state %d)" % brush.state)
	check(drone_on(), "the drone view is on")
	# Clicks and tool keys in the drone view.
	asked = session.asked.count("jobs_at")
	var radius: int = brush.radius
	for at in [Vector2(700, 400), Vector2(1200, 700)]:
		await click(at)
	for code in [KEY_1, KEY_TAB, KEY_B, KEY_3, KEY_BRACKETRIGHT, KEY_EQUAL, KEY_L]:
		tap(code)
		await frames(2)
	button(Vector2(800, 600), true)
	await frames(2)
	button(Vector2(900, 650), false)
	await frames(10)
	check(session.edits.is_empty(), "clicks and tool keys in the drone view send no edit (%d)" % session.edits.size())
	check(session.asked.count("jobs_at") == asked, "a click in the drone view asks for no job")
	check(not main.colony.plan_open() and not main.colony.window_open(), "tool keys open neither the plan view nor the colony window")
	check(brush.armed and brush.radius == radius, "the brush keeps its state and size (armed %s, radius %d)" % [brush.armed, brush.radius])
	check(drone_on(), "the drone view is still on")
	tap(KEY_V)
	await frames(10)
	check(brush.armed and brush.state == brush.State.IDLE and session.edits.is_empty(),
		"back in the standard view the tool is still equipped and nothing was painted")
	tap(KEY_B)
	await frames(2)


# --- 3 -------------------------------------------------------------------------------------------

func picking() -> void:
	main.inspect.close()
	await frames(2)
	tap(KEY_V)
	await frames(3)
	check(drone_on(), "drone view on to pick")
	renderer.bounds = {12: Rect2(400, 200, 60, 90), 30: Rect2(150, 300, 40, 30), 9001: Rect2(600, 250, 20, 50)}
	renderer.under = 12
	await click(Vector2(860, 490))
	var box12 := on_screen(renderer.bounds[12])
	check(screen.brackets.has_area() and screen.brackets.encloses(box12),
		"a click picks the animal: brackets round its body (%s round %s)" % [screen.brackets, box12])
	var tag := readout("seedporter")
	check(tag != null, "a read-out with its species name (%s)" % [plates().map(func(p): return words(p))])
	if tag == null:
		return
	var closed := words(tag)
	check(closed.size() == 2 and says(tag, "adult") and says(tag, "grazing"),
		"closed: the name and one line with its stage and what it is doing (%s)" % [closed])
	check(not main.inspect.visible, "the standard animal panel stays shut")
	await click(Vector2(860, 490))
	var opened := words(tag)
	check(opened.size() >= closed.size() + 3, "a click on the picked animal opens the read-out (%s)" % [opened])
	await click(Vector2(860, 490))
	check(words(tag).size() == closed.size(), "another click closes it (%s)" % [words(tag)])
	await click(Vector2(860, 490))
	check(words(tag).size() > closed.size(), "and another opens it again")
	renderer.under = 30
	await click(Vector2(340, 630))
	var tag30 := readout("veilhound")
	check(tag30 != null and words(tag30).size() == 2, "a click on another animal picks that one, closed (%s)" % [words(tag30) if tag30 else []])
	check(not says(screen, "seedporter"), "the first read-out is gone")
	check(not says(screen, "chorister"), "the pack predator reads as Veilhound, not its code name")
	var box30 := on_screen(renderer.bounds[30])
	check(screen.brackets.encloses(box30) and not screen.brackets.encloses(box12), "the brackets move to it (%s)" % screen.brackets)
	renderer.under = -1
	await click(Vector2(1500, 900))
	check(not screen.brackets.has_area() and readout("veilhound") == null,
		"a click on empty ground clears the pick (plates %s)" % [plates().map(func(p): return p.name)])
	check(not says(screen, "veilhound"), "no read-out is left after clearing")
	renderer.under = 9001
	await click(Vector2(1220, 550))
	var rin := readout("rin")
	check(rin != null and says(rin, "haul") and says(rin, "deliver"),
		"a colonist is picked the same way: its name and what it is doing (%s)" % [words(rin) if rin else plates().map(func(p): return words(p))])
	check(not says(screen, "colonist"), "a colonist reads by its name, not its species")
	tap(KEY_V)
	await frames(3)


# --- 4 -------------------------------------------------------------------------------------------

func escape_and_pages() -> void:
	tap(KEY_V)
	await frames(3)
	renderer.under = 12
	await click(Vector2(860, 490))
	check(readout("seedporter") != null, "fixture: an animal picked")
	tap(KEY_ESCAPE)
	await frames(3)
	check(readout("seedporter") == null and not screen.brackets.has_area() and not main.menu.visible and drone_on(),
		"Esc with something picked clears the pick, and only that")
	tap(KEY_ESCAPE)
	await frames(3)
	check(main.menu.visible and not screen.visible, "Esc with nothing picked opens the menu, and the drone's screen is not shown")
	tap(KEY_ESCAPE)
	await frames(3)
	check(not main.menu.visible and drone_on(), "closing the menu shows the drone's screen again, still flying")
	tap(KEY_G)
	await frames(3)
	check(main.tabbed.visible and not screen.visible, "a full-screen page (the field guide) hides the drone's screen")
	tap(KEY_G)
	await frames(3)
	check(not main.tabbed.visible and drone_on(), "closing it shows the screen again")
	# With a tool equipped and nothing picked, Esc still opens the menu (the tool is the
	# standard view's; it is neither used nor put away from the drone view).
	tap(KEY_V)
	await frames(2)
	tap(KEY_B)
	await frames(2)
	tap(KEY_V)
	await frames(3)
	tap(KEY_ESCAPE)
	await frames(3)
	check(main.menu.visible and main.colony.brush.armed, "with a tool equipped, Esc in the drone view opens the menu and keeps the tool")
	tap(KEY_ESCAPE)
	await frames(3)
	tap(KEY_V)
	await frames(2)
	tap(KEY_B)
	await frames(2)
	check(not view.drone and not main.colony.brush.armed, "fixture: back in the standard view, no tool")


# --- 5 -------------------------------------------------------------------------------------------

func hints() -> void:
	tap(KEY_V)
	elapsed = 0.0
	await frames(2)
	check(drone_on() and screen.hints.visible and says(screen.hints, "w"), "the key hints show on entering")
	var gone_at := -1.0
	var shown_till := 0.0
	while elapsed < 9.0:
		await frames(1)
		if screen.hints.visible:
			shown_till = elapsed
		elif gone_at < 0.0:
			gone_at = elapsed
	check(shown_till >= 7.9 and gone_at >= 7.9 and gone_at <= 8.1 and not screen.hints.visible,
		"the hints stay for 8 seconds and then go (last shown %.2f s, gone at %.2f s)" % [shown_till, gone_at])
	tap(KEY_V)
	await frames(2)
	tap(KEY_V)
	await frames(2)
	check(screen.hints.visible, "entering again shows them again")
	tap(KEY_V)
	await frames(2)


# --- 6 -------------------------------------------------------------------------------------------

## The flight plate: the plate saying "m/s".
func flight_plate() -> Control:
	return readout("m/s")


## The number just before `unit` in the flight plate's words ("6.5", " m").
func reading(unit: String) -> String:
	var plate := flight_plate()
	if plate == null:
		return "?"
	var w := words(plate)
	for i in w.size():
		if w[i] == unit and i > 0:
			return w[i - 1]
	return "?"


## The compass point nearest the tape's centre, and how far from it (px).
func at_centre() -> Array:
	var tape: Control = screen.tape
	var best := ["", INF]
	for c in tape.get_children():
		if c is Label and c.visible:
			var d: float = absf(c.position.x + c.size.x / 2.0 - tape.size.x / 2.0)
			if d < best[1]:
				best = [c.text.strip_edges(), d]
	return best


func point_x(point: String) -> float:
	for c in screen.tape.get_children():
		if c is Label and c.visible and c.text.strip_edges() == point:
			return c.position.x + c.size.x / 2.0 - screen.tape.size.x / 2.0
	return NAN


func readings() -> void:
	tap(KEY_V)
	await frames(3)
	var bar = main.top_bar
	var row: Node = bar.get_node("Margin/Lines/Row")
	var clock_words := words(screen).filter(func(w): return w.contains(":") or w.to_lower().begins_with("day"))
	var bar_day := (row.get_node("Day") as Label).text.to_lower()
	var bar_time := (row.get_node("Time") as Label).text
	check(bar_time == "06:24" and clock_words.has(bar_time) and clock_words.any(func(w): return w.to_lower() == bar_day),
		"the day and time equal the top bar's (%s vs %s %s)" % [clock_words, bar_day, bar_time])
	session.clock = {"day": 4, "hour": 13.75}
	await frames(30)
	clock_words = words(screen).filter(func(w): return w.contains(":") or w.to_lower().begins_with("day"))
	check(clock_words.has("13:45") and clock_words.any(func(w): return w.to_lower() == "day 4"),
		"and follow the clock while flying (%s)" % [clock_words])
	tap(KEY_P)
	await frames(3)
	check(says(screen, "paused") and main.player_paused, "PAUSED shows when the player pauses")
	tap(KEY_P)
	await frames(3)
	check(not says(screen, "paused") and not main.player_paused, "and goes when they resume")

	renderer.height = 52.0
	await frames(2)
	check(reading(" m") == "6.5" or reading("m") == "6.5", "52 voxels above the ground read 6.5 m (%s)" % [words(flight_plate()) if flight_plate() else []])
	renderer.height = 8.0
	await frames(2)
	check(reading(" m") == "1.0" or reading("m") == "1.0", "8 voxels read 1.0 m (%s)" % [words(flight_plate()) if flight_plate() else []])
	check(reading(" m/s") == "0.0" or reading("m/s") == "0.0", "at rest the speed reads 0.0 (%s)" % [words(flight_plate()) if flight_plate() else []])

	# Fly: the reading against the steps the view actually flies the renderer, frame by frame.
	renderer.height = 30.0
	renderer.flown.clear()
	hold_key(KEY_W, true)
	var worst := 0.0
	var compared := 0
	for i in 90:
		var n: int = renderer.flown.size()
		await frames(1)
		var dt: float = main.get_process_delta_time()
		if renderer.flown.size() == n + 1 and dt > 0.0 and i > 5:
			var flown_ms: float = renderer.flown[-1].length() / dt * VOXEL_M
			var shown := float(reading(" m/s") if reading(" m/s") != "?" else reading("m/s"))
			# The read-out has one decimal and may be a frame behind: 0.05 m/s rounding plus one
			# frame's change of speed.
			var prev_ms: float = renderer.flown[-2].length() / dt * VOXEL_M if renderer.flown.size() > 1 else flown_ms
			var err := minf(absf(shown - flown_ms), absf(shown - prev_ms))
			worst = maxf(worst, err - 0.051)
			compared += 1
	hold_key(KEY_W, false)
	check(compared > 60 and worst <= 0.0, "flying, the speed reads the rate the drone is flown, in m/s (%d frames, worst excess %.3f m/s)" % [compared, worst])
	var still := await until(func(): return renderer.flown.is_empty() or view.drone_velocity == Vector3.ZERO, 300)
	await frames(2)
	check(still and (reading(" m/s") == "0.0" or reading("m/s") == "0.0"), "stopped again, it reads 0.0 (%s)" % [words(flight_plate()) if flight_plate() else []])

	# The heading: facing where the sun rises reads E at the tape's centre.
	var az := deg_to_rad(SUNRISE_AZ_DEG)
	var sunrise := Vector3(sin(az), 0.0, -cos(az))
	# The camera's look at yaw y is (sin y, ., cos y) (drone_cam_shots.gd `look`).
	var east_yaw := fposmod(rad_to_deg(atan2(sunrise.x, sunrise.z)), 360.0)
	for case in [[0.0, "E"], [90.0, "S"], [180.0, "W"], [270.0, "N"], [45.0, "SE"], [-45.0, "NE"]]:
		renderer.yaw = fposmod(east_yaw + case[0], 360.0)
		await frames(2)
		var c := at_centre()
		check(c[0] == case[1] and c[1] <= 2.0, "facing %.0f degrees right of sunrise (yaw %.0f) the tape's centre reads %s (%s, %.1f px off)" % [case[0], renderer.yaw, case[1], c[0], c[1]])
	# Turned a little right of East: East slides left of the centre, South-east sits right of it.
	renderer.yaw = fposmod(east_yaw + 20.0, 360.0)
	await frames(2)
	check(point_x("E") < -1.0 and point_x("SE") > 1.0, "turned right of East, E is left of centre and SE right of it (%.0f, %.0f)" % [point_x("E"), point_x("SE")])
	renderer.yaw = 0.0
	tap(KEY_V)
	await frames(3)


# --- 7 -------------------------------------------------------------------------------------------

func layouts() -> void:
	for size in [Vector2i(1920, 1080), Vector2i(1920, 720)]:
		root.size = size
		await until(func(): return main.notices.get_child_count() == 0, 900)
		await frames(3)
		tap(KEY_V)
		await frames(3)
		check(drone_on(), "drone view on at %s" % size)
		var w := Vector2(root.size)
		layout("rest, hints showing")
		hold_key(KEY_W, true)
		await frames(20)
		layout("flying, hints showing")
		hold_key(KEY_W, false)
		main.notices.add("Saved \"First\".")
		await frames(15)
		layout("a short notice showing, hints showing")
		main.notices.add("A long notice to see how the drone screen lays it out next to the hints and the flight plate: it has words enough to wrap onto a second line and a third one too, and more.")
		await frames(15)
		layout("a long notice showing, hints showing")
		# The rest with no notice, the hints shown afresh (V twice).
		await until(func(): return main.notices.get_child_count() == 0, 900)
		tap(KEY_V)
		await frames(2)
		tap(KEY_V)
		await frames(3)
		renderer.under = 12
		# The body (picture pixels: the picture is 960 x 540 here, the view fills the screen).
		var p: Vector2 = Vector2(renderer.picture)
		var cases := {
			"mid": Rect2(p.x * 0.45, p.y * 0.4, 40, 60),
			"at the left edge": Rect2(2, p.y * 0.45, 40, 60),
			"at the right edge": Rect2(p.x - 42, p.y * 0.45, 40, 60),
			"at the top edge": Rect2(p.x * 0.5, 0, 40, 30),
			"at the bottom edge": Rect2(p.x * 0.5, p.y - 30, 40, 30),
			"in the bottom-right corner": Rect2(p.x - 40, p.y - 40, 40, 40),
			"in the top-left corner": Rect2(0, 0, 40, 40),
			"wider than half the screen": Rect2(p.x * 0.2, p.y * 0.3, p.x * 0.6, p.y * 0.3),
			"larger than the screen": Rect2(-p.x * 0.5, -p.y * 0.5, p.x * 2.0, p.y * 2.0),
		}
		var first := true
		for name in cases:
			renderer.bounds = {12: cases[name]}
			renderer.fresh += 1
			if first:
				await click(Vector2(w.x * 0.5, w.y * 0.5))
				first = false
			await frames(3)
			layout("picked %s" % name)
		await click(Vector2(w.x * 0.5, w.y * 0.5))  # open the read-out
		for name in ["mid", "at the bottom edge", "in the bottom-right corner", "at the right edge", "larger than the screen"]:
			renderer.bounds = {12: cases[name]}
			renderer.fresh += 1
			await frames(3)
			layout("opened, picked %s" % name)
		# The hints go after 8 s; the notice may have faded: the picked states again without them.
		await frames(600)
		for name in ["mid", "at the left edge", "in the bottom-right corner"]:
			renderer.bounds = {12: cases[name]}
			renderer.fresh += 1
			await frames(3)
			layout("opened, no hints, picked %s" % name)
		main.notices.add("A long notice to see how the drone screen lays it out next to the read-out: it has words enough to wrap onto a second line and a third one too, and more.")
		for name in ["at the left edge", "at the bottom edge", "in the top-left corner"]:
			renderer.bounds = {12: cases[name]}
			renderer.fresh += 1
			await frames(15)
			layout("opened, a long notice, picked %s" % name)
		renderer.under = -1
		await click(Vector2(w.x * 0.9, w.y * 0.5))
		tap(KEY_V)
		await frames(3)
	root.size = Vector2i(1920, 1080)
	await frames(3)


# --- 9 -------------------------------------------------------------------------------------------

## The colour an item's own parts are drawn in before the screen's tint: modulate and
## self-modulate down from the screen, times its own colour (a plate's fill, a label's text).
func own_colours(item: CanvasItem, tint: Color, out: Array) -> void:
	var t := tint * item.modulate
	var self_t := t * item.self_modulate
	if item is ColorRect:
		out.append([item, self_t * (item as ColorRect).color])
	elif item is Label:
		out.append([item, self_t * (item as Label).get_theme_color("font_color")])
		if (item as Label).get_theme_constant("outline_size") > 0:
			out.append([item, self_t * (item as Label).get_theme_color("font_outline_color")])
	for c in item.get_children():
		if c is CanvasItem:
			own_colours(c, t, out)


func colour() -> void:
	tap(KEY_V)
	await frames(3)
	renderer.bounds = {12: Rect2(400, 200, 60, 90)}
	renderer.under = 12
	await click(Vector2(860, 490))
	await click(Vector2(860, 490))
	check(screen.ink == Color("#42C5F8"), "the screen's one colour is #42C5F8 by default (%s)" % screen.ink.to_html(false))
	for ink in [Color("#42C5F8"), Color("#FF8020")]:
		screen.ink = ink
		await frames(2)
		var parts := []
		for c in screen.get_children():
			if c is CanvasItem:
				own_colours(c, Color.WHITE, parts)
		var odd := []
		for e in parts:
			var col: Color = e[1]
			# Black, white or a grey: only the screen's one value may add a hue.
			if absf(col.r - col.g) > 0.004 or absf(col.g - col.b) > 0.004:
				odd.append("%s %s" % [e[0].name, col.to_html()])
		check(parts.size() > 20 and odd.is_empty(), "with the value %s, no part carries a hue of its own (%d parts; %s)" % [ink.to_html(false), parts.size(), odd.slice(0, 6)])
		# What is drawn: the screen's tint over those neutral parts is the value itself.
		check(screen.modulate == ink or screen.self_modulate == ink, "and the value tints the whole screen (modulate %s)" % screen.modulate.to_html(false))
	screen.ink = Color("#42C5F8")
	renderer.under = -1
	await click(Vector2(1500, 900))
	tap(KEY_V)
	await frames(3)


# --- 8 -------------------------------------------------------------------------------------------

func robustness() -> void:
	await until(func(): return main.notices.get_child_count() == 0, 900)
	var start := errors.count()
	tap(KEY_V)
	await frames(3)
	renderer.bounds = {12: Rect2(400, 200, 60, 90), 30: Rect2(150, 300, 40, 30)}
	# The picked animal dies: the session no longer knows it and nothing draws it.
	renderer.under = 12
	await click(Vector2(860, 490))
	await click(Vector2(860, 490))
	var dead: Dictionary = session.animals[12]
	session.animals.erase(12)
	renderer.bounds.erase(12)
	renderer.fresh += 1
	await frames(90)
	check(readout("seedporter") == null and not screen.brackets.has_area() and drone_on(),
		"the picked animal dies: its read-out and brackets go, the view flies on")
	layout("after the picked animal died")
	renderer.under = 30
	await click(Vector2(340, 630))
	check(readout("veilhound") != null, "and another animal can be picked after")
	session.animals[12] = dead
	# It leaves the picture: behind the camera (no bounds), then off to one side.
	renderer.bounds[30] = Rect2()
	renderer.fresh += 1
	await frames(5)
	check(not screen.brackets.has_area() and readout("veilhound") == null, "the picked animal behind the camera: no brackets, no read-out")
	renderer.bounds[30] = Rect2(-300, 100, 40, 30)
	renderer.fresh += 1
	await frames(5)
	check(not screen.brackets.has_area() or Rect2(Vector2.ZERO, screen.size).intersects(screen.brackets),
		"off screen to one side: no brackets drawn off the screen (%s)" % screen.brackets)
	layout("the picked animal off screen")
	renderer.bounds[30] = Rect2(150, 300, 40, 30)
	renderer.fresh += 1
	await frames(5)
	check(drone_on(), "the view flies on when it comes back")
	check(errors.count() == start, "no errors while the picked animal died or left the picture")

	# A different world is loaded while the drone view is on.
	var parts := standard_parts()
	var gen: int = session.generation
	main.load_slot("Second")
	var loaded := await until(func(): return session.generation > gen and not main.overlay_open() \
			and main.loading_says() == "" and main.has_world(), 600)
	await frames(10)
	check(loaded, "fixture: the other world loaded")
	check(not view.drone and not screen.visible and not renderer.drone_on, "a different world loaded: the drone view is off and its screen gone")
	check(main.top_bar.is_visible_in_tree() and main.colony.rail.is_visible_in_tree() and main.colony.tools.is_visible_in_tree(),
		"and the standard interface is back (%s)" % [shown(parts)])
	check(main.notices.is_visible_in_tree(), "with its notices")

	# Back to the main screen (the running world's save deleted) while the drone view is on.
	await until(func(): return main.colony.active, 300)
	tap(KEY_V)
	await frames(3)
	check(drone_on(), "fixture: the drone view on again")
	main.deleted_slot(String(session.home()).get_file())
	await frames(5)
	check(main.menu.visible and not main.has_world(), "fixture: the main screen")
	check(not screen.visible, "the main screen: no drone screen over it")
	check(not view.drone,
		"going back to the main screen leaves the drone view (view.drone %s, StandardHUD shown %s)" % [view.drone, main.standard_hud.visible])
	tap(KEY_V)
	await frames(5)
	check(not screen.visible, "V on the main screen shows no drone screen")
	main.load_slot("First (autosave)")
	loaded = await until(func(): return main.has_world() and main.loading_says() == "" and not main.menu.visible, 600)
	if main.menu.visible and main.has_world():
		main.close_menu()
	await until(func(): return main.colony.active, 300)
	await frames(10)
	check(loaded and not view.drone and not screen.visible, "the next world opens in the standard view")
	check(main.top_bar.is_visible_in_tree() and main.colony.rail.is_visible_in_tree() and main.colony.tools.is_visible_in_tree(),
		"with the standard interface back (%s)" % [shown(parts)])
	tap(KEY_V)
	await frames(3)
	check(drone_on(), "and the drone view still works there")
	tap(KEY_V)
	await frames(3)
	# V with no world shown (the drone view off when the world went).
	main.deleted_slot(String(session.home()).get_file())
	await frames(5)
	check(main.menu.visible and not main.has_world() and not view.drone, "fixture: the main screen, no world, the drone view off")
	tap(KEY_V)
	await frames(5)
	check(not screen.visible and not view.drone, "V with no world shown turns nothing on")
	main.close_menu()
	await frames(3)
	tap(KEY_V)
	await frames(5)
	check(not screen.visible and not view.drone, "nor with the main screen's menu given focus")


func finish() -> void:
	print("RESULT %s (%d failures, %d errors logged in all)" % ["PASS" if failures == 0 else "FAIL", failures, errors.count()])
	quit(1 if failures else 0)
