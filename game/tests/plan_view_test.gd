extends SceneTree
## PLAN-VIEW: the plan view's behaviour, headless, with a fake session and view:
##   LIBGL_ALWAYS_SOFTWARE=1 timeout 270 godot --headless --path game --script res://tests/plan_view_test.gd
## Entering and leaving restore the HUD and the render mode; each Build tool places what it
## names; a beacon is placed, edited and removed; an order picked in Orders is highlighted and
## can be cancelled.

const HudScene := preload("res://ui/colony/colony_hud.tscn")

var failures := 0


class FakeSession:
	extends RefCounted
	var replies := {}
	var edits: Array = []
	var asked: Array = []
	## The reply the next edits get (default: applied).
	var edit_reply := {"ok": true, "id": 7, "count": 1, "error": null, "ids": []}
	var _next := 0
	var _answers := {}
	func query(name: String, _args) -> Variant:
		return replies.get(name, {"error": "unknown query %s" % name})
	func query_send(name: String, args) -> int:
		asked.append([name, args])
		return _ticket(query(name, args))
	func edit_send(p: Dictionary) -> int:
		edits.append(p)
		return _ticket(edit_reply)
	func take_reply(ticket: int) -> Dictionary:
		var a: Dictionary = _answers.get(ticket, {"state": "lost", "why": "unknown"})
		_answers.erase(ticket)
		return a
	func _ticket(r) -> int:
		_next += 1
		_answers[_next] = {"state": "ready", "reply": r}
		return _next
	func status() -> Dictionary:
		return {"tick": 1, "paused": false, "speed": 1.0}


class FakeView:
	extends RefCounted
	var now := {}
	var plan_mode := false
	var treatment := ""
	var highlight: Array = []
	func free_pick() -> Dictionary:
		return now
	func world_screen(p: Vector3) -> Vector2:
		return Vector2(p.x * 10.0, p.z * 10.0)
	func animal_screen(_id: int) -> Vector2:
		return Vector2(-1, -1)
	func set_focus(_p: Vector3) -> void:
		pass
	func follow(_id: int) -> void:
		pass
	func set_plan_mode(on: bool) -> void:
		plan_mode = on
	func set_plan_treatment(t: String) -> String:
		treatment = t
		return ""
	func set_plan_highlight(cells: Array) -> void:
		highlight = cells.duplicate()


func _initialize() -> void:
	run()


func run() -> void:
	await test_enter_and_leave()
	await test_build_tools()
	await test_beacon()
	await test_orders()
	if failures == 0:
		print("plan_view_test: all passed")
	else:
		print("plan_view_test: %d FAILED" % failures)
	quit(1 if failures > 0 else 0)


func check(ok: bool, what: String) -> void:
	if not ok:
		failures += 1
		print("  FAIL " + what)


func make_hud(colony := {}) -> Array:
	var session := FakeSession.new()
	var view := FakeView.new()
	session.replies["summary"] = {"voxel_m": 0.125, "width": 64, "depth": 64}
	session.replies["clock"] = {"day": 1, "hour": 6.0}
	var c := {"orders": {"levels": 5, "normal": 3}, "colonists": [], "designations": []}
	c.merge(colony, true)
	session.replies["colony"] = c
	session.replies["buildings"] = {"buildings": []}
	session.replies["plan"] = {"pieces": [], "chunks": []}
	var hud = HudScene.instantiate()
	root.add_child(hud)
	await process_frame
	hud.setup(session, view)
	hud.set_active(true)
	hud.refresh()
	return [hud, session, view]


func key(code: Key) -> InputEventKey:
	var k := InputEventKey.new()
	k.physical_keycode = code
	k.pressed = true
	return k


func click(hud, at: Vector2, pressed: bool) -> bool:
	var e := InputEventMouseButton.new()
	e.button_index = MOUSE_BUTTON_LEFT
	e.pressed = pressed
	e.position = at
	return hud.tool_input(e)


func last_edit(session) -> Dictionary:
	return session.edits.back()["colony"] if not session.edits.is_empty() else {}


