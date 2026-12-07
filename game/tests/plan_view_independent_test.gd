extends SceneTree
## LIBGL_ALWAYS_SOFTWARE=1 timeout 270 godot --headless --path game --script res://tests/plan_view_independent_test.gd

const HudScene := preload("res://ui/colony/colony_hud.tscn")
const Words := preload("res://ui/colony/colony_words.gd")
const WORLD := Vector2i(20, 14)
const GROUND := Vector3i(7, 2, 5)
const ANCHOR := Vector2(810, 530) # A point supplied by the fake world projection.
const BLUEPRINT_ID := 390
const BEACON_ID := 745
const ACTION := "Actions/Button"

var failed_checks := 0


class Session extends RefCounted:
	var snapshot := {"colonists": [{"id": 98, "job": "gather", "phase": "working"}],
		"designations": [], "orders": {"levels": 6, "normal": 2}}
	var buildings: Array = []
	var cells := {}
	var edits: Array[Dictionary] = []
	var placed: Array[Dictionary] = []
	var refusal := ""
	var previews: Array[Dictionary] = []
	var preview_tickets: Array[int] = []
	var replies := {}
	var ticket := 0

	func query(name: String, _args) -> Dictionary:
		match name:
			"colony":
				return snapshot.duplicate(true)
			"summary":
				return {"width": WORLD.x, "depth": WORLD.y, "topology": "torus", "voxel_m": 1.0}
			"clock":
				return {"day": 4, "hour": 9.5}
		return {"error": "unexpected synchronous query " + name}

	func query_send(name: String, args) -> int:
		match name:
			"blueprint_preview":
				previews.append(args.duplicate(true))
				ticket += 1
				preview_tickets.append(ticket)
				return ticket
			"buildings":
				return answer({"buildings": buildings.duplicate(true)})
			"order_cells":
				return answer({"id": args.id, "cells": cells[args.id]}) if cells.has(args.id) else answer({"error": "unknown id"})
			"plan":
				return answer({"chunks": []})
		return answer(query(name, args))

	func edit_send(payload: Dictionary) -> int:
		var edit: Dictionary = payload["colony"].duplicate(true)
		edits.append(edit)
		if edit.op in ["blueprint", "pile", "beacon", "plan"]:
			if refusal != "":
				return answer({"ok": false, "error": refusal})
			placed.append(edit)
		if edit.op == "blueprint":
			return answer({"ok": true, "id": BLUEPRINT_ID})
		return answer({"ok": true})

	func answer(reply: Dictionary) -> int:
		ticket += 1
		replies[ticket] = reply
		return ticket

	func release_preview(footprint: Array) -> void:
		replies[preview_tickets.pop_front()] = {"cells": footprint, "error": null}

	func take_reply(id: int) -> Dictionary:
		if not replies.has(id):
			return {"state": "pending"}
		var reply: Dictionary = replies[id]
		replies.erase(id)
		return {"state": "ready", "reply": reply}

	func status() -> Dictionary:
		return {"running": true, "tick": 17, "paused": true, "speed": 1.0}


class Renderer extends RefCounted:
	var mode := false
	var treatment := ""
	var highlight: Array[Vector3i] = []

	func set_plan_mode(on: bool) -> void:
		mode = on

	func set_plan_treatment(value: String) -> String:
		treatment = value
		return value

	func set_plan_highlight(cells: Array[Vector3i]) -> void:
		highlight = cells.duplicate()


class View extends "res://world/world_view.gd":
	var hit := {}

	func free_pick() -> Dictionary:
		return hit

	func world_screen(_point: Vector3) -> Vector2:
		return ANCHOR


class Fixture extends RefCounted:
	var viewport := SubViewport.new()
	var view := View.new()
	var renderer := Renderer.new()
	var session := Session.new()
	var hud = HudScene.instantiate()
	var plan: PlanView

	func action(path: String) -> Control:
		return plan.get_node("Detail/Margin/List/" + path)

	func pick(cell: Vector3i) -> void:
		view.hit = {"cell": cell, "face": 1}


