extends SceneTree
## ORDERS-UI-LIVE-5-TESTS: independent checks of the colony HUD's log against "one log line per
## edit" (teammate cubarium-b7's call), headless, through the real HUD scene with a fake session
## whose edit replies and colony reads can each be held back and landed:
##   scripts/hidden.sh godot --headless --path game --script res://tests/colony_log_edit_indep_test.gd
## - a paint edit that makes N orders says one "made" line (counting its N targets) and, once
##   every one of its marks is down, one "mark is down" line; two edits of the same kind stay
##   two lines each; an edit's marks landing over several reads still fold to one line;
## - per-order events (taken, refused, interrupted, impossible) keep one line per order;
## - the edit's reply and the colony read arriving in either order (the reply taken after a read
##   showing its orders; a read sent before the stroke landing after its reply) neither lose nor
##   repeat the edit's lines;
## - the press on stand 0 asks jobs_at with stand 0 and the stroke names stand 0.

const HudScene := preload("res://ui/colony/colony_hud.tscn")

var failures := 0


## Modelled on the session's order of work: the sim takes edits and reads in the order they
## are sent, so an edit's orders join `rows` when it is sent, and a colony read is the colony as
## it is when the read is sent (a read sent before an edit does not show its orders). Each
## `edit_send` pops one queued `[reply, new rows]`. `hold_edits` / `hold_reads` keep new tickets
## of that sort pending until `land_edits()` / `land_reads()`.
class FakeSession:
	extends RefCounted
	var rows := {}  # id -> order row
	var jobs := {"jobs": ["fell"], "target": "stand", "species": "Vaulttree"}
	var queued: Array = []
	var hold_edits := false
	var hold_reads := false
	var edits: Array = []
	var asks: Array = []
	var _next := 0
	var _t := {}  # ticket -> {"name", "reply", "held"}

	func query(name: String, _args) -> Variant:
		if name == "summary":
			return {"voxel_m": 0.125, "width": 512}
		return {"error": "blocking %s not expected" % name}

	func query_send(name: String, args) -> int:
		match name:
			"jobs_at":
				asks.append(args.duplicate(true))
				return _ticket(name, jobs.duplicate(true), false)
			"colony":
				return _ticket(name, colony(), hold_reads)
		return _ticket(name, {"error": "no %s here" % name}, false)

	func edit_send(p: Dictionary) -> int:
		edits.append(p.duplicate(true))
		if queued.is_empty():
			return _ticket("edit", {"ok": false, "id": null, "count": 0, "error": "nothing queued", "ids": []}, hold_edits)
		var q: Array = queued.pop_front()
		for d in q[1]:
			rows[int(d["id"])] = d.duplicate(true)
		return _ticket("edit", q[0], hold_edits)

	func colony() -> Dictionary:
		var ids := rows.keys()
		ids.sort()
		return {"designations": ids.map(func(id): return rows[id].duplicate(true)), "colonists": []}

	func take_reply(ticket: int) -> Dictionary:
		if not _t.has(ticket):
			return {"state": "lost", "why": "unknown"}
		var e: Dictionary = _t[ticket]
		if e["held"]:
			return {"state": "pending"}
		_t.erase(ticket)
		return {"state": "ready", "reply": e["reply"]}

	func land_edits() -> void:
		hold_edits = false
		for k in _t:
			if _t[k]["name"] == "edit":
				_t[k]["held"] = false

	func land_reads() -> void:
		hold_reads = false
		for k in _t:
			if _t[k]["name"] == "colony":
				_t[k]["held"] = false

	func status() -> Dictionary:
		return {"tick": 72020, "paused": true, "speed": 1.0}

	func _ticket(name: String, reply, held: bool) -> int:
		_next += 1
		_t[_next] = {"name": name, "reply": reply, "held": held}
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
	await test_two_fell_edits_two_lines_each_down_once_all_down()
	await test_per_order_events_keep_one_line_per_order()
	await test_colony_read_and_edit_reply_in_either_order()
	if failures == 0:
		print("colony_log_edit_indep_test: all passed")
	else:
		print("colony_log_edit_indep_test: %d FAILED" % failures)
	quit(1 if failures > 0 else 0)


