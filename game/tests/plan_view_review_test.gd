extends SceneTree
## REV-PLAN: the plan view's fixes for the review of 2026-11-26
## (design/7_Research/astra-ui-build-review-2026-11-26.md, findings 1, 2, 3, 4, 6, 9, 12, 14, 15),
## headless, with a session whose replies the test releases:
##   LIBGL_ALWAYS_SOFTWARE=1 timeout 270 godot --headless --path game --script res://tests/plan_view_review_test.gd

const HudScene := preload("res://ui/colony/colony_hud.tscn")
const Words := preload("res://ui/colony/colony_words.gd")
const Bindings := preload("res://ui/colony/colony_bindings.gd")
const WindowFit := preload("res://ui/window_fit.gd")
const WORLD := Vector2i(20, 14)
const ANCHOR := Vector2(810, 530)

var failed_checks := 0


class Session extends RefCounted:
	var snapshot := {"colonists": [], "designations": [], "plan": [], "beacons": [],
		"orders": {"levels": 5, "normal": 3}}
	var buildings: Array = []
	var cells := {}
	var edits: Array[Dictionary] = []
	var asked: Array[String] = []
	## While true, order_cells replies wait in `held` until `release_cells`.
	var hold_cells := false
	var held: Array = []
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
		asked.append(name)
		match name:
			"blueprint_preview":
				return answer({"cells": [], "error": null})
			"buildings":
				return answer({"buildings": buildings.duplicate(true)})
			"order_cells":
				var r := {"id": args.id, "cells": cells.get(args.id, [])}
				if hold_cells:
					ticket += 1
					held.append([ticket, r])
					return ticket
				return answer(r)
			"plan":
				return answer({"pieces": [], "chunks": []})
		return answer(query(name, args))

	func edit_send(payload: Dictionary) -> int:
		edits.append(payload["colony"].duplicate(true))
		return answer({"ok": true, "id": 900 + edits.size()})

	func answer(reply: Dictionary) -> int:
		ticket += 1
		replies[ticket] = reply
		return ticket

	func release_cells() -> void:
		for h in held:
			replies[h[0]] = h[1]
		held.clear()

	func take_reply(id: int) -> Dictionary:
		if not replies.has(id):
			return {"state": "pending"}
		var reply: Dictionary = replies[id]
		replies.erase(id)
		return {"state": "ready", "reply": reply}

	func status() -> Dictionary:
		return {"running": true, "tick": 3, "paused": true, "speed": 1.0}


class Renderer extends RefCounted:
	var highlight: Array[Vector3i] = []

	func set_plan_mode(_on: bool) -> void:
		pass

	func set_plan_treatment(value: String) -> String:
		return value

	func set_plan_highlight(cells: Array[Vector3i]) -> void:
		highlight = cells.duplicate()

	func detach() -> void:
		pass


## The world view with the renderer's pick replaced: `hit` is the newest frame's pick, with
## the picture pixel it was sampled at (`at`), as the real `free_pick` reports it.
class View extends "res://world/world_view.gd":
	var hit := {}

	func free_pick() -> Dictionary:
		return hit

	func picture_at(p: Vector2) -> Vector2:
		return p.floor()

	func world_screen(_point: Vector3) -> Vector2:
		return ANCHOR


class Fixture extends RefCounted:
	var viewport := SubViewport.new()
	var canvas := Control.new()
	var view := View.new()
	var renderer := Renderer.new()
	var session := Session.new()
	var hud = HudScene.instantiate()
	var plan: PlanView

	func detail(path: String) -> Control:
		return plan.get_node("Detail/Margin/List/" + path)

	## The renderer's newest pick: `cell` (top face) sampled at picture pixel `at`.
	func pick(at: Vector2, cell: Vector3i) -> void:
		view.hit = {"at": Vector2i(at), "cell": cell, "face": 1, "sky": false}


func _initialize() -> void:
	run.call_deferred()


func run() -> void:
	var passed := 0
	var failed := 0
	for test: Callable in [test_cancel_and_priority_act_on_the_selected_piece,
			test_placement_waits_for_the_pick_at_its_own_pixel, test_viewport_click_waits_for_its_pixel,
			test_no_cell_poll_while_open,
			test_long_order_lists_keep_actions_on_screen, test_blueprint_dots_go_with_the_placement,
			test_contents_rebuild_only_on_change, test_hidden_hud_keys_stay_out,
			test_wall_axis_across_the_seam, test_log_follows_past_forty]:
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
	print("Plan view review fixes: %d passed, %d failed (%d failed checks)" % [passed, failed, failed_checks])
	quit(1 if failed else 0)