func _initialize() -> void:
	run.call_deferred()


func run() -> void:
	var passed := 0
	var failed := 0
	for test: Callable in [test_mode_round_trip, test_escape_chain, test_build_clicks,
			test_preview_lifetime, test_material_choices, test_drag_boxes, test_order_priority,
			test_beacon_terms, test_orders_filters_and_cancel]:
		var before := failed_checks
		var f := setup()
		test.call(f)
		f.hud.free()
		f.viewport.free()
		f.view.free()
		if failed_checks == before:
			passed += 1
			print("PASS ", test.get_method())
		else:
			failed += 1
			print("FAIL ", test.get_method())
	print("Independent plan view: %d passed, %d failed (%d failed checks)" %
		[passed, failed, failed_checks])
	quit(1 if failed else 0)


func setup() -> Fixture:
	var f := Fixture.new()
	f.viewport.size = Vector2i(1920, 1080)
	root.add_child(f.viewport)
	f.viewport.add_child(f.hud)
	f.plan = f.hud.get_node("PlanView")
	# Read and release replies on explicit frames so pending and ready states are repeatable.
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


func tab_key(f: Fixture) -> void:
	var event := InputEventKey.new()
	event.physical_keycode = KEY_TAB
	event.pressed = true
	check(f.hud.tool_key(event), "HUD consumes Tab")


func press(f: Fixture, at := ANCHOR, down := true) -> void:
	var event := InputEventMouseButton.new()
	event.position = at
	event.button_index = MOUSE_BUTTON_LEFT
	event.pressed = down
	f.hud.tool_input(event)


func click(f: Fixture) -> void:
	press(f)
	press(f, ANCHOR, false)


func motion(f: Fixture) -> void:
	var event := InputEventMouseMotion.new()
	event.position = ANCHOR
	f.hud.tool_input(event)


func toggle(row: BaseButton) -> void:
	row.button_pressed = true


func shows_hud_frames(f: Fixture, expected: bool) -> void:
	# TOP-BAR: the clock frame is the shell's top bar now (main.gd hides it in the plan view;
	# top_bar_test.gd checks that).
	for name in ["Tools", "Rail", "LogLine"]:
		check(f.hud.get_node(name).is_visible_in_tree() == expected,
			"HUD %s visibility should be %s" % [name, expected])


func test_mode_round_trip(f: Fixture) -> void:
	f.plan.treatment = "solid"
	shows_hud_frames(f, true)
	tab_key(f)
	check(f.plan.is_visible_in_tree() and f.renderer.mode and f.renderer.treatment == "solid",
		"Tab opens the plan view and sends the configured treatment and mode")
	shows_hud_frames(f, false)
	tab_key(f)
	check(not f.plan.is_visible_in_tree() and not f.renderer.mode,
		"leaving via Tab restores normal rendering")
	shows_hud_frames(f, true)

	toggle(f.hud.get_node("Tools/Margin/List/PlanView"))
	check(f.plan.is_visible_in_tree() and f.renderer.mode, "the HUD Plan view row enters plan mode")
	var leave: BaseButton = f.plan.get_node("Head/Leave/Margin/Button")
	leave.pressed.emit()
	check(not f.plan.is_visible_in_tree() and not f.renderer.mode,
		"the Leave button restores normal rendering")
	shows_hud_frames(f, true)

	f.view.renderer = null
	toggle(f.hud.get_node("Tools/Margin/List/Beacon"))
	check(f.plan.is_visible_in_tree() and f.plan.tabs.beacons.button_pressed,
		"the HUD Beacon row opens the Beacons tab before renderer startup")
	var late := Renderer.new()
	f.view.renderer = late
	f.view._apply_plan() # The renderer startup hook, with a renderer double.
	check(late.mode and late.treatment == "solid", "renderer startup applies the pending plan mode")
	f.hud.set_active(false)
	check(not f.hud.plan_open() and not late.mode, "turning colony mode off exits to normal")
	f.hud.set_active(true)
	shows_hud_frames(f, true)


