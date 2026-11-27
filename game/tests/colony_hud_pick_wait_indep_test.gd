extends SceneTree
## REV-LEFTOVERS-TESTS (independent pass on the HUD brush's pick wait, rev-leftovers af50feebf).
## The requirement: a press or release acts on the cell under the pointer at that moment, never
## on an older rendered pick; two quick clicks act in order, each at its own pixel; a waiting
## click is dropped and never acts later when the tool is let go or changed (right click, Esc,
## the dev box), the plan view opens or the HUD goes inactive; a click is not given up while
## its pick is merely a frame or two late; the view's pick hold is released whenever nothing
## waits, and one owner of the shared helper letting go never frees another owner's hold.
## Headless, over doubles of the session and the renderer's pick:
##   LIBGL_ALWAYS_SOFTWARE=1 timeout 270 godot --headless --path game --script res://tests/colony_hud_pick_wait_indep_test.gd

const HudScene := preload("res://ui/colony/colony_hud.tscn")
const PickClicks := preload("res://ui/colony/pick_clicks.gd")
const WORLD := Vector2i(20, 14)
const NONE := Vector2(-1, -1)
## One displayed frame at 60 fps.
const FRAME_S := 1.0 / 60.0
## A cell the pointer was over before the click (the older rendered pick).
const STALE := Vector3i(15, 2, 11)

var failed_checks := 0


class Session extends RefCounted:
	var snapshot := {"colonists": [], "designations": [], "plan": [], "beacons": [],
		"orders": {"levels": 5, "normal": 3}}
	var edits: Array[Dictionary] = []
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
## picture pixel it was sampled at (`at`); `held` is where the pick is held.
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

	func pick(at: Vector2, cell: Vector3i) -> void:
		view.hit = {"at": Vector2i(at), "cell": cell, "face": 1, "sky": false}


func _initialize() -> void:
	run.call_deferred()


func run() -> void:
	var passed := 0
	var failed := 0
	var tests: Array[Callable] = [test_two_quick_strokes_act_in_order_at_their_own_pixels,
		test_a_pick_a_few_frames_late_still_acts]
	for cause in ["right_click", "escape", "dev_box", "plan_view", "inactive"]:
		tests.append(test_a_drop_cause.bind(cause))
	for test: Callable in tests:
		var before := failed_checks
		var f := setup()
		await test.call(f)
		f.hud.free()
		f.viewport.free()
		f.view.free()
		var name := test.get_method() + (" " + str(test.get_bound_arguments()) if test.get_bound_arguments_count() > 0 else "")
		if failed_checks == before:
			passed += 1
			print("PASS ", name)
		else:
			failed += 1
			print("FAIL ", name)
	var before_helper := failed_checks
	test_one_owner_letting_go_keeps_anothers_hold()
	if failed_checks == before_helper:
		passed += 1
		print("PASS test_one_owner_letting_go_keeps_anothers_hold")
	else:
		failed += 1
		print("FAIL test_one_owner_letting_go_keeps_anothers_hold")
	print("Colony HUD pick wait (independent): %d passed, %d failed (%d failed checks)" % [passed, failed, failed_checks])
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


func button(f: Fixture, at: Vector2, down: bool, index := MOUSE_BUTTON_LEFT) -> void:
	var event := InputEventMouseButton.new()
	event.position = at
	event.button_index = index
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


func asked_cells(f: Fixture) -> Array:
	return f.session.asked_jobs.map(func(a): return a.get("cell"))


func arm(f: Fixture) -> void:
	if not f.hud.brush.armed:
		f.hud._toggle_brush()


func v(c: Vector3i) -> Array:
	return [c.x, c.y, c.z]


# Two strokes made quickly, all four buttons before any pick at their pixels: each press asks
# about its own cell and each stroke holds its own two cells, the first stroke sent first; the
# pick is held at each waiting click's pixel in turn, and let go at the end.
func test_two_quick_strokes_act_in_order_at_their_own_pixels(f: Fixture) -> void:
	arm(f)
	var px := [Vector2(300, 300), Vector2(360, 310), Vector2(900, 600), Vector2(960, 640)]
	var cells := [Vector3i(3, 2, 3), Vector3i(6, 2, 4), Vector3i(12, 2, 9), Vector3i(16, 2, 10)]
	f.pick(Vector2(100, 100), STALE)
	for k in 4:
		motion(f, px[k])
		button(f, px[k], k % 2 == 0)
	frames(f, 1)
	check(f.session.asked_jobs.is_empty() and f.session.edits.is_empty(), "nothing acts on the stale pick: %s %s" % [f.session.asked_jobs, f.session.edits])
	check(f.view.held == px[0], "the pick is held at the first press's pixel: %s" % [f.view.held])
	f.pick(px[0], cells[0])
	frames(f, 2)
	check(asked_cells(f) == [v(cells[0])], "the first press asks about its own cell only: %s" % [asked_cells(f)])
	check(paints(f).is_empty(), "the first release still waits: %s" % [f.session.edits])
	check(f.view.held == px[1], "the pick is held at the first release's pixel: %s" % [f.view.held])
	f.pick(px[1], cells[1])
	frames(f, 2)
	check(paints(f).size() == 1, "the first stroke is sent alone: %s" % [f.session.edits])
	check(asked_cells(f) == [v(cells[0])], "the second press has not acted yet: %s" % [asked_cells(f)])
	check(f.view.held == px[2], "the pick is held at the second press's pixel: %s" % [f.view.held])
	f.pick(px[2], cells[2])
	frames(f, 2)
	check(asked_cells(f) == [v(cells[0]), v(cells[2])], "the second press asks about its own cell: %s" % [asked_cells(f)])
	check(f.view.held == px[3], "the pick is held at the second release's pixel: %s" % [f.view.held])
	f.pick(px[3], cells[3])
	frames(f, 2)
	var sent := paints(f)
	check(sent.size() == 2, "two strokes are sent: %s" % [f.session.edits])
	if sent.size() == 2:
		var one: Array = sent[0].get("at", [])
		var two: Array = sent[1].get("at", [])
		check(one.has(v(cells[0])) and one.has(v(cells[1])), "the first stroke holds its press and release cells: %s" % [one])
		check(not one.has(v(cells[2])) and not one.has(v(cells[3])) and not one.has(v(STALE)), "and no cell of the second or the stale pick: %s" % [one])
		check(two.has(v(cells[2])) and two.has(v(cells[3])), "the second stroke holds its press and release cells: %s" % [two])
		check(not two.has(v(cells[0])) and not two.has(v(cells[1])) and not two.has(v(STALE)), "and no cell of the first or the stale pick: %s" % [two])
	check(f.view.held == NONE, "nothing waits: the pick is let go: %s" % [f.view.held])


