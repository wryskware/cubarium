extends SceneTree
## HUD-NONBLOCK: the colony HUD never waits on the sim, shows a refusal only for a reply that
## says refused, tells a lost reply in its log, and keeps the colonist bar on screen and clear
## of its controls. A fake session whose replies can be held (a busy loop), headless:
##   godot --headless --path game --script res://tests/colony_hud_nonblock_test.gd

const HudScene := preload("res://ui/colony/colony_hud.tscn")
const Brush := preload("res://ui/colony/colony_brush.gd")
const Words := preload("res://ui/colony/colony_words.gd")
const FIXTURES := "res://tests/colony_fixtures/"

var failures := 0


## Replies fixed when sent; they land at once, or while `hold` is set only after `land()`;
## `lose_held(why)` drops the held ones as the session does.
class FakeSession:
	extends RefCounted
	var replies := {}
	var sent: Array = []
	var edit_reply := {"ok": true, "id": 61, "count": 1, "error": null, "ids": [61]}
	var hold := false
	var _next := 0
	var _answers := {}
	var _held := {}
	func query(name: String, _args) -> Variant:
		return replies.get(name, {"error": "unknown query %s" % name})
	func query_send(name: String, args) -> int:
		sent.append([name, args])
		return _ticket(query(name, args))
	func edit_send(payload: Dictionary) -> int:
		sent.append(["edit", payload.duplicate(true)])
		return _ticket(edit_reply)
	## Never used by a non-blocking HUD: counts as a failure if called.
	func edit(_p) -> Variant:
		sent.append(["BLOCKING edit", null])
		return edit_reply
	func take_reply(ticket: int) -> Dictionary:
		if _held.has(ticket):
			return {"state": "pending"}
		if not _answers.has(ticket):
			return {"state": "lost", "why": "unknown"}
		var a: Dictionary = _answers[ticket]
		_answers.erase(ticket)
		return a
	func land() -> void:
		hold = false
		_held = {}
	func lose_held(why: String) -> void:
		hold = false
		for t in _held:
			_answers[t] = {"state": "lost", "why": why}
		_held = {}
	func edits() -> Array:
		return sent.filter(func(x): return x[0] == "edit")
	func _ticket(r) -> int:
		_next += 1
		_answers[_next] = {"state": "ready", "reply": r.duplicate(true) if r is Dictionary else r}
		if hold:
			_held[_next] = true
		return _next
	func status() -> Dictionary:
		return {"tick": 72020, "paused": true, "speed": 1.0}


class FakeView:
	extends RefCounted
	var now := {}
	func free_pick() -> Dictionary:
		return now
	func world_screen(p: Vector3) -> Vector2:
		return Vector2(p.x * 2.0, p.z * 2.0)
	func animal_screen(_id: int) -> Vector2:
		return Vector2(-1, -1)
	func set_focus(_p: Vector3) -> void:
		pass
	func follow(_id: int) -> void:
		pass
	func free_focus() -> Variant:
		return Vector3(80, 40, 80)


func _initialize() -> void:
	await test_delayed_stroke_shows_no_refusal_and_its_orders_land()
	await test_a_refused_reply_still_hints()
	await test_a_lost_reply_is_logged_not_refused()
	await test_delayed_ask_then_release_paints()
	await test_colonist_bar_fits()
	if failures == 0:
		print("colony_hud_nonblock_test: all passed")
	else:
		print("colony_hud_nonblock_test: %d FAILED" % failures)
	quit(1 if failures > 0 else 0)


# --- replies ---------------------------------------------------------------------------------

## The loop is busy: the press's jobs_at, the stroke's paint and the colony reads all wait.
## Nothing on screen says refused meanwhile; when the replies land, the orders show.
func test_delayed_stroke_shows_no_refusal_and_its_orders_land() -> void:
	var t := await make_hud()
	var hud = t[0]
	var s: FakeSession = t[1]
	var v: FakeView = t[2]
	var colony: Dictionary = fixture("reply_colony.json")
	s.replies["jobs_at"] = fixture("reply_jobs_at_animal.json")
	s.hold = true
	arm(hud)
	v.now = pick([64, 9, 1], 4242)
	hud.tool_input(button(true, Vector2(300, 300)))
	check(hud.brush.state == Brush.State.ASKING, "delayed: the press waits on jobs_at without blocking")
	await frames(3)
	s.land()
	s.hold = true
	await frames(2)
	check(hud.brush.state == Brush.State.PAINTING and hud.brush.kind == "hunt", "delayed: jobs_at lands, the stroke paints")
	hud.tool_input(button(false, Vector2(300, 300)))
	check(s.edits().size() == 1 and hud.brush.in_flight.size() == 1, "delayed: the paint is sent and in flight")
	# The colony the sim will report once the edit applies.
	s.replies["colony"] = colony
	for i in 6:
		hud.refresh()
		await frames(1)
	check(not hud.hint_box.visible, "delayed: no hint while the reply is pending")
	check(hud.brush.in_flight.size() == 1, "delayed: the stroke stays pending (its footprint drawn)")
	check(_lost_or_refusal_lines(hud).is_empty(), "delayed: no refusal or lost line while pending")
	s.land()
	await frames(2)
	hud.refresh()
	await frames(2)
	hud.refresh()
	check(hud.brush.in_flight.is_empty(), "delayed: the reply landed")
	check(not hud.hint_box.visible, "delayed: a stroke that applied late shows no refusal")
	var made: Array = hud.entries.filter(func(e): return e["key"] in ["made", "made_instant"])
	check(made.size() >= 1, "delayed: its orders appear in the log (%d made)" % made.size())
	check(hud._glyphs.size() >= 1, "delayed: its orders get marks")
	check(not s.sent.any(func(x): return x[0] == "BLOCKING edit"), "delayed: nothing used the blocking edit")
	hud.queue_free()


