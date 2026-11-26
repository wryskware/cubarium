extends SceneTree
## HUD-RAIL: the colony HUD's round 5 option F behaviour, headless, with a fake session:
##   LIBGL_ALWAYS_SOFTWARE=1 timeout 270 godot --headless --path game --script res://tests/colony_hud_rail_test.gd
## The rail lists every colonist and slides out to the full table on a pick (a row, a log line,
## the world) and folds back (Esc, the picked row again); the Colonists page shortcut emits the
## picked id and shows its hint only while connected; tool rows arm their tools; L opens the log.

const HudScene := preload("res://ui/colony/colony_hud.tscn")

var failures := 0


class FakeSession:
	extends RefCounted
	var replies := {}
	var edits: Array = []
	var _next := 0
	var _answers := {}
	func query(name: String, _args) -> Variant:
		return replies.get(name, {"error": "unknown query %s" % name})
	func query_send(name: String, args) -> int:
		return _ticket(query(name, args))
	func edit_send(p: Dictionary) -> int:
		edits.append(p)
		return _ticket({"ok": true, "id": 1, "count": 1, "error": null, "ids": [1]})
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
	var followed: Array = []
	func free_pick() -> Dictionary:
		return {}
	func world_screen(_p: Vector3) -> Vector2:
		return Vector2(-1, -1)
	func animal_screen(_id: int) -> Vector2:
		return Vector2(-1, -1)
	func set_focus(_p: Vector3) -> void:
		pass
	func follow(id: int) -> void:
		followed.append(id)


func _initialize() -> void:
	run()


func run() -> void:
	await test_rail_and_table()
	await test_page_shortcut()
	await test_tool_rows_and_log()
	if failures == 0:
		print("colony_hud_rail_test: all passed")
	else:
		print("colony_hud_rail_test: %d FAILED" % failures)
	quit(1 if failures > 0 else 0)


func check(ok: bool, what: String) -> void:
	if not ok:
		failures += 1
		print("  FAIL " + what)


func colonist(id: int, job: String, phase: String) -> Dictionary:
	return {"id": id, "job": job, "phase": phase, "blocked": null, "carry": null, "hunger": 0.5,
		"rest": 1.0, "fear": 0.0, "at": [0.0, 0.0, 0.0], "interrupted": null, "refused": []}


func make_hud(n: int) -> Array:
	var frame := Control.new()
	frame.size = Vector2(1920, 1080)
	root.add_child(frame)
	var s := FakeSession.new()
	var rows := []
	for i in n:
		rows.append(colonist(500 + i, "haul", "deliver"))
	s.replies["colony"] = {"designations": [], "colonists": rows, "orders": {"levels": 5, "normal": 3}}
	s.replies["summary"] = {"voxel_m": 0.125, "width": 512}
	var v := FakeView.new()
	var hud = HudScene.instantiate()
	frame.add_child(hud)
	await process_frame
	hud.setup(s, v)
	hud.set_active(true)
	hud.refresh()
	hud.settle()
	await process_frame
	return [hud, s, v, frame]


func row_text(hud, id: int, part: String) -> String:
	return (hud.rail_rows.get_node("Colonist_%d" % id).get_node("Content/" + part) as Label).text