# --- one line per edit, by edit not by kind ---------------------------------------------------

## Two fell strokes (the first pressed on stand 0) make three orders and two orders, all en
## route and first seen by the same read. Then the marks land over three reads: 80; then 81, 82 and 90; then 91.
func test_two_fell_edits_two_lines_each_down_once_all_down() -> void:
	var t := await make_hud()
	var hud = t[0]
	var s: FakeSession = t[1]
	var v: FakeView = t[2]
	s.queued = [edit(80, [80, 81, 82], 1), edit(90, [90, 91], 2)]
	var from: int = hud.entries.size()
	# Both strokes within one frame, so one colony read shows both edits' orders.
	stroke_now(hud, v, 0)
	stroke_now(hud, v, 7)
	check(s.asks.size() >= 1 and int(s.asks[0].get("stand", -1)) == 0,
		"stand 0: the press asks jobs_at with stand 0 (%s)" % str(s.asks))
	check(s.edits.size() == 2, "two strokes, two edits sent (%d)" % s.edits.size())
	if s.edits.size() == 2:
		check(s.edits[0]["colony"].get("stands", []) == [0], "stand 0: the first stroke names stand 0 (%s)" % str(s.edits[0]))
		check(s.edits[1]["colony"].get("stands", []) == [7], "the second stroke names its own stand (%s)" % str(s.edits[1]))
	await fresh_colony(hud)
	var made := new_of(hud, from, ["made", "made_instant"])
	check(made.size() == 2, "two fell edits: two made lines, not one per kind nor one per order (%s)" % brief(made))
	if made.size() == 2:
		var counts := [int(made[0]["count"]), int(made[1]["count"])]
		counts.sort()
		check(counts == [3, 4], "each edit's line counts its own targets (3, and 2+2) (%s)" % brief(made))

	# 80 lands: edit 1 still has two marks en route.
	s.rows[80] = landed(s.rows[80])
	from = hud.entries.size()
	await fresh_colony(hud)
	check(new_of(hud, from, ["delivered"]).is_empty(), "one of three marks down: no 'mark is down' yet (%s)" % brief(hud.entries.slice(from)))

	# 81, 82 land (edit 1 all down) and 90 (edit 2 half down).
	for id in [81, 82, 90]:
		s.rows[id] = landed(s.rows[id])
	from = hud.entries.size()
	await fresh_colony(hud)
	var down := new_of(hud, from, ["delivered"])
	check(down.size() == 1 and int(down[0]["designation"]) in [80, 81, 82],
		"edit 1 all down: one 'mark is down' line for it; none for half-down edit 2 (%s)" % brief(down))

	# A read with nothing new says nothing again.
	from = hud.entries.size()
	await fresh_colony(hud)
	check(hud.entries.size() == from, "an unchanged read says nothing (%s)" % brief(hud.entries.slice(from)))

	s.rows[91] = landed(s.rows[91])
	from = hud.entries.size()
	await fresh_colony(hud)
	down = new_of(hud, from, ["delivered"])
	check(down.size() == 1 and int(down[0]["designation"]) in [90, 91],
		"edit 2 all down: one 'mark is down' line for it (%s)" % brief(down))
	check(all_of(hud, ["delivered"]).size() == 2, "two edits, two 'mark is down' lines in all (%s)" % brief(all_of(hud, ["delivered"])))
	await drop(hud)


# --- per-order events are never folded ---------------------------------------------------------