## Positive control: a reply that says refused gives the refusal hint with the sim's reason.
func test_a_refused_reply_still_hints() -> void:
	var t := await make_hud()
	var hud = t[0]
	var s: FakeSession = t[1]
	var v: FakeView = t[2]
	s.replies["jobs_at"] = fixture("reply_jobs_at_animal.json")
	s.edit_reply = fixture("reply_edit_error.json")
	s.hold = true
	arm(hud)
	v.now = pick([64, 9, 1], 4242)
	hud.tool_input(button(true, Vector2(300, 300)))
	s.land()
	s.hold = true
	await frames(1)
	hud.tool_input(button(false, Vector2(300, 300)))
	await frames(2)
	check(not hud.hint_box.visible, "refused: nothing shown before the reply")
	s.land()
	await frames(2)
	check(hud.hint_box.visible and hud.hint_label.text.contains(str(s.edit_reply["error"])),
		"refused: the hint shows the sim's reason (%s)" % hud.hint_label.text)
	hud.queue_free()


## A stroke whose reply never comes (the world closed): a plain log line, not a refusal.
func test_a_lost_reply_is_logged_not_refused() -> void:
	var t := await make_hud()
	var hud = t[0]
	var s: FakeSession = t[1]
	var v: FakeView = t[2]
	s.replies["jobs_at"] = fixture("reply_jobs_at_animal.json")
	arm(hud)
	v.now = pick([64, 9, 1], 4242)
	hud.tool_input(button(true, Vector2(300, 300)))
	s.hold = true
	hud.tool_input(button(false, Vector2(300, 300)))
	await frames(1)
	s.lose_held("closed")
	await frames(2)
	var lost: Array = hud.entries.filter(func(e): return e["key"] == "lost_stroke")
	check(lost.size() == 1, "lost: one log line says the reply was lost (%s)" % str(hud.entries.map(func(e): return e["key"])))
	if lost.size() == 1:
		var line := Words.line(lost[0])
		check(line != "" and not line.contains("{") and line.contains(Words.reason("lost", "closed")),
			"lost: in plain words, with why (%s)" % line)
	check(not hud.hint_box.visible, "lost: no refusal hint")
	check(hud.brush.in_flight.is_empty(), "lost: nothing left in flight")
	hud.queue_free()


## Released before jobs_at answered: one job paints the stroke when it lands; a ring cancels.
func test_delayed_ask_then_release_paints() -> void:
	var t := await make_hud()
	var hud = t[0]
	var s: FakeSession = t[1]
	var v: FakeView = t[2]
	s.replies["jobs_at"] = fixture("reply_jobs_at_animal.json")
	s.hold = true
	arm(hud)
	v.now = pick([64, 9, 1], 4242)
	hud.tool_input(button(true, Vector2(300, 300)))
	hud.tool_input(button(false, Vector2(300, 300)))
	check(s.edits().is_empty(), "early release: nothing sent before jobs_at answers")
	s.land()
	await frames(2)
	check(s.edits().size() == 1 and s.edits()[0][1]["colony"]["animals"] == [4242], "early release: the click hunts once jobs_at lands")
	s.replies["jobs_at"] = fixture("reply_jobs_at_tree.json")
	s.hold = true
	v.now = pick([77, 33, 41])
	hud.tool_input(button(true, Vector2(400, 400)))
	hud.tool_input(button(false, Vector2(400, 400)))
	s.land()
	await frames(2)
	check(s.edits().size() == 1 and hud.brush.state == Brush.State.IDLE, "early release on a ring target: cancelled, nothing sent")
	hud.queue_free()