func test_escape_chain(f: Fixture) -> void:
	f.session.snapshot["beacons"] = [{"id": BEACON_ID, "kind": "gather", "cell": [7, 2, 5]}]
	f.hud.refresh()
	f.hud.set_plan_open(true, "beacons")
	click(f)
	check(f.plan.get_node("Detail/Margin/List/Actions").visible, "clicking the beacon makes a pick")
	toggle(f.plan.rows.hunt)
	check(f.plan.rows.hunt.button_pressed, "a beacon tool is armed")
	check(not f.action(ACTION).is_visible_in_tree(), "arming a tool drops the existing beacon pick")
	check(f.hud.escape() and f.hud.plan_open() and not f.plan.rows.hunt.button_pressed,
		"with a tool armed, first Esc lets go of the tool and keeps the plan view open")
	check(f.hud.escape() and not f.hud.plan_open(), "after letting go of the tool, next Esc leaves")

	f.hud.set_plan_open(true, "beacons")
	click(f)
	check(f.action(ACTION).is_visible_in_tree(), "clicking the beacon picks it again")
	check(f.hud.escape() and f.hud.plan_open() and not f.action(ACTION).is_visible_in_tree(),
		"with a beacon picked, first Esc drops the pick and keeps the plan view open")
	check(f.hud.escape() and not f.hud.plan_open(), "after dropping the pick, next Esc leaves")


func red(color: Color) -> bool:
	return color.r > color.g and color.r > color.b


func test_build_clicks(f: Fixture) -> void:
	toggle(f.hud.get_node("Tools/Margin/List/Build"))
	for example in [["store", "store"], ["shelter", "shelter"], ["rack", "hunters_rack"],
			["latrine", "latrine"], ["pile", ""]]:
		var row: String = example[0]
		f.session.edits.clear()
		f.pick(GROUND)
		toggle(f.plan.rows[row])
		click(f)
		var expected := {"op": "pile", "at": [7, 2, 5]} if row == "pile" else {
			"op": "blueprint", "kind": example[1], "at": [7, 2, 5], "face": [0, 1, 0]}
		check(f.session.edits.size() == 1 and contains_fields(f.session.edits.front(), expected),
			"%s click should send one placement at the pick, got %s" % [row, f.session.edits])

	f.hud.escape()
	f.session.edits.clear()
	var bench: BaseButton = f.plan.rows.bench
	check(bench.disabled, "Workbench is locked")
	toggle(bench)
	click(f)
	check(f.session.edits.is_empty(), "Workbench places nothing")

	f.session.refusal = "Ground is reserved for a rain collector"
	var placed := f.session.placed.size()
	toggle(f.plan.rows.shelter)
	click(f)
	var tag: Control = f.plan.get_node("Refusal")
	var words: Label = tag.get_node("List/Row/Text")
	check(tag.is_visible_in_tree() and f.session.refusal in words.text,
		"refusal shows the simulation's own words, got %s" % words.text)
	var title: Label = tag.get_node("List/Title")
	var color := title.get_theme_color("font_color")
	check(title.text == Words.PLAN["blocked"] and color.is_equal_approx(Color("#FF4F6E")),
		"the refusal tag's Blocked title should be red, got %s in %s" % [title.text, color])
	check(f.session.edits.size() == 1 and f.session.placed.size() == placed,
		"refused placement sends one request and places nothing")


func contains_fields(actual: Dictionary, expected: Dictionary) -> bool:
	return expected.keys().all(func(key): return actual.get(key) == expected[key])