## One edit of four orders, all down. In one read: two colonists refuse two of its orders for
## the same reason, a third takes another, and the fourth turns impossible; then the taker is
## interrupted while a second order turns impossible for the same reason as the first.
func test_per_order_events_keep_one_line_per_order() -> void:
	var t := await make_hud()
	var hud = t[0]
	var s: FakeSession = t[1]
	var v: FakeView = t[2]
	s.queued = [edit(40, [40, 41, 42, 43], 1)]
	await stroke(hud, v, 3)
	await fresh_colony(hud)
	for id in s.rows:
		s.rows[id] = landed(s.rows[id])
	await fresh_colony(hud)

	s.rows[40]["refused"] = [{"by": 9001, "why": "too_far", "last": 72100}]
	s.rows[41]["refused"] = [{"by": 9002, "why": "too_far", "last": 72100}]
	s.rows[42]["by"] = 9003
	s.rows[42]["status"] = "claimed"
	s.rows[43]["blocked"] = "no_store_room"
	var from: int = hud.entries.size()
	await fresh_colony(hud)
	var refused := new_of(hud, from, ["refused"])
	check(refused.size() == 2 and _ids(refused) == [40, 41],
		"two refusals of one edit's orders, same reason: two lines, one per order (%s)" % brief(refused))
	check(_ids(new_of(hud, from, ["taken"])) == [42], "a taken order keeps its line (%s)" % brief(hud.entries.slice(from)))
	check(_ids(new_of(hud, from, ["impossible"])) == [43], "an impossible order keeps its line (%s)" % brief(hud.entries.slice(from)))

	s.rows[42]["by"] = null
	s.rows[42]["status"] = "open"
	s.rows[42]["interrupted"] = {"by": 9003, "cause": "hungry", "since": 72200}
	s.rows[41]["blocked"] = "no_store_room"
	from = hud.entries.size()
	await fresh_colony(hud)
	check(_ids(new_of(hud, from, ["interrupted"])) == [42], "an interrupted order keeps its line (%s)" % brief(hud.entries.slice(from)))
	check(_ids(new_of(hud, from, ["impossible"])) == [41],
		"a second order of the edit turning impossible for the same reason gets its own line (%s)" % brief(hud.entries.slice(from)))
	await drop(hud)


# --- the read and the reply in either order ----------------------------------------------------

## (a) The edit's reply is taken late: colony reads showing its three orders land first. (b) A
## colony read sent just before the stroke lands just after its reply (without its orders), and
## the next read shows them. (c) The plain order, reply then read. Each edit says one made line
## and, when all its marks are down, one 'down' line: none lost, none repeated.
func test_colony_read_and_edit_reply_in_either_order() -> void:
	var t := await make_hud()
	var hud = t[0]
	var s: FakeSession = t[1]
	var v: FakeView = t[2]

	# (a) read before reply.
	s.queued = [edit(50, [50, 51, 52], 1)]
	s.hold_edits = true
	var from: int = hud.entries.size()
	await stroke(hud, v, 5)
	check(s.edits.size() == 1, "(a) the stroke is sent (%d)" % s.edits.size())
	await fresh_colony(hud)
	await fresh_colony(hud)
	s.land_edits()
	await frames(2)
	await fresh_colony(hud)
	var made := new_of(hud, from, ["made", "made_instant"])
	check(made.size() == 1, "(a) read before reply: one made line for the edit (%s)" % brief(made))
	for id in [50, 51, 52]:
		s.rows[id] = landed(s.rows[id])
	await fresh_colony(hud)
	await fresh_colony(hud)
	check(new_of(hud, from, ["delivered"]).size() == 1, "(a) one 'mark is down' line once all are down (%s)" % brief(new_of(hud, from, ["delivered"])))

	# (b) a stale read in flight across the stroke.
	s.queued = [edit(60, [60, 61, 62], 1)]
	from = hud.entries.size()
	s.hold_reads = true
	hud._since = 0.0
	hud.refresh()  # the read goes out before the stroke: it cannot show the stroke's orders
	await frames(1)
	await stroke(hud, v, 6)  # its reply lands at once
	s.land_reads()
	await frames(2)
	await fresh_colony(hud)
	await fresh_colony(hud)
	made = new_of(hud, from, ["made", "made_instant"])
	check(made.size() == 1 and int(made[0]["count"]) == 3,
		"(b) a read from before the stroke landing after its reply: one made line counting 3 (%s)" % brief(made))
	for id in [60, 61, 62]:
		s.rows[id] = landed(s.rows[id])
	await fresh_colony(hud)
	check(new_of(hud, from, ["delivered"]).size() == 1, "(b) one 'mark is down' line (%s)" % brief(new_of(hud, from, ["delivered"])))

	# (c) reply, then read.
	s.queued = [edit(70, [70, 71], 1)]
	from = hud.entries.size()
	await stroke(hud, v, 8)
	await fresh_colony(hud)
	made = new_of(hud, from, ["made", "made_instant"])
	check(made.size() == 1 and int(made[0]["count"]) == 2, "(c) reply then read: one made line counting 2 (%s)" % brief(made))
	await drop(hud)


