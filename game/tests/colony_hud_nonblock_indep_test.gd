extends SceneTree
## HUD-NONBLOCK-TESTS: independent checks of the colony HUD against the HUD-NONBLOCK
## requirements, headless, with a fake session whose replies are held until the test lands
## or loses them:
##   godot --headless --path game --script res://tests/colony_hud_nonblock_indep_test.gd
## - nothing in the HUD calls the session's blocking API for an edit or a loop-bound read
##   (`edit`, `query` of colony / colonist / jobs_at), whatever the user does;
## - a cancel the sim refuses is not remembered as called off (the order's later end reads
##   "done"); an accepted one is;
## - a reply that never comes (an ask, an edit) is a plain log line, never a refusal hint;
## - the colonist bar stays on screen and clear of the tools column (Brush button, dev menu)
##   and the log, for any colonist count, at canvases window_fit.gd makes from real screens.

const HudScene := preload("res://ui/colony/colony_hud.tscn")
const Brush := preload("res://ui/colony/colony_brush.gd")
const Words := preload("res://ui/colony/colony_words.gd")
const WindowFit := preload("res://ui/window_fit.gd")
const FIXTURES := "res://tests/colony_fixtures/"

var failures := 0


## A session whose replies wait while `hold` is set, until `land()` (answered) or
## `lose(why)` (as the session's lost tickets). Reads are answered with the world as it is
## when they land (`colony`, `jobs`); an edit's reply is fixed when it is sent. Any call to
## the blocking API for loop work is recorded in `blocking`.
class FakeSession:
	extends RefCounted
	const LOOP_READS := ["colony", "colonist", "jobs_at"]
	var colony := {}
	var jobs := {}
	var edit_ok := {"ok": true, "id": 70, "count": 1, "error": null, "ids": [70]}
	var cancel_reply := {"ok": true, "id": null, "count": 0, "error": null, "ids": []}
	var hold := false
	var blocking: Array = []
	var edits: Array = []
	var _next := 0
	var _t := {}  # ticket -> {"name", "reply", "held", "lost"}

	func query(name: String, _args) -> Variant:
		if name in LOOP_READS:
			blocking.append("query " + name)
			return _read(name)
		if name == "summary":
			return {"voxel_m": 0.125, "width": 512}
		return {"error": "no %s here" % name}

	func edit(_p) -> Variant:
		blocking.append("edit")
		return edit_ok

	func query_send(name: String, _args) -> int:
		return _ticket(name, null)

	func edit_send(p: Dictionary) -> int:
		edits.append(p.duplicate(true))
		var op := str(p.get("colony", {}).get("op", ""))
		return _ticket("edit", (cancel_reply if op == "cancel" else edit_ok).duplicate(true))

	func take_reply(ticket: int) -> Dictionary:
		if not _t.has(ticket):
			return {"state": "lost", "why": "unknown"}
		var e: Dictionary = _t[ticket]
		if e["held"]:
			return {"state": "pending"}
		_t.erase(ticket)
		if e["lost"] != "":
			return {"state": "lost", "why": e["lost"]}
		var r = e["reply"] if e["name"] == "edit" else _read(e["name"])
		return {"state": "ready", "reply": r}

	func land() -> void:
		hold = false
		for k in _t:
			_t[k]["held"] = false

	func lose(why: String) -> void:
		hold = false
		for k in _t:
			if _t[k]["held"]:
				_t[k]["held"] = false
				_t[k]["lost"] = why

	func status() -> Dictionary:
		return {"tick": 72020, "paused": true, "speed": 1.0}

	func _read(name: String) -> Variant:
		match name:
			"colony":
				return colony.duplicate(true)
			"jobs_at":
				return jobs.duplicate(true)
		return {"error": "no %s here" % name}

	func _ticket(name: String, reply) -> int:
		_next += 1
		_t[_next] = {"name": name, "reply": reply, "held": hold, "lost": ""}
		return _next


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
	await test_no_frame_uses_the_blocking_api()
	await test_refused_cancel_is_not_called_off()
	await test_lost_replies_are_log_lines_not_refusals()
	await test_bar_fits_every_count_at_real_canvases()
	if failures == 0:
		print("colony_hud_nonblock_indep_test: all passed")
	else:
		print("colony_hud_nonblock_indep_test: %d FAILED" % failures)
	quit(1 if failures > 0 else 0)


# --- requirement 2: nothing blocks ------------------------------------------------------------