func setup(screen := Vector2i(1920, 1080)) -> Fixture:
	var f := Fixture.new()
	f.viewport.size = screen
	root.add_child(f.viewport)
	f.viewport.add_child(f.canvas)
	# The app's whole-UI fit (main.gd's `_fit_ui`), so small windows measure as the app shows them.
	WindowFit.apply(f.canvas, Vector2(screen))
	f.canvas.add_child(f.hud)
	f.plan = f.hud.get_node("PlanView")
	f.hud.set_process(false)
	f.plan.set_process(false)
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


func key(f: Fixture, code: Key) -> bool:
	var event := InputEventKey.new()
	event.physical_keycode = code
	event.pressed = true
	return f.hud.tool_key(event)


func frames(f: Fixture, n := 2, dt := 0.0) -> void:
	for i in n:
		f.plan._process(dt)


func ops(f: Fixture, op: String) -> Array:
	return f.session.edits.filter(func(e): return e.get("op") == op)


func row_for(f: Fixture, id: int) -> BaseButton:
	var entries: Array = f.plan.filtered(f.plan.orders())
	var rows: Array = f.detail("RowsFade/RowsScroll/Rows").get_children().filter(func(r): return not r.is_queued_for_deletion()) \
		if f.plan.has_node("Detail/Margin/List/RowsFade") else f.detail("Rows").get_children().filter(func(r): return not r.is_queued_for_deletion())
	for i in entries.size():
		if int(entries[i]["id"]) == id and i < rows.size():
			return rows[i]
	return null


# --- finding 1 ---------------------------------------------------------------------------------

func test_cancel_and_priority_act_on_the_selected_piece(f: Fixture) -> void:
	const A := 701
	const B := 702
	const C := 703
	var cells_a := [[2, 2, 2], [3, 2, 2]]
	var cells_b := [[9, 2, 9]]
	var cells_c := [[14, 2, 4], [14, 3, 4]]
	f.session.snapshot.plan = [{"id": A, "cells": 2, "done": 0}, {"id": B, "cells": 1, "done": 0},
		{"id": C, "cells": 2, "done": 0}]
	f.session.cells = {A: cells_a, B: cells_b, C: cells_c}
	f.hud.refresh()
	f.hud.set_plan_open(true, "orders")
	frames(f)
	f.session.hold_cells = true
	var row_a := row_for(f, A)
	check(row_a != null, "piece A is listed")
	if row_a == null:
		return
	row_a.pressed.emit()
	f.session.release_cells()
	frames(f)
	check(f.renderer.highlight.size() == 2, "A's cells arrive and go white")
	var row_b := row_for(f, B)
	row_b.pressed.emit()
	frames(f)
	check(f.renderer.highlight.is_empty() or f.renderer.highlight.size() == 1,
		"selecting B never leaves A's highlight standing")
	f.session.edits.clear()
	(f.detail("Priority/Dots") as NeonPriorityDots).choose(4)
	(f.detail("Actions/Button") as BaseButton).pressed.emit()
	frames(f)
	var touched_a := f.session.edits.filter(func(e): return e.get("cells") == cells_a)
	check(touched_a.is_empty(), "priority and Cancel before B's cells arrive never touch A: %s" % [f.session.edits])
	f.session.release_cells()
	frames(f, 3)
	f.session.release_cells()
	frames(f, 3)
	var pri := ops(f, "plan_priority")
	var clear := ops(f, "plan_clear")
	check(pri.size() == 1 and pri[0].get("cells") == cells_b and int(pri[0].get("dots", 0)) == 5,
		"the priority goes to B's cells once they arrive: %s" % [f.session.edits])
	check(clear.size() == 1 and clear[0].get("cells") == cells_b,
		"Cancel clears B's cells once they arrive: %s" % [f.session.edits])
	# First selection: Cancel before any cells came still clears that piece (never silently nothing).
	f.session.edits.clear()
	var row_c := row_for(f, C)
	check(row_c != null, "piece C is listed")
	if row_c == null:
		return
	row_c.pressed.emit()
	(f.detail("Actions/Button") as BaseButton).pressed.emit()
	f.session.release_cells()
	frames(f, 3)
	f.session.release_cells()
	frames(f, 3)
	clear = ops(f, "plan_clear")
	check(clear.size() == 1 and clear[0].get("cells") == cells_c, "a first-selection Cancel clears C: %s" % [f.session.edits])
	# A new world: an action waiting for its cells is dropped with the old world.
	f.session.edits.clear()
	f.hud.set_plan_open(true, "orders")
	frames(f)
	row_for(f, A).pressed.emit()
	(f.detail("Actions/Button") as BaseButton).pressed.emit()
	f.hud.reset()
	f.session.release_cells()
	f.hud.set_plan_open(true, "orders")
	frames(f, 3)
	check(ops(f, "plan_clear").is_empty(), "an action from the old world never lands in the new one: %s" % [f.session.edits])