func test_preview_lifetime(f: Fixture) -> void:
	f.hud.set_plan_open(true, "build")
	f.pick(GROUND)
	toggle(f.plan.rows.store)
	f.pick(GROUND + Vector3i.RIGHT)
	motion(f)
	f.pick(GROUND + Vector3i.BACK)
	motion(f)
	check(f.session.previews.size() == 1, "motion must keep only one preview read in flight")
	if f.session.preview_tickets.is_empty():
		return
	f.session.release_preview([[7, 3, 5]])
	f.plan._process(0)
	check(f.session.previews.size() == 2 and f.session.previews.back().at == [7, 2, 6],
		"the next preview goes straight to the latest pointer cell")
	if f.session.preview_tickets.is_empty():
		return
	f.session.release_preview([[7, 3, 6], [8, 3, 6]])
	f.plan._process(0)
	check(same_items(f.renderer.highlight, [Vector3i(7, 3, 6), Vector3i(8, 3, 6)]),
		"the renderer's white highlight gets exactly the returned footprint")
	f.hud.escape()
	check(f.renderer.highlight.is_empty(), "letting go of the tool clears the highlight")

	toggle(f.plan.rows.store)
	if f.session.preview_tickets.is_empty():
		check(false, "rearming starts another preview")
		return
	f.session.release_preview([[7, 3, 6], [8, 3, 6]])
	f.plan._process(0)
	check(not f.renderer.highlight.is_empty(), "off-world case starts with a visible highlight")
	f.pick(GROUND)
	motion(f)
	f.view.hit = {}
	motion(f)
	check(f.renderer.highlight.is_empty(), "leaving the world clears the highlight immediately")
	check(not f.session.preview_tickets.is_empty(), "off-world case has a preview reply outstanding")
	if f.session.preview_tickets.is_empty():
		return
	f.session.release_preview([[7, 3, 6], [8, 3, 6]])
	f.plan._process(0)
	check(f.renderer.highlight.is_empty(),
		"a preview reply arriving off-world must stay cleared, got %s" % [f.renderer.highlight])


func same_items(actual: Array, expected: Array) -> bool:
	return actual.size() == expected.size() and expected.all(func(cell): return cell in actual)


func test_material_choices(f: Fixture) -> void:
	f.hud.set_plan_open(true, "build")
	f.pick(GROUND)
	var arrow := f.action("Material/Arrows") as NeonArrows
	toggle(f.plan.rows.shelter)
	var materials := {"Timber": "timber", "Stone": "stone", "Packed earth": "earth"}
	var names := Array(arrow.options)
	names.sort()
	check(names == ["Packed earth", "Stone", "Timber"], "shelter offers exactly the three wall materials")
	for name in materials:
		arrow.choose(arrow.options.find(name))
		f.session.edits.clear()
		click(f)
		check(f.session.edits.size() == 1 and f.session.edits.front().get("wall") == materials[name],
			"shelter placement sends the selected %s material" % name)
	for choice in [["wall", "Packed earth", "earth"], ["floor", "Stone", "stone"], ["fill", "Timber", "timber"]]:
		toggle(f.plan.rows[choice[0]])
		check(arrow.is_visible_in_tree() and choice[1] in arrow.options, "%s offers %s" % [choice[0], choice[1]])
		arrow.choose(arrow.options.find(choice[1]))
		f.session.edits.clear()
		click(f)
		check(f.session.edits.size() == 1 and f.session.edits.front().get("target") == choice[2],
			"%s sends its selected material" % choice[0])