## Polls, a stroke, a priority change, a cancel and a dev spawn, all with the loop busy and
## then answered: the HUD only ever sends and takes.
func test_no_frame_uses_the_blocking_api() -> void:
	var t := await make_hud()
	var hud = t[0]
	var s: FakeSession = t[1]
	var v: FakeView = t[2]
	s.hold = true
	s.jobs = fixture("reply_jobs_at_animal.json")
	arm(hud)
	v.now = pick([64, 9, 1], 4242)
	hud.tool_input(button(true, Vector2(300, 300)))
	await frames(2)
	hud.tool_input(button(false, Vector2(300, 300)))
	await pin_card(hud, 58)
	hud.card_dots.changed.emit(0)
	hud.card_cancel.pressed.emit()
	hud.dev_menu.visible = true
	var spawn: BaseButton = hud.dev_menu.find_child("Spawn", true, false)
	if spawn != null:
		spawn.pressed.emit()
	for i in 4:
		hud.refresh()
		await frames(1)
	s.land()
	for i in 4:
		hud.refresh()
		await frames(1)
	check(s.blocking.is_empty(), "no blocking: no frame called edit() or a loop-bound query() (%s)" % str(s.blocking))
	check(s.edits.size() >= 3, "no blocking: the edits still went out by edit_send (%d)" % s.edits.size())
	check(not hud.hint_box.visible, "no blocking: accepted replies, delayed, show no refusal")
	hud.queue_free()
	await frames(1)


# --- requirement 2: a refused cancel ----------------------------------------------------------

## The sim refuses a cancel: the hint says so, and when that order later ends on its own the
## log says done, not called off. An accepted cancel's order leaving reads called off.
func test_refused_cancel_is_not_called_off() -> void:
	var t := await make_hud()
	var hud = t[0]
	var s: FakeSession = t[1]
	var all: Array = s.colony["designations"]
	s.cancel_reply = fixture("reply_edit_error.json")
	s.hold = true
	await pin_card(hud, 58)
	check(hud.card_id == 58, "refused cancel: the card is on order 58")
	hud.card_cancel.pressed.emit()
	await frames(2)
	check(not hud.hint_box.visible, "refused cancel: nothing shown while the reply is pending")
	s.land()
	await frames(2)
	check(hud.hint_box.visible and hud.hint_label.text.contains(str(s.cancel_reply["error"])),
		"refused cancel: the refusal shows with the sim's reason (%s)" % hud.hint_label.text)
	# Order 58 ends by itself later.
	s.colony["designations"] = all.filter(func(d): return int(d["id"]) != 58)
	await fresh_colony(hud)
	var about := _keys_for(hud, 58)
	check("done" in about and not ("cancelled" in about),
		"refused cancel: the order's end reads done, not called off (%s)" % str(about))

	# Positive control: an accepted cancel.
	s.cancel_reply = {"ok": true, "id": null, "count": 0, "error": null, "ids": []}
	s.hold = true
	await pin_card(hud, 59)
	hud.card_cancel.pressed.emit()
	s.land()
	await frames(2)
	s.colony["designations"] = all.filter(func(d): return not (int(d["id"]) in [58, 59]))
	await fresh_colony(hud)
	about = _keys_for(hud, 59)
	check("cancelled" in about and not ("done" in about), "accepted cancel: the order's end reads called off (%s)" % str(about))
	hud.queue_free()
	await frames(1)


# --- requirement 2: lost replies ----------------------------------------------------------------

## A press whose jobs_at never comes back, and a cancel whose reply never comes back: each a
## plain log line naming why, no refusal hint, nothing left waiting.
func test_lost_replies_are_log_lines_not_refusals() -> void:
	var t := await make_hud()
	var hud = t[0]
	var s: FakeSession = t[1]
	var v: FakeView = t[2]
	s.jobs = fixture("reply_jobs_at_animal.json")
	s.hold = true
	arm(hud)
	v.now = pick([64, 9, 1], 4242)
	hud.tool_input(button(true, Vector2(300, 300)))
	await frames(1)
	s.lose("replaced")
	await frames(2)
	hud.tool_input(button(false, Vector2(300, 300)))
	await frames(2)
	var ask: Array = hud.entries.filter(func(e): return e["key"] == "lost_ask")
	check(ask.size() == 1, "lost ask: one log line (%s)" % str(hud.entries.map(func(e): return e["key"])))
	if ask.size() == 1:
		_check_plain(Words.line(ask[0]), "replaced", "lost ask")
	check(not hud.hint_box.visible, "lost ask: no refusal hint")
	check(s.edits.is_empty() and hud.brush.state == Brush.State.IDLE, "lost ask: nothing painted, the brush is idle")

	s.hold = true
	await pin_card(hud, 58)
	hud.card_cancel.pressed.emit()
	await frames(1)
	s.lose("no_reply")
	await frames(2)
	var edit: Array = hud.entries.filter(func(e): return e["key"] == "lost_edit")
	check(edit.size() == 1, "lost cancel: one log line (%s)" % str(hud.entries.map(func(e): return e["key"])))
	if edit.size() == 1:
		_check_plain(Words.line(edit[0]), "no_reply", "lost cancel")
	check(not hud.hint_box.visible, "lost cancel: no refusal hint")
	hud.queue_free()
	await frames(1)