# --- finding 2 ---------------------------------------------------------------------------------

func test_placement_waits_for_the_pick_at_its_own_pixel(f: Fixture) -> void:
	f.hud.set_plan_open(true, "build")
	var old_cell := Vector3i(3, 2, 3)
	var new_cell := Vector3i(11, 2, 7)
	f.pick(Vector2(100, 100), old_cell)
	f.plan.rows.store.button_pressed = true
	# A quick move and click: the renderer still reports the pick at the old pixel.
	var at := Vector2(300, 300)
	motion(f, at)
	button(f, at, true)
	button(f, at, false)
	check(ops(f, "blueprint").is_empty(), "no placement from the previous pointer's pick: %s" % [f.session.edits])
	frames(f)
	check(ops(f, "blueprint").is_empty(), "still none while the pick is the old pixel's")
	f.pick(at, new_cell)
	frames(f, 3)
	var placed := ops(f, "blueprint")
	check(placed.size() == 1 and placed[0].get("at") == [11, 2, 7],
		"exactly one placement, at the clicked pixel's cell: %s" % [placed])

	# A drag released before the pick reaches the release pixel ends at the release's cell.
	f.session.edits.clear()
	f.plan.rows.fill.button_pressed = true
	var from := Vector2(400, 400)
	f.pick(from, Vector3i(6, 2, 4))
	button(f, from, true)
	var to := Vector2(460, 430)
	motion(f, to)
	button(f, to, false)
	frames(f)
	check(ops(f, "plan").is_empty(), "a drag's release waits for its own pixel's pick: %s" % [f.session.edits])
	f.pick(to, Vector3i(8, 2, 6))
	frames(f, 3)
	var plans := ops(f, "plan")
	check(plans.size() == 1 and plans[0].get("box") == {"x": [6, 3], "y": [3, 3], "z": [4, 3]},
		"exactly one fill over the press-to-release box: %s" % [plans])

	# A click whose pick has not come when the tool changes is dropped.
	f.session.edits.clear()
	f.plan.rows.store.button_pressed = true
	var late := Vector2(700, 640)
	button(f, late, true)
	button(f, late, false)
	f.plan.rows.shelter.button_pressed = true
	f.pick(late, Vector3i(5, 2, 5))
	frames(f, 3)
	check(ops(f, "blueprint").is_empty(), "a tool change drops the waiting click: %s" % [f.session.edits])
	# And a new world drops it too.
	f.plan.rows.store.button_pressed = true
	var other := Vector2(720, 660)
	button(f, other, true)
	button(f, other, false)
	f.hud.reset()
	f.hud.set_plan_open(true, "build")
	f.plan.rows.store.button_pressed = true
	f.pick(other, Vector3i(5, 2, 5))
	frames(f, 3)
	check(ops(f, "blueprint").is_empty(), "a world change drops the waiting click: %s" % [f.session.edits])


## The review's proposed test 2, through the viewport: the events reach the world view as the
## app's input does, and the view hands them to the HUD and the plan view.
func test_viewport_click_waits_for_its_pixel(f: Fixture) -> void:
	f.view.set_process(false)
	f.canvas.add_child(f.view)
	f.canvas.move_child(f.view, 0)
	f.view.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	f.view.tool = f.hud
	f.hud.set_plan_open(true, "build")
	f.plan.rows.store.button_pressed = true
	await process_frame
	# A point over the world, clear of the plan view's frames.
	var at := Vector2(1000, 600)
	f.pick(at - Vector2(220, 0), Vector3i(3, 2, 3))
	var move := InputEventMouseMotion.new()
	move.position = at
	move.global_position = at
	f.viewport.push_input(move)
	for down in [true, false]:
		var b := InputEventMouseButton.new()
		b.position = at
		b.global_position = at
		b.button_index = MOUSE_BUTTON_LEFT
		b.pressed = down
		f.viewport.push_input(b)
	frames(f)
	check(ops(f, "blueprint").is_empty(), "through the viewport, no placement from the stale pick: %s" % [f.session.edits])
	f.pick(at, Vector3i(12, 2, 9))
	frames(f, 3)
	var placed := ops(f, "blueprint")
	check(placed.size() == 1 and placed[0].get("at") == [12, 2, 9],
		"through the viewport, one placement at the clicked pixel's cell: %s" % [placed])
	f.canvas.remove_child(f.view)