func test_rail_and_table() -> void:
	var made: Array = await make_hud(12)
	var hud = made[0]
	var v: FakeView = made[2]
	check(hud.rail_rows.get_child_count() == 12, "rail: a row for each of 12 colonists")
	check(not hud.table_open() and hud.rail.size.x < 400.0, "rail: narrow at rest (%s)" % hud.rail.size)
	check(row_text(hud, 503, "Doing") == "haul", "rail: a row shows the job alone at rest")
	check(not hud.rail_rows.get_node("Colonist_503/Content/Hunger").visible, "rail: no needs at rest")
	# A row clicked: follows and picks; the table slides out with that row selected.
	(hud.rail_rows.get_node("Colonist_503") as BaseButton).pressed.emit()
	check(v.followed == [503] and hud.picked == 503, "table: a row click follows and picks (%s, %d)" % [v.followed, hud.picked])
	hud.settle()
	check(hud.table_open() and hud.rail.size.x > 550.0, "table: out after the pick (%s)" % hud.rail.size)
	check(row_text(hud, 503, "Doing").contains("deliver"), "table: a row shows the job and phase")
	check(hud.rail_rows.get_node("Colonist_503/Content/Hunger").visible, "table: needs show")
	check((hud.rail_rows.get_node("Colonist_503") as BaseButton).button_pressed
		and not (hud.rail_rows.get_node("Colonist_504") as BaseButton).button_pressed, "table: only the picked row is selected")
	check(hud.rail_rows.get_child_count() == 12, "table: still every colonist")
	# Esc folds it.
	check(hud.escape() and hud.picked == -1, "table: Esc folds it")
	hud.settle()
	check(not hud.table_open(), "rail: back at rest after Esc")
	# A pick of something that isn't a colonist picks nothing; a colonist's does.
	check(not hud.pick_colonist(77) and hud.picked == -1, "pick: an animal that isn't a colonist opens nothing")
	check(hud.pick_colonist(505) and hud.picked == 505, "pick: a colonist picked in the world opens the table")
	# The picked row again folds it.
	(hud.rail_rows.get_node("Colonist_505") as BaseButton).pressed.emit()
	check(hud.picked == -1, "table: the picked row clicked again folds it")
	# A colony that loses the picked colonist folds the table.
	hud.pick_colonist(500)
	var s: FakeSession = made[1]
	s.replies["colony"]["colonists"] = s.replies["colony"]["colonists"].slice(1)
	hud._colony_ticket = -1
	hud.refresh()
	check(hud.picked == -1 and hud.rail_rows.get_child_count() == 11, "table: a gone colonist unpicks, its row goes")
	made[3].queue_free()
	await process_frame


func test_page_shortcut() -> void:
	var made: Array = await make_hud(3)
	var hud = made[0]
	var hint: Control = hud.rail.get_node("Margin/Clip/Table/Title/PageHint")
	check(not hint.visible, "page: no hint while nothing is connected")
	var got: Array = []
	hud.colonists_page_requested.connect(func(id: int): got.append(id))
	hud.pick_colonist(501)
	check(hint.visible, "page: the hint shows once something is connected")
	var click := InputEventMouseButton.new()
	click.button_index = MOUSE_BUTTON_LEFT
	click.pressed = true
	hud.rail.get_node("Margin/Clip/Table/Title").gui_input.emit(click)
	check(got == [501], "page: a click on the rail's title asks for the page with the picked id (%s)" % [got])
	made[3].queue_free()
	await process_frame


func key(code: Key) -> InputEventKey:
	var k := InputEventKey.new()
	k.physical_keycode = code
	k.pressed = true
	return k


func test_tool_rows_and_log() -> void:
	var made: Array = await make_hud(2)
	var hud = made[0]
	hud.brush_button.button_pressed = true
	check(hud.brush.armed and hud.brush_button.button_pressed, "tools: the Brush row arms the brush")
	hud.rack_button.button_pressed = true
	check(hud.dev_box == "rack" and not hud.brush.armed and not hud.brush_button.button_pressed,
		"tools: the Hunter's rack row arms the rack placement and lets the brush go")
	check(hud.tool_key(key(KEY_4)) and hud.dev_box == "latrine" and hud.latrine_button.button_pressed
		and not hud.rack_button.button_pressed, "tools: 4 arms the latrine placement")
	check(hud.tool_key(key(KEY_4)) and hud.dev_box == "", "tools: 4 again lets it go")
	check(hud.tool_key(key(KEY_3)) and hud.rack_button.button_pressed, "tools: 3 arms the rack")
	hud.escape()
	for row in ["PlanView", "Build", "Beacon"]:
		check(not hud.tools.get_node("Margin/List/" + row).visible, "tools: %s waits for the plan view" % row)
	# The log: folded to its newest line, L opens it, Esc folds it.
	hud._log_lost("lost_edit", "no_reply", "")
	check(hud.log_line.visible and not hud.log_box.visible, "log: folded at rest")
	check((hud.log_line.get_node("Margin/Row/Text") as Label).text == hud.Words.line(hud.entries.back()),
		"log: the line is the newest entry")
	check(hud.tool_key(key(KEY_L)) and hud.log_box.visible and not hud.log_line.visible, "log: L opens it")
	check(hud.escape() and not hud.log_box.visible and hud.log_line.visible, "log: Esc folds it")
	made[3].queue_free()
	await process_frame