func _check_plain(line: String, why: String, label: String) -> void:
	var reason := Words.reason("lost", why)
	check(line != "" and not line.contains("{") and reason != "" and line.contains(reason),
		"%s: plain words naming why (%s)" % [label, line])
	check(not line.to_lower().contains("refus"), "%s: not worded as a refusal (%s)" % [label, line])


# --- requirement 3: the colonist bar --------------------------------------------------------

## Screens from small laptops to 4K and ultrawide, Wrysk's 1920×720 window and a portrait
## one, through window_fit.gd as the app sizes its canvas; the colony grows from one
## colonist to a hundred and shrinks back, with and without the dev menu open.
func test_bar_fits_every_count_at_real_canvases() -> void:
	var screens := [Vector2(1920, 1080), Vector2(1920, 720), Vector2(1280, 800), Vector2(1366, 768),
		Vector2(2560, 1440), Vector2(3440, 1440), Vector2(3840, 2160), Vector2(1080, 1920)]
	var counts := [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 14, 16, 20, 24, 30, 40, 60, 100, 9, 3, 1]
	var base: Dictionary = fixture("reply_colony.json")
	var colonist: Dictionary = base["colonists"][0]
	for screen in screens:
		var canvas := Control.new()
		root.add_child(canvas)
		WindowFit.apply(canvas, screen)
		var s := FakeSession.new()
		s.colony = {"designations": [], "colonists": [], "orders": base["orders"]}
		var hud = HudScene.instantiate()
		canvas.add_child(hud)
		await frames(1)
		hud.setup(s, FakeView.new())
		hud.set_active(true)
		var bad: Array = []
		for dev in [false, true]:
			hud.dev_menu.visible = dev
			for n in counts:
				var rows := []
				for i in n:
					var c: Dictionary = colonist.duplicate(true)
					c["id"] = 9100 + i
					c["job"] = ["haul", "fell", "dig", "hunt"][i % 4]
					c["phase"] = "walking to the store" if i % 3 == 0 else "working"
					rows.append(c)
				s.colony["colonists"] = rows
				hud.refresh()
				await frames(2)
				var why := _bar_fault(hud, screen, n)
				if why != "":
					bad.append("%d colonists%s: %s" % [n, " + dev menu" if dev else "", why])
		check(bad.is_empty(), "bar at screen %dx%d (canvas %s): %s" % [screen.x, screen.y, str(canvas.size.round()),
			"fits every count" if bad.is_empty() else str(bad.slice(0, 4))])
		canvas.queue_free()
		await frames(1)


## Why the rail (round 5 option F; it replaced the colonist bar) does not fit, or "" when it
## does. Global rects: the canvas's scale applies to all of them alike, and the screen is the
## window.
func _bar_fault(hud, screen: Vector2, n: int) -> String:
	if not hud.rail.visible:
		return "hidden"
	var rows: Array = hud.rail_rows.get_children().filter(func(c): return c.visible and not c.is_queued_for_deletion())
	if rows.size() != n:
		return "%d rows for %d colonists" % [rows.size(), n]
	var win := Rect2(Vector2.ZERO, screen)
	var bar: Rect2 = hud.rail.get_global_rect()
	if not win.encloses(bar):
		return "off screen %s" % bar
	for other in [["Brush row", hud.brush_button], ["tools", hud.tools], ["log", hud.log_line]]:
		var r: Rect2 = other[1].get_global_rect()
		if other[1].is_visible_in_tree() and bar.intersects(r):
			return "overlaps the %s (%s vs %s)" % [other[0], bar, r]
	if hud.dev_menu.is_visible_in_tree() and bar.intersects(hud.dev_menu.get_global_rect()):
		return "overlaps the dev menu"
	for row in rows:
		var r: Rect2 = row.get_global_rect()
		if r.position.x < bar.position.x - 0.5 or r.end.x > bar.end.x + 0.5:
			return "a row runs past the rail's sides (%s vs %s)" % [r, bar]
	return ""


# --- helpers ---------------------------------------------------------------------------------

func make_hud() -> Array:
	var s := FakeSession.new()
	s.colony = fixture("reply_colony.json")
	var v := FakeView.new()
	var hud = HudScene.instantiate()
	root.add_child(hud)
	await frames(1)
	hud.setup(s, v)
	hud.set_active(true)
	hud.refresh()
	await frames(1)
	return [hud, s, v]


## Open the order card on `id` (pinned, as a click on its mark does).
func pin_card(hud, id: int) -> void:
	hud.pinned = id
	await frames(2)


## Ask for the colony and let the answer land (the fake answers at once unless held).
func fresh_colony(hud) -> void:
	hud._since = 0.0
	hud.refresh()
	await frames(1)
	hud.refresh()
	await frames(1)


func _keys_for(hud, id: int) -> Array:
	return hud.entries.filter(func(e): return int(e.get("designation", -1)) == id).map(func(e): return str(e["key"]))


func arm(hud) -> void:
	var key := InputEventKey.new()
	key.physical_keycode = KEY_B
	key.pressed = true
	hud.tool_key(key)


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