# --- finding 3 ---------------------------------------------------------------------------------

func test_no_cell_poll_while_open(f: Fixture) -> void:
	f.session.snapshot.plan = [{"id": 801, "cells": 3, "done": 0, "centre": [4.5, 3.0, 5.5], "material": null, "priority": 4},
		{"id": 802, "cells": 2, "done": 0, "centre": [9.5, 3.0, 2.5], "material": "stone", "priority": 2}]
	f.hud.refresh()
	for tab in ["beacons", "orders", "build"]:
		f.hud.set_plan_open(true, tab)
		for i in 4:
			f.plan._process(f.plan.READ_S)
	check(not ("plan" in f.session.asked), "the open plan view never asks for every planned cell: %s" % [f.session.asked])
	var by_id := {}
	for e in f.plan.orders():
		by_id[int(e["id"])] = e
	check(by_id.has(801) and by_id[801]["name"] == Words.PLAN["piece_dig"] and int(by_id[801]["priority"]) == 4,
		"an all-dig piece is named and ranked from its summary: %s" % [by_id.get(801)])
	check(by_id.has(802) and by_id[802]["name"] == Words.PLAN["piece_fill"] and int(by_id[802]["priority"]) == 2,
		"a fill piece is named and ranked from its summary: %s" % [by_id.get(802)])
	check(f.plan.get_node("Tags").has_node("Tag_piece801"), "a piece's tag is placed from its summary's centre")


# --- finding 4 ---------------------------------------------------------------------------------

func test_long_order_lists_keep_actions_on_screen(f: Fixture) -> void:
	# A small window, under the app's whole-UI fit.
	f.hud.free()
	f.viewport.free()
	f.view.free()
	var g := setup(Vector2i(1280, 720))
	f.viewport = g.viewport
	f.hud = g.hud
	f.view = g.view
	var designations := []
	for i in 60:
		designations.append({"id": 1000 + i, "kind": "dig", "priority": 3, "status": "open"})
	g.session.snapshot.designations = designations
	g.hud.refresh()
	g.hud.set_plan_open(true, "orders")
	frames(g)
	await process_frame
	var last := row_for(g, 1059)
	check(last != null, "the last order has a row")
	if last == null:
		return
	last.pressed.emit()
	frames(g)
	await process_frame
	await process_frame
	var screen: Rect2 = g.plan.get_global_rect()
	var actions := g.detail("Actions/Button")
	var dots := g.detail("Priority/Dots")
	check(actions.is_visible_in_tree() and screen.encloses(actions.get_global_rect()),
		"Cancel stays on screen with 60 orders: %s in %s" % [actions.get_global_rect(), screen])
	check(dots.is_visible_in_tree() and screen.encloses(dots.get_global_rect()),
		"the priority dots stay on screen with 60 orders: %s" % [dots.get_global_rect()])
	check(screen.encloses((g.plan.get_node("Detail") as Control).get_global_rect()), "the detail frame fits the window")
	# The picked row's list (rows are rebuilt on a pick: find it again).
	last = row_for(g, 1059)
	var scroll := last.get_parent().get_parent() as ScrollContainer if last != null else null
	check(scroll != null and scroll.size.y < (last.get_parent() as Control).size.y,
		"the rows scroll in a list shorter than they are")
	check(scroll != null and screen.encloses(scroll.get_global_rect()), "the scrolling list itself is on screen")


# --- finding 6 ---------------------------------------------------------------------------------

func test_blueprint_dots_go_with_the_placement(f: Fixture) -> void:
	f.hud.set_plan_open(true, "build")
	f.plan.rows.store.button_pressed = true
	(f.detail("Priority/Dots") as NeonPriorityDots).choose(4)
	f.pick(ANCHOR, Vector3i(7, 2, 5))
	button(f, ANCHOR, true)
	button(f, ANCHOR, false)
	frames(f)
	var placed := ops(f, "blueprint")
	check(placed.size() == 1 and int(placed[0].get("priority", 0)) == 5,
		"the chosen dots go with the blueprint edit: %s" % [placed])
	f.session.buildings = [{"id": 901, "orders": [911, 912]}]
	f.hud.set_plan_open(false)
	f.hud.set_plan_open(true, "orders")
	for i in 3:
		f.plan._process(f.plan.READ_S)
	check(ops(f, "priority").is_empty(), "no later priority edits follow the placement: %s" % [f.session.edits])