func test_drag_boxes(f: Fixture) -> void:
	f.hud.set_plan_open(true, "build")
	toggle(f.plan.rows.fill)
	for example in [
		[Vector3i(8, 4, 7), Vector3i(6, 2, 4), {"x": [6, 3], "y": [3, 5], "z": [4, 4]}],
		[Vector3i(WORLD.x - 2, 2, WORLD.y - 1), Vector3i(1, 3, 1),
			{"x": [WORLD.x - 2, 4], "y": [3, 4], "z": [WORLD.y - 1, 3]}],
	]:
		f.session.edits.clear()
		f.pick(example[0])
		press(f)
		f.pick(example[1])
		motion(f)
		check(f.session.edits.is_empty(), "a drag sends no edit before release")
		press(f, ANCHOR, false)
		var expected := {"op": "plan", "box": example[2]}
		check(f.session.edits.size() == 1 and contains_fields(f.session.edits.front(), expected),
			"drag should send one inclusive box %s, got %s" % [example[2], f.session.edits])


func test_order_priority(f: Fixture) -> void:
	f.hud.set_plan_open(true, "build")
	toggle(f.plan.rows.store)
	var dots := f.action("Priority/Dots") as NeonPriorityDots
	dots.choose(4)
	f.pick(GROUND)
	click(f)
	# REV-PLAN (review finding 6): the chosen dots go with the placement itself, so its Build
	# orders open at them; no later edit is sent once the orders are listed.
	check(f.session.edits.size() == 1 and f.session.edits.front().get("priority") == 5,
		"the placement carries the chosen dots: %s" % [f.session.edits])
	f.session.edits.clear()
	f.session.buildings = [
		{"id": BLUEPRINT_ID + 1, "orders": [393]},
		{"id": BLUEPRINT_ID, "orders": [391, 392]},
	]
	f.plan._process(0)
	f.plan._process(f.plan.READ_S)
	check(f.session.edits.is_empty(),
		"listing the orders sends no later priority change to them or another building: %s" % [f.session.edits])

	f.session.buildings = []
	f.session.snapshot.designations = [{"id": 831, "kind": "dig", "priority": 2, "status": "open"}]
	f.hud.refresh()
	f.plan.tabs.orders.pressed.emit()
	f.plan._process(0)
	var row := order_row(f, "Dig")
	check(row != null, "the open order can be picked")
	if row == null:
		return
	row.pressed.emit()
	f.session.edits.clear()
	dots.choose(2)
	check(f.session.edits == [{"op": "priority", "id": 831, "dots": 3}],
		"changing dots on the picked order sends exactly one change")


func test_beacon_terms(f: Fixture) -> void:
	f.plan.radius_stops = PackedInt32Array([3, 7, 11, 19])
	f.plan.crew_stops = PackedInt32Array([1, 2, 4, 7])
	f.plan.until_done = 9
	f.plan.until_stored = 23
	f.hud.set_plan_open(true, "beacons")
	toggle(f.plan.rows.gather)
	var radius := f.action("Radius/Slider") as NeonDotSlider
	var crew := f.action("Crew/Slider") as NeonDotSlider
	var until := f.action("Until/Arrows") as NeonArrows
	radius.choose(1)
	crew.choose(3)
	until.choose(2)
	f.pick(GROUND)
	click(f)
	var terms := {"op": "beacon", "kind": "gather", "at": [7, 2, 5],
		"radius": 7.0, "crew": 7, "until": {"done": 9}}
	check(f.session.edits.size() == 1 and contains_fields(f.session.edits.front(), terms),
		"the beacon click sends the chosen job, radius, Until and crew")

	# The session's saved terms differ from the placement controls' last values.
	f.session.snapshot["beacons"] = [{"id": BEACON_ID, "kind": "gather", "cell": [7, 2, 5],
		"radius": 19.0, "crew": 2, "until": {"stored": {"item": "fruit", "items": 17.0}},
		"priority": 4, "state": "working"}]
	f.hud.refresh()
	f.hud.escape()
	click(f)
	var title: Label = f.action("Head/List/Name")
	check(title.is_visible_in_tree() and "Gather" in title.text, "the picked beacon shows its job")
	check(radius.is_visible_in_tree() and radius.value() == "19" and crew.value() == "2",
		"the picked beacon displays its saved radius and crew")
	check(until.is_visible_in_tree() and "17" in until.value() and "fruit" in until.value(),
		"the picked beacon displays its saved Until of 17 fruit, got %s" % until.value())
	f.session.edits.clear()
	radius.choose(0)
	check(f.session.edits == [{"op": "beacon_set", "id": BEACON_ID, "radius": 3.0}],
		"changing radius sends one edit for the picked beacon")
	(f.action(ACTION) as BaseButton).pressed.emit()
	check(f.session.edits.slice(1) == [{"op": "cancel", "id": BEACON_ID}],
		"Remove cancels just the picked beacon")