func test_enter_and_leave() -> void:
	var made: Array = await make_hud()
	var hud = made[0]
	var view = made[2]
	check(not hud.plan_open() and not view.plan_mode, "enter: closed at first, normal picture")
	check(hud.tool_key(key(KEY_TAB)) and hud.plan_open() and view.plan_mode and view.treatment == hud.plan.treatment,
		"enter: Tab opens it, plan mode on in the set treatment")
	check(hud.plan.visible and not hud.tools.visible and not hud.clock.visible and not hud.log_line.visible,
		"enter: the plan view's frames replace the HUD's")
	check(hud.tool_key(key(KEY_TAB)) and not hud.plan_open() and not view.plan_mode, "leave: Tab leaves, normal picture back")
	check(not hud.plan.visible and hud.tools.visible and hud.clock.visible and hud.log_line.visible, "leave: the HUD's frames are back")
	check(hud.tool_key(key(KEY_2)) and hud.plan_open() and hud.plan.tab == "beacons", "enter: 2 opens it on Beacons")
	hud.set_plan_open(false)
	hud.tools.get_node("Margin/List/Build").button_pressed = true
	check(hud.plan_open() and hud.plan.tab == "build", "enter: the HUD's Build row opens it on Build")
	check(hud.tool_key(key(KEY_1)) and hud.plan.tool == "store", "inside: 1 arms the store, not the HUD")
	check(hud.escape() and hud.plan_open() and hud.plan.tool == "", "Esc: first lets the tool go")
	check(hud.escape() and not hud.plan_open() and not view.plan_mode and hud.tools.visible, "Esc: then leaves")
	hud.set_plan_open(true)
	hud.plan.get_node("Head/Leave/Margin/Button").pressed.emit()
	check(not hud.plan_open() and not view.plan_mode, "leave: Leave plan view")
	hud.set_plan_open(true)
	hud.set_active(false)
	check(not hud.plan_open() and not view.plan_mode, "leave: colony mode off leaves it")
	hud.queue_free()
	await process_frame


func test_build_tools() -> void:
	var made: Array = await make_hud()
	var hud = made[0]
	var session = made[1]
	var view = made[2]
	hud.set_plan_open(true, "build")
	view.now = {"cell": Vector3i(10, 5, 12), "face": 1}
	for k in [[KEY_1, "store"], [KEY_2, "shelter"], [KEY_3, "hunters_rack"], [KEY_4, "latrine"]]:
		hud.tool_key(key(k[0]))
		click(hud, Vector2(300, 300), true)
		click(hud, Vector2(300, 300), false)
		var e := last_edit(session)
		check(e.get("op") == "blueprint" and e.get("kind") == k[1] and e.get("at") == [10, 5, 12] and e.get("face") == [0, 1, 0],
			"build: %s places its blueprint where pointed (%s)" % [k[1], e])
		hud.tool_key(key(k[0]))
	check(session.edits[1]["colony"].get("wall") == "timber", "build: the shelter takes the material arrow's wall")
	hud.plan.arm("shelter")
	hud.plan.get_node("Detail/Margin/List/Material/Arrows").choose(1)
	click(hud, Vector2(300, 300), true)
	check(last_edit(session).get("wall") == "stone", "build: the arrow's next material reaches the edit")
	hud.plan.arm("")
	hud.tool_key(key(KEY_5))
	click(hud, Vector2(300, 300), true)
	check(last_edit(session) == {"op": "pile", "at": [10, 5, 12]}, "build: the dirt pile places a pile")
	hud.plan.arm("")
	var n: int = session.edits.size()
	hud.plan.arm("bench")
	click(hud, Vector2(300, 300), true)
	check(hud.plan.tool == "" and session.edits.size() == n, "build: the workbench is locked")
	# Plan pieces: a drag. Dig plans air on the picked cells; fill the cells over them.
	hud.tool_key(key(KEY_0))
	view.now = {"cell": Vector3i(10, 5, 12), "face": 1}
	click(hud, Vector2(300, 300), true)
	view.now = {"cell": Vector3i(12, 4, 13), "face": 1}
	click(hud, Vector2(320, 310), false)
	var dig := last_edit(session)
	check(dig.get("op") == "plan" and dig.get("target") == "air" and dig.get("box") == {"x": [10, 3], "y": [4, 5], "z": [12, 2]},
		"build: Dig plans air over the dragged box (%s)" % dig)
	hud.tool_key(key(KEY_8))
	view.now = {"cell": Vector3i(10, 5, 12), "face": 1}
	click(hud, Vector2(300, 300), true)
	view.now = {"cell": Vector3i(11, 5, 12), "face": 1}
	click(hud, Vector2(310, 300), false)
	var fill := last_edit(session)
	check(fill.get("target") == "soil" and fill.get("box") == {"x": [10, 2], "y": [6, 6], "z": [12, 1]},
		"build: Fill plans soil on the cells over the picked faces (%s)" % fill)
	# A refused placement says why, in the sim's words.
	hud.tool_key(key(KEY_1))
	session.edit_reply = {"ok": false, "id": null, "count": 0, "error": "a blueprint needs solid ground under it", "ids": []}
	click(hud, Vector2(300, 300), true)
	hud._poll_edits()
	var tag = hud.plan.get_node("Refusal")
	check(tag.visible and tag.line.contains("a blueprint needs solid ground under it") and tag.state == "bad",
		"build: a refusal shows the sim's words in red")
	hud.queue_free()
	await process_frame