# --- finding 9 ---------------------------------------------------------------------------------

func test_contents_rebuild_only_on_change(f: Fixture) -> void:
	f.session.snapshot.designations = [{"id": 1201, "kind": "dig", "priority": 3, "status": "open", "at": [1.0, 0.5, 1.0], "blocked": "flooded"}]
	f.hud.refresh()
	f.hud.set_plan_open(true, "orders")
	frames(f, 2)
	var builds = f.plan.get("content_builds")
	check(builds != null, "the plan view publishes how often it rebuilt its contents")
	if builds == null:
		return
	frames(f, 10)
	check(f.plan.content_builds == builds, "unchanged frames rebuild nothing (%d -> %d)" % [builds, f.plan.content_builds])
	f.plan.rows.f_stuck.button_pressed = true
	frames(f, 2)
	check(f.plan.content_builds > builds, "a filter change rebuilds")
	builds = f.plan.content_builds
	f.hud.visible = false
	f.session.snapshot.designations.append({"id": 1202, "kind": "dig", "priority": 3, "status": "open", "blocked": "flooded"})
	f.hud.refresh()
	frames(f, 5)
	check(f.plan.content_builds == builds, "behind another page nothing is rebuilt")
	f.hud.visible = true
	frames(f, 2)
	check(f.plan.content_builds > builds, "shown again, the new reply is shown")


# --- finding 12 --------------------------------------------------------------------------------

func test_hidden_hud_keys_stay_out(f: Fixture) -> void:
	f.session.snapshot.designations = [{"id": 1301, "kind": "dig", "priority": 2, "status": "open", "at": [1.0, 0.5, 1.0], "cells": 1}]
	f.hud.refresh()
	motion(f, ANCHOR)
	f.hud._process(0.0)
	check(f.hud.hovered.has("designation"), "fixture: the order's mark is hovered in the HUD")
	var up: Key = Bindings.KEYS["dots_up"][0]
	key(f, KEY_TAB)
	check(f.hud.plan_open(), "Tab opens the plan view")
	f.session.edits.clear()
	key(f, up)
	check(ops(f, "priority").is_empty(), "a priority key in the plan view never edits the HUD's last hovered order: %s" % [f.session.edits])
	check(not f.hud.hovered.has("designation"), "entering the plan view forgets the HUD's hover")


# --- finding 14 --------------------------------------------------------------------------------

func test_wall_axis_across_the_seam(f: Fixture) -> void:
	f.hud.set_plan_open(true, "build")
	f.plan.rows.wall.button_pressed = true
	var rows: int = f.plan.wall_rows
	for example in [
		# Across x's seam (19 -> 0 is one cell) and six cells along z: a z run.
		[Vector3i(19, 2, 3), Vector3i(0, 2, 9), {"x": [19, 1], "y": [3, 3 + rows - 1], "z": [3, 7]}],
		# Across z's seam on the torus (13 -> 0 is one cell) and six along x: an x run.
		[Vector3i(5, 2, 13), Vector3i(11, 2, 0), {"x": [5, 7], "y": [3, 3 + rows - 1], "z": [13, 1]}],
	]:
		f.session.edits.clear()
		var a := Vector2(200, 200)
		var b := Vector2(260, 240)
		f.pick(a, example[0])
		button(f, a, true)
		f.pick(b, example[1])
		motion(f, b)
		button(f, b, false)
		frames(f)
		var plans := ops(f, "plan")
		check(plans.size() == 1 and plans[0].get("box") == example[2],
			"a wall from %s to %s runs %s, got %s" % [example[0], example[1], example[2], plans])


# --- finding 15 --------------------------------------------------------------------------------

func test_log_follows_past_forty(f: Fixture) -> void:
	f.hud.set_plan_open(true, "build")
	var lines := f.plan.get_node("Log/Margin/List/Lines")
	for i in 45:
		f.hud._log_lost("lost_edit", "reason %d" % i, "")
		frames(f, 1)
		await process_frame
		var shown := lines.get_children().filter(func(l): return not l.is_queued_for_deletion())
		var newest: String = Words.line(f.hud.entries.back())
		if shown.is_empty() or (shown.back() as Label).text != newest:
			check(false, "after entry %d the plan view's log shows the newest line" % (i + 1))
			return