# --- the colonist bar ------------------------------------------------------------------------

## At the smallest logical canvas (1920x1080; window_fit.gd never makes it smaller) and wider
## or taller ones, with 6 colonists and more, the rail (round 5 option F; it replaced the
## colonist bar) stays on screen and clear of the tools (the Brush row, the dev menu) and the
## log's line, with a row for every colonist inside its width.
func test_colonist_bar_fits() -> void:
	for canvas in [Vector2(1920, 1080), Vector2(2880, 1080), Vector2(1920, 1620)]:
		for n in [6, 12, 40]:
			for dev in [false, true]:
				await _bar_case(canvas, n, dev)


func _bar_case(canvas: Vector2, n: int, dev: bool) -> void:
	var frame := Control.new()
	frame.size = canvas
	root.add_child(frame)
	var s := FakeSession.new()
	var colony: Dictionary = fixture("reply_colony.json")
	var base: Dictionary = colony["colonists"][0]
	var rows := []
	for i in n:
		var c: Dictionary = base.duplicate(true)
		c["id"] = 9100 + i
		c["job"] = "haul" if i % 2 == 0 else "fell"
		c["phase"] = "walking to the store" if i % 3 == 0 else "working"
		rows.append(c)
	s.replies["colony"] = {"designations": [], "colonists": rows, "orders": colony.get("orders", {"levels": 5, "normal": 3})}
	s.replies["summary"] = {"voxel_m": 0.125, "width": 512}
	var hud = HudScene.instantiate()
	frame.add_child(hud)
	await frames(1)
	hud.setup(s, FakeView.new())
	hud.set_active(true)
	hud.dev_menu.visible = dev
	hud.refresh()
	await frames(3)
	var label := "rail %dx%d, %d colonists%s" % [canvas.x, canvas.y, n, ", dev menu" if dev else ""]
	var screen := Rect2(Vector2.ZERO, canvas)
	var bar: Rect2 = hud.rail.get_global_rect()
	check(hud.rail.visible and hud.rail_rows.get_child_count() == n, label + ": shown with a row for every colonist")
	check(screen.encloses(bar), label + ": on screen (%s)" % bar)
	var tools: Rect2 = hud.tools.get_global_rect()
	var brush: Rect2 = hud.brush_button.get_global_rect()
	check(not bar.intersects(brush) and not bar.intersects(tools), label + ": clear of the Brush row and tools (%s vs %s)" % [bar, tools])
	check(not bar.intersects(hud.log_line.get_global_rect()), label + ": clear of the log")
	# Every row is inside the rail's own width.
	var inside := true
	for row in hud.rail_rows.get_children():
		var r: Rect2 = row.get_global_rect()
		if r.position.x < bar.position.x - 0.5 or r.end.x > bar.end.x + 0.5:
			inside = false
	check(inside, label + ": every row within the rail's width")
	if n == 6:
		var shown: Rect2 = hud.rail_rows.get_parent().get_global_rect()
		check(hud.rail_rows.size.y <= shown.size.y + 0.5, label + ": six rows all show without scrolling")
	frame.queue_free()
	await frames(1)


# --- helpers ---------------------------------------------------------------------------------

func make_hud() -> Array:
	var s := FakeSession.new()
	s.replies["summary"] = {"voxel_m": 0.125, "width": 512}
	s.replies["colony"] = {"designations": [], "colonists": fixture("reply_colony.json")["colonists"]}
	var v := FakeView.new()
	var hud = HudScene.instantiate()
	root.add_child(hud)
	await frames(1)
	hud.setup(s, v)
	hud.set_active(true)
	hud.refresh()
	await frames(1)
	return [hud, s, v]


func arm(hud) -> void:
	var key := InputEventKey.new()
	key.physical_keycode = KEY_B
	key.pressed = true
	hud.tool_key(key)


func _lost_or_refusal_lines(hud) -> Array:
	return hud.entries.filter(func(e): return str(e["key"]).begins_with("lost_"))


func frames(n: int) -> void:
	for i in n:
		await process_frame


func pick(cell: Array, animal := -1) -> Dictionary:
	return {"cell": Vector3i(cell[0], cell[1], cell[2]), "animal": animal, "face": 1, "sky": false}


func button(pressed: bool, at: Vector2) -> InputEventMouseButton:
	var e := InputEventMouseButton.new()
	e.button_index = MOUSE_BUTTON_LEFT
	e.pressed = pressed
	e.position = at
	return e


func fixture(name: String) -> Variant:
	return JSON.parse_string(FileAccess.get_file_as_string(FIXTURES + name))


func check(ok: bool, what: String) -> void:
	if ok:
		print("  ok   " + what)
	else:
		failures += 1
		print("  FAIL " + what)
