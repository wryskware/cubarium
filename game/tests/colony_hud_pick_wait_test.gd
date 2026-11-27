extends SceneTree
## REV-LEFTOVERS: the colony HUD's own tools (the brush and the dev box) wait for the renderer's
## pick at a click's own picture pixel, as the plan view does (the UI review of 2026-11-26,
## finding 2), headless:
##   LIBGL_ALWAYS_SOFTWARE=1 timeout 270 godot --headless --path game --script res://tests/colony_hud_pick_wait_test.gd

const HudScene := preload("res://ui/colony/colony_hud.tscn")
const WORLD := Vector2i(20, 14)

var failed_checks := 0


class Session extends RefCounted:
	var snapshot := {"colonists": [], "designations": [], "plan": [], "beacons": [],
		"orders": {"levels": 5, "normal": 3}}
	var edits: Array[Dictionary] = []
	## Every `jobs_at` asked: its args.
	var asked_jobs: Array = []
	var replies := {}
	var ticket := 0

	func query(name: String, _args) -> Dictionary:
		match name:
			"colony":
				return snapshot.duplicate(true)
			"summary":
				return {"width": WORLD.x, "depth": WORLD.y, "topology": "torus", "voxel_m": 1.0}
			"clock":
				return {"day": 2, "hour": 8.0}
		return {"error": "unexpected synchronous query " + name}

	func query_send(name: String, args) -> int:
		if name == "jobs_at":
			asked_jobs.append(args)
			return answer({"target": "ground", "jobs": ["dig"]})
		return answer(query(name, args))

	func edit_send(payload: Dictionary) -> int:
		edits.append(payload["colony"].duplicate(true))
		return answer({"ok": true, "ids": [900 + edits.size()]})

	func answer(reply: Dictionary) -> int:
		ticket += 1
		replies[ticket] = reply
		return ticket

	func take_reply(id: int) -> Dictionary:
		if not replies.has(id):
			return {"state": "pending"}
		var reply: Dictionary = replies[id]
		replies.erase(id)
		return {"state": "ready", "reply": reply}

	func status() -> Dictionary:
		return {"running": true, "tick": 3, "paused": true, "speed": 1.0}


class Renderer extends RefCounted:
	func set_plan_mode(_on: bool) -> void:
		pass

	func set_plan_treatment(value: String) -> String:
		return value

	func set_plan_highlight(_cells: Array[Vector3i]) -> void:
		pass

	func detach() -> void:
		pass


## The world view with the renderer's pick replaced: `hit` is the newest frame's pick with the
## picture pixel it was sampled at (`at`), as the real `free_pick` reports it; `held` is where
## the HUD holds the pick.
class View extends "res://world/world_view.gd":
	var hit := {}
	var held := Vector2(-1, -1)

	func free_pick() -> Dictionary:
		return hit

	func picture_at(p: Vector2) -> Vector2:
		return p.floor()

	func hold_pick(at: Vector2) -> void:
		held = at

	func world_screen(_point: Vector3) -> Vector2:
		return Vector2(-1, -1)


class Fixture extends RefCounted:
	var viewport := SubViewport.new()
	var canvas := Control.new()
	var view := View.new()
	var renderer := Renderer.new()
	var session := Session.new()
	var hud = HudScene.instantiate()

	## The renderer's newest pick: `cell` (top face) sampled at picture pixel `at`.
	func pick(at: Vector2, cell: Vector3i) -> void:
		view.hit = {"at": Vector2i(at), "cell": cell, "face": 1, "sky": false}


func _initialize() -> void:
	run.call_deferred()


func run() -> void:
	var passed := 0
	var failed := 0
	for test: Callable in [test_stroke_acts_at_its_own_pixels, test_tool_change_drops_the_waiting_click,
			test_world_change_drops_the_waiting_click, test_dev_box_waits_for_its_pixels,
			test_a_pick_that_never_comes_is_given_up]:
		var before := failed_checks
		var f := setup()
		await test.call(f)
		f.hud.free()
		f.viewport.free()
		f.view.free()
		if failed_checks == before:
			passed += 1
			print("PASS ", test.get_method())
		else:
			failed += 1
			print("FAIL ", test.get_method())
	print("Colony HUD pick wait: %d passed, %d failed (%d failed checks)" % [passed, failed, failed_checks])
	quit(1 if failed else 0)


func setup() -> Fixture:
	var f := Fixture.new()
	f.viewport.size = Vector2i(1920, 1080)
	root.add_child(f.viewport)
	f.viewport.add_child(f.canvas)
	f.canvas.add_child(f.hud)
	f.hud.set_process(false)
	f.hud.get_node("PlanView").set_process(false)
	f.view.renderer = f.renderer
	f.hud.setup(f.session, f.view)
	f.hud.set_active(true)
	f.hud.refresh()
	return f


func check(ok: bool, message: String) -> void:
	if not ok:
		failed_checks += 1
		print("  ", message)


func button(f: Fixture, at: Vector2, down: bool) -> void:
	var event := InputEventMouseButton.new()
	event.position = at
	event.button_index = MOUSE_BUTTON_LEFT
	event.pressed = down
	f.hud.tool_input(event)


func motion(f: Fixture, at: Vector2) -> void:
	var event := InputEventMouseMotion.new()
	event.position = at
	f.hud.tool_input(event)


func frames(f: Fixture, n := 2, dt := 0.0) -> void:
	for i in n:
		f.hud._process(dt)