# --- helpers ---------------------------------------------------------------------------------

func make_hud() -> Array:
	var s := FakeSession.new()
	var v := FakeView.new()
	var hud = HudScene.instantiate()
	root.add_child(hud)
	await frames(1)
	hud.setup(s, v)
	hud.set_active(true)
	await fresh_colony(hud)  # the baseline read
	arm(hud)
	return [hud, s, v]


func drop(hud) -> void:
	hud.queue_free()
	await frames(1)


## Press on stand `stand` (a crown pick) and release at once: one fell stroke.
func stroke(hud, v: FakeView, stand: int) -> void:
	v.now = {"cell": Vector3i(100 + stand, 38, 30), "animal": -1, "stand": stand, "face": 0, "kind": 2, "sky": false}
	hud.tool_input(button(true, Vector2(300, 300)))
	await frames(1)
	hud.tool_input(button(false, Vector2(300, 300)))
	await frames(1)


## The same, press and release in one frame (the fake answers jobs_at at once).
func stroke_now(hud, v: FakeView, stand: int) -> void:
	v.now = {"cell": Vector3i(100 + stand, 38, 30), "animal": -1, "stand": stand, "face": 0, "kind": 2, "sky": false}
	hud.tool_input(button(true, Vector2(300, 300)))
	hud.tool_input(button(false, Vector2(300, 300)))


## An order whose drone is en route.
func order(id: int, cells: int) -> Dictionary:
	return {"id": id, "kind": "fell", "status": "open", "by": null, "cells": cells, "blocked": null, "priority": 3,
		"at": [float(id), 5.0, 6.0], "not_delivered": {"reason": "en_route", "eta_tick": 100, "eta_s": 2.0,
		"from": [0.0, 0.0, 0.0], "launched_tick": 60}, "interrupted": null, "refused": []}


func landed(d: Dictionary) -> Dictionary:
	var x: Dictionary = d.duplicate(true)
	x["not_delivered"] = null
	return x


## A paint reply naming `ids` (first `id`) and its orders, each `cells` targets, en route.
func edit(id: int, ids: Array, cells: int) -> Array:
	return [{"ok": true, "id": id, "count": ids.size(), "error": null, "ids": ids}, ids.map(func(i): return order(i, cells))]


## Ask for the colony and let the answer land (unless reads are held).
func fresh_colony(hud) -> void:
	hud._since = 0.0
	hud.refresh()
	await frames(1)
	hud.refresh()
	await frames(1)


func new_of(hud, from: int, keys: Array) -> Array:
	return hud.entries.slice(from).filter(func(e): return str(e["key"]) in keys)


func all_of(hud, keys: Array) -> Array:
	return hud.entries.filter(func(e): return str(e["key"]) in keys)


func _ids(entries: Array) -> Array:
	var out := entries.map(func(e): return int(e.get("designation", -1)))
	out.sort()
	return out


func brief(entries: Array) -> String:
	return str(entries.map(func(e): return "%s#%d×%d%s" % [e["key"], int(e.get("designation", -1)), int(e.get("count", 0)),
		(":" + str(e["reason"])) if str(e.get("reason", "")) != "" else ""]))


func arm(hud) -> void:
	var key := InputEventKey.new()
	key.physical_keycode = KEY_B
	key.pressed = true
	hud.tool_key(key)


func frames(n: int) -> void:
	for i in n:
		await process_frame


func button(pressed: bool, at: Vector2) -> InputEventMouseButton:
	var e := InputEventMouseButton.new()
	e.button_index = MOUSE_BUTTON_LEFT
	e.pressed = pressed
	e.position = at
	return e


func check(ok: bool, what: String) -> void:
	if ok:
		print("  ok   " + what)
	else:
		failures += 1
		print("  FAIL " + what)