# The renderer's pick comes three displayed frames after the press: the press still acts there.
func test_a_pick_a_few_frames_late_still_acts(f: Fixture) -> void:
	arm(f)
	var at := Vector2(420, 380)
	f.pick(Vector2(100, 100), STALE)
	button(f, at, true)
	frames(f, 3, FRAME_S)
	check(f.session.asked_jobs.is_empty(), "the press waits: %s" % [f.session.asked_jobs])
	f.pick(at, Vector3i(4, 2, 7))
	frames(f, 1, FRAME_S)
	check(asked_cells(f) == [[4, 2, 7]], "a pick a few frames late is still taken: %s" % [asked_cells(f)])
	check(f.view.held == NONE, "and the pick is let go once it is: %s" % [f.view.held])


# A press waiting for its pick when `cause` lets the brush go. The hold is let go at once, and
# after the brush is armed again the click's own pick arriving does nothing: the dropped click
# never acts later.
func test_a_drop_cause(f: Fixture, cause: String) -> void:
	arm(f)
	var at := Vector2(640, 420)
	f.pick(Vector2(100, 100), STALE)
	motion(f, at)
	button(f, at, true)
	check(f.view.held == at, "fixture: the press waits, the pick held at its pixel: %s" % [f.view.held])
	match cause:
		"right_click":
			button(f, at, true, MOUSE_BUTTON_RIGHT)
			button(f, at, false, MOUSE_BUTTON_RIGHT)
		"escape":
			f.hud.escape()
		"dev_box":
			f.hud._set_dev_box("dig")
		"plan_view":
			f.hud.set_plan_open(true)
		"inactive":
			f.hud.set_active(false)
	check(not f.hud.brush.armed, "fixture: %s lets the brush go" % cause)
	check(f.view.held == NONE, "%s lets the pick go with the waiting click: %s" % [cause, f.view.held])
	# Back to the brush, then the old click's own pick comes.
	match cause:
		"dev_box":
			f.hud._set_dev_box("")
		"plan_view":
			f.hud.set_plan_open(false)
		"inactive":
			f.hud.set_active(true)
	arm(f)
	f.pick(at, Vector3i(5, 2, 5))
	frames(f, 3, FRAME_S)
	check(f.session.asked_jobs.is_empty() and paints(f).is_empty(),
		"after %s the dropped press never acts: %s %s" % [cause, f.session.asked_jobs, f.session.edits])
	check(f.view.held == NONE, "after %s nothing holds the pick: %s" % [cause, f.view.held])


# Two owners of the helper on one view (the HUD's and the plan view's): the one with nothing
# waiting letting go leaves the other's hold in place; the holder letting go frees it.
func test_one_owner_letting_go_keeps_anothers_hold() -> void:
	var view := View.new()
	var got := []
	var a := PickClicks.new(func(pressed, pick, data): got.append(["a", pressed, pick.get("cell"), data]))
	var b := PickClicks.new(func(pressed, pick, data): got.append(["b", pressed, pick.get("cell"), data]))
	a.view = view
	b.view = view
	view.hit = {"at": Vector2i(10, 10), "cell": STALE, "face": 1}
	a.add(true, Vector2(50, 60), "a1")
	check(a.waiting() and view.held == Vector2(50, 60), "fixture: a waits, holding the pick: %s" % [view.held])
	b.drop()
	b.tick(FRAME_S)
	check(view.held == Vector2(50, 60), "b letting go keeps a's hold: %s" % [view.held])
	view.hit = {"at": Vector2i(50, 60), "cell": Vector3i(1, 2, 3), "face": 1}
	a.tick(FRAME_S)
	check(got == [["a", true, Vector3i(1, 2, 3), "a1"]], "a's click is handed on once, with its own pick: %s" % [got])
	check(not a.waiting() and view.held == NONE, "and a lets the pick go: %s" % [view.held])
	view.free()