func paints(f: Fixture) -> Array:
	return f.session.edits.filter(func(e): return e.get("op") == "paint")


func arm(f: Fixture) -> void:
	if not f.hud.brush.armed:
		f.hud._toggle_brush()


# A quick move, press, drag and release: the stroke starts at the press pixel's cell and ends
# at the release pixel's, never at the cell the pointer was over before.
func test_stroke_acts_at_its_own_pixels(f: Fixture) -> void:
	arm(f)
	var stale := Vector3i(15, 2, 11)
	var at_press := Vector2(300, 300)
	var at_release := Vector2(380, 320)
	f.pick(Vector2(100, 100), stale)
	motion(f, at_press)
	button(f, at_press, true)
	frames(f)
	check(f.session.asked_jobs.is_empty(), "the press does not ask about the stale pick: %s" % [f.session.asked_jobs])
	check(f.view.held == at_press, "the pick is held at the press pixel: %s" % [f.view.held])
	f.pick(at_press, Vector3i(3, 2, 3))
	frames(f)
	check(f.session.asked_jobs.size() == 1 and f.session.asked_jobs[0].get("cell") == [3, 2, 3],
		"the press asks about its own pixel's cell: %s" % [f.session.asked_jobs])
	motion(f, at_release)
	button(f, at_release, false)
	frames(f)
	check(paints(f).is_empty(), "the release waits for its own pixel's pick: %s" % [f.session.edits])
	f.pick(at_release, Vector3i(6, 2, 4))
	frames(f)
	var sent := paints(f)
	check(sent.size() == 1, "exactly one stroke is sent: %s" % [f.session.edits])
	if sent.size() == 1:
		var cells: Array = sent[0].get("at", [])
		check(cells.has([3, 2, 3]) and cells.has([6, 2, 4]), "the stroke holds the press and release cells: %s" % [cells])
		check(not cells.has([15, 2, 11]), "the stale cell is not in the stroke: %s" % [cells])
	check(f.view.held == Vector2(-1, -1), "the pick follows the pointer again: %s" % [f.view.held])


# A click waiting for its pick when the brush is let go is dropped.
func test_tool_change_drops_the_waiting_click(f: Fixture) -> void:
	arm(f)
	var at := Vector2(500, 400)
	f.pick(Vector2(100, 100), Vector3i(15, 2, 11))
	button(f, at, true)
	button(f, at, false)
	f.hud._toggle_brush()
	f.pick(at, Vector3i(5, 2, 5))
	frames(f, 3)
	check(f.session.asked_jobs.is_empty() and paints(f).is_empty(),
		"a let-go brush acts on no waiting click: %s %s" % [f.session.asked_jobs, f.session.edits])
	check(f.view.held == Vector2(-1, -1), "the pick is let go with the click: %s" % [f.view.held])
	# Re-armed at once, the old click still does nothing.
	arm(f)
	frames(f, 3)
	check(f.session.asked_jobs.is_empty() and paints(f).is_empty(),
		"re-arming never brings the dropped click back: %s" % [f.session.edits])


func test_world_change_drops_the_waiting_click(f: Fixture) -> void:
	arm(f)
	var at := Vector2(520, 420)
	f.pick(Vector2(100, 100), Vector3i(15, 2, 11))
	button(f, at, true)
	button(f, at, false)
	f.hud.reset()
	arm(f)
	f.pick(at, Vector3i(5, 2, 5))
	frames(f, 3)
	check(f.session.asked_jobs.is_empty() and paints(f).is_empty(),
		"a click from the old world never acts in the new one: %s" % [f.session.edits])


# The dev box's corners are the press and release pixels' cells.
func test_dev_box_waits_for_its_pixels(f: Fixture) -> void:
	f.hud._set_dev_box("dig")
	var a := Vector2(600, 500)
	var b := Vector2(660, 520)
	f.pick(Vector2(100, 100), Vector3i(15, 2, 11))
	button(f, a, true)
	f.pick(a, Vector3i(3, 2, 3))
	frames(f)
	button(f, b, false)
	frames(f)
	check(f.session.edits.is_empty(), "the box waits for its release pixel's pick: %s" % [f.session.edits])
	f.pick(b, Vector3i(6, 2, 4))
	frames(f)
	check(f.session.edits.size() == 1, "exactly one box is sent: %s" % [f.session.edits])
	if f.session.edits.size() == 1:
		var box: Dictionary = f.session.edits[0].get("box", {})
		check(box.get("x") == [3, 4] and box.get("y") == [2, 2], "the box spans the two clicked cells: %s" % [box])


# The renderer never reports the click's pixel: the click gives up after its wait, with nothing sent.
func test_a_pick_that_never_comes_is_given_up(f: Fixture) -> void:
	arm(f)
	var at := Vector2(700, 600)
	f.pick(Vector2(100, 100), Vector3i(15, 2, 11))
	button(f, at, true)
	button(f, at, false)
	frames(f, 3, 0.5)
	check(f.session.asked_jobs.is_empty() and paints(f).is_empty(), "nothing acts on a pick that never came: %s" % [f.session.edits])
	check(f.view.held == Vector2(-1, -1), "the pick is let go after the wait: %s" % [f.view.held])
	f.pick(at, Vector3i(5, 2, 5))
	frames(f, 2)
	check(f.session.asked_jobs.is_empty(), "a given-up click stays given up: %s" % [f.session.asked_jobs])