func test_beacon() -> void:
	var made: Array = await make_hud()
	var hud = made[0]
	var session = made[1]
	var view = made[2]
	hud.set_plan_open(true, "beacons")
	view.now = {"cell": Vector3i(20, 3, 30), "face": 1}
	hud.tool_key(key(KEY_1))
	check(hud.plan.tool == "fell", "beacon: 1 arms a fell beacon")
	hud.plan.get_node("Detail/Margin/List/Radius/Slider").choose(3)
	hud.plan.get_node("Detail/Margin/List/Crew/Slider").choose(1)
	hud.plan.get_node("Detail/Margin/List/Until/Arrows").choose(1)
	hud.tool_key(key(KEY_EQUAL))
	click(hud, Vector2(200, 300), true)
	var e := last_edit(session)
	check(e.get("op") == "beacon" and e.get("kind") == "fell" and e.get("at") == [20, 3, 30] and e.get("radius") == 16.0
		and e.get("crew") == 2 and e.get("until") == {"stored": {"item": "wood", "items": 20.0}} and e.get("priority") == 4,
		"beacon: placed with its job, radius, crew, Until and dots (%s)" % e)
	# The beacon in the colony: a click on its marker picks it to edit.
	session.replies["colony"]["beacons"] = [{"id": 80, "kind": "fell", "at": [2.5, 0.5, 3.75], "cell": [20, 3, 30],
		"radius": 16.0, "crew": 2, "until": {"stored": {"item": "wood", "items": 20.0}}, "priority": 4, "state": "working",
		"why": null, "not_delivered": null, "done": 0, "withdrawn": 0, "open": [], "taken": [], "placed_tick": 1,
		"arrived_tick": 2, "finished_tick": null}]
	session.replies["order_cells"] = {"id": 80, "cells": [[20, 3, 30], [21, 3, 30]]}
	hud.refresh()
	hud.plan.arm("")
	check(click(hud, Vector2(205, 305), true) and hud.plan.picked_beacon == 80, "beacon: a click on it picks it")
	hud.plan._take_cells()
	check(view.highlight == [Vector3i(20, 3, 30), Vector3i(21, 3, 30)], "beacon: its cells go white")
	check(hud.plan.radius_index == 3 and hud.plan.crew_index == 1 and hud.plan.until_index == 1, "beacon: its terms fill the frame")
	hud.plan.get_node("Detail/Margin/List/Radius/Slider").choose(1)
	check(last_edit(session) == {"op": "beacon_set", "id": 80, "radius": 8.0}, "beacon: the radius edits it")
	hud.plan.get_node("Detail/Margin/List/Until/Arrows").choose(0)
	check(last_edit(session) == {"op": "beacon_set", "id": 80, "until": "never"}, "beacon: no end clears its Until")
	hud.tool_key(key(KEY_MINUS))
	check(last_edit(session) == {"op": "beacon_set", "id": 80, "priority": 3}, "beacon: - takes a dot")
	hud.plan.get_node("Detail/Margin/List/Actions/Button").pressed.emit()
	check(last_edit(session) == {"op": "cancel", "id": 80} and hud.plan.picked_beacon == -1 and view.highlight.is_empty(),
		"beacon: Remove cancels it")
	hud.queue_free()
	await process_frame


func test_orders() -> void:
	var dig := {"id": 54, "at": [1.0, 0.5, 1.0], "kind": "dig", "status": "open", "by": null, "cells": 2,
		"blocked": "flooded", "priority": 4, "not_delivered": null, "interrupted": null, "refused": []}
	var made: Array = await make_hud({"designations": [dig]})
	var hud = made[0]
	var session = made[1]
	var view = made[2]
	session.replies["order_cells"] = {"id": 54, "cells": [[8, 4, 8], [9, 4, 8]]}
	hud.set_plan_open(true, "orders")
	await process_frame
	var entries: Array = hud.plan.orders()
	check(entries.size() == 1 and entries[0]["id"] == 54 and entries[0]["state"] == "impossible" and entries[0]["priority"] == 4,
		"orders: the open order is listed with its state and dots (%s)" % [entries])
	hud.plan.set_filter("stuck")
	check(hud.plan.filtered(entries).size() == 1, "orders: Stuck keeps the impossible one")
	hud.plan.set_filter("beacons")
	check(hud.plan.filtered(entries).is_empty(), "orders: Beacons drops it")
	hud.plan.set_filter("all")
	await process_frame
	var rows: Array = hud.plan.get_node("Detail/Margin/List/RowsFade/RowsScroll/Rows").get_children()
	check(rows.size() == 1, "orders: one row")
	rows[0].pressed.emit()
	hud.plan._take_cells()
	check(view.highlight == [Vector3i(8, 4, 8), Vector3i(9, 4, 8)], "orders: picking it highlights its cells white")
	hud.tool_key(key(KEY_EQUAL))
	check(last_edit(session) == {"op": "priority", "id": 54, "dots": 5}, "orders: + gives it a dot")
	hud.plan.get_node("Detail/Margin/List/Actions/Button").pressed.emit()
	check(last_edit(session) == {"op": "cancel", "id": 54} and hud.cancelled.has(54) and view.highlight.is_empty(),
		"orders: Cancel cancels it")
	hud.queue_free()
	await process_frame