func order_rows(f: Fixture) -> Array:
	return f.action("RowsFade/RowsScroll/Rows").get_children().filter(func(row): return not row.is_queued_for_deletion())


func order_row(f: Fixture, title: String) -> BaseButton:
	for row in order_rows(f):
		if row.get_node("Content").get_child(0).text == title:
			return row
	return null


func order_names(f: Fixture) -> Array:
	var names := order_rows(f).map(func(row): return row.get_node("Content").get_child(0).text)
	names.sort()
	return names


func test_orders_filters_and_cancel(f: Fixture) -> void:
	const PICKED := 704
	f.session.buildings = [{"id": 700, "kind": "store", "cells": 2, "built": 0, "orders": []}]
	f.session.snapshot["plan"] = [{"id": 701, "cells": 4, "done": 1}, {"id": 702, "cells": 2, "done": 2}]
	f.session.snapshot["beacons"] = [
		{"id": 703, "kind": "gather", "state": "working"},
		{"id": 709, "kind": "hunt", "state": "done"},
	]
	f.session.snapshot.designations = [
		{"id": 705, "kind": "fell", "status": "open", "priority": 5},
		{"id": PICKED, "kind": "dig", "status": "open", "priority": 2},
		{"id": 706, "kind": "dump", "status": "open", "blocked": "no_site"},
		{"id": 707, "kind": "gather", "status": "open", "refused": [{"colonist": 29}]},
		{"id": 708, "kind": "hunt", "status": "done"},
	]
	f.session.cells[PICKED] = [[3, 2, 5], [4, 2, 5]]
	f.session.cells[705] = [[11, 2, 3]]
	f.hud.refresh()
	f.hud.set_plan_open(true, "orders")
	f.plan._process(0)
	var plan_name: String = Words.PLAN["piece_fill"]
	var all_names := ["Dig", "Dump", "Fell", plan_name, "Gather", "Gather beacon", "Store"]
	var plan_names := [plan_name, "Store"]
	all_names.sort()
	plan_names.sort()
	for entry in [
		["all", all_names], ["plans", plan_names], ["beacons", ["Gather beacon"]],
		["stuck", ["Dump", "Gather"]],
	]:
		toggle(f.plan.rows["f_" + entry[0]])
		f.plan._process(0)
		check(order_names(f) == entry[1], "%s filter rows, got %s" % [entry[0], order_names(f)])
	for row in order_rows(f):
		var state: Label = row.get_node("Content").get_child(1)
		check(state.text in ["impossible", "refused"] and red(state.get_theme_color("font_color")),
			"Stuck rows are marked with the red failure state")

	toggle(f.plan.rows.f_all)
	f.plan._process(0)
	var pick := order_row(f, "Dig")
	check(pick != null and not order_rows(f).is_empty() and order_rows(f).front() != pick,
		"fixture picks the Dig row that is not first")
	if pick == null:
		return
	pick.pressed.emit()
	f.plan._process(0)
	check(same_items(f.renderer.highlight, [Vector3i(3, 2, 5), Vector3i(4, 2, 5)]),
		"picking Dig highlights exactly Dig's cells")
	f.session.edits.clear()
	(f.action(ACTION) as BaseButton).pressed.emit()
	check(f.session.edits == [{"op": "cancel", "id": PICKED}],
		"Cancel should send only the picked id %s, got %s" % [PICKED, f.session.edits])
