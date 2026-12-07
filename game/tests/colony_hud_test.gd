extends SceneTree
## ORDERS-UI-SHELL: the colony HUD's brush, ring, log and dev payloads against the colony
## fixtures, with a fake picker and a fake session (no renderer, no world), headless:
##   scripts/hidden.sh godot --headless --path game --script res://tests/colony_hud_test.gd
##
## Fixtures: ORDERS-BRUSH's, generated from the Rust types (checkpoint 1, 65458331), in
## tests/colony_fixtures/.

const Brush := preload("res://ui/colony/colony_brush.gd")
const Log := preload("res://ui/colony/colony_log.gd")
const Dev := preload("res://ui/colony/colony_dev.gd")
const HudScene := preload("res://ui/colony/colony_hud.tscn")
const TopBarScene := preload("res://ui/top_bar.tscn")
const DIRS := ["res://tests/colony_fixtures/"]
## Keys a paint payload may carry or leave out (`priority` is optional, `instant` dev-only).
const OPTIONAL := ["priority", "instant"]

var failures := 0
var dir := ""


class FakePicker:
	extends RefCounted
	## What free_pick returns now; the test sets it before each step.
	var now := {}
	func free_pick() -> Dictionary:
		return now


## The session's send-now, take-later calls; replies land on the first take
## (colony_hud_nonblock_test.gd holds them back).
class FakeSession:
	extends RefCounted
	var replies := {}
	var queries: Array = []
	var edits: Array = []
	var edit_reply := {"ok": true, "id": 61, "count": 1, "error": null, "ids": [61]}
	var _next := 0
	var _answers := {}
	func query(name: String, args) -> Variant:
		return replies.get(name, {"error": "unknown query %s" % name})
	func query_send(name: String, args) -> int:
		queries.append([name, args])
		return _ticket(query(name, args))
	func edit_send(payload: Dictionary) -> int:
		edits.append(payload.duplicate(true))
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
		return {"tick": 72020, "paused": true, "speed": 1.0}


## A fake WorldView for the HUD: picks from a FakePicker, a flat projection, and records.
class FakeView:
	extends RefCounted
	var picker := FakePicker.new()
	var followed: Array = []
	var focused: Array = []
	func free_pick() -> Dictionary:
		return picker.free_pick()
	func world_screen(p: Vector3) -> Vector2:
		return Vector2(p.x * 2.0, p.z * 2.0)
	func animal_screen(_id: int) -> Vector2:
		return Vector2(-1, -1)
	func set_focus(p: Vector3) -> void:
		focused.append(p)
	func follow(id: int) -> void:
		followed.append(id)
	func free_focus() -> Variant:
		return Vector3(80, 40, 80)


func _initialize() -> void:
	for d in DIRS:
		if FileAccess.file_exists(d + "edit_paint.json"):
			dir = d
			break
	print("colony_hud_test: fixtures from %s" % dir)
	test_stroke_payload("edit_paint.json")
	test_stroke_payload("edit_paint_seam.json")
	test_hunt_click()
	test_tree_ring_gather()
	test_crown_pick_names_its_stand()
	test_release_inside_ring()
	test_ground_press()
	test_refused_paint_hints()
	test_ring_segments()
	test_four_states()
	test_log_lifecycle()
	test_pass_reasons()
	test_dev_box()
	test_stand_zero_pick()
	test_one_line_per_edit()
	await test_hud_routing()
	await test_hud_one_line_per_edit()
	if failures == 0:
		print("colony_hud_test: all passed")
	else:
		print("colony_hud_test: %d FAILED" % failures)
	quit(1 if failures > 0 else 0)


# --- the brush --------------------------------------------------------------------------------

## A scripted stroke over the fixture's cells (with repeats, as a dragging cursor gives them),
## started on a tree whose ring is flicked through the fixture's kind, yields the fixture's
## payload: its keys and types, and its values.
func test_stroke_payload(name: String) -> void:
	var want: Dictionary = fixture(name)
	var op: Dictionary = want["colony"]
	var cells: Array = op["at"]
	var s := FakeSession.new()
	s.replies["jobs_at"] = fixture("reply_jobs_at_tree.json")
	var jobs: Array = s.replies["jobs_at"]["jobs"]
	var p := FakePicker.new()
	var b := make_brush(p, s)
	b.radius = int(op["radius"])
	p.now = pick(cells[0], _first_animal(op))
	check(b.press(Vector2(500, 300)) == Brush.State.RING, name + ": a tree opens the ring")
	var seg := jobs.find(op["kind"])
	check(seg >= 0, name + ": the tree's jobs offer " + str(op["kind"]))
	b.motion(Vector2(500, 300) + Brush.ring_direction(seg, jobs.size()) * 80.0)
	check(b.state == Brush.State.PAINTING and b.kind == op["kind"], name + ": the flick picks " + str(op["kind"]))
	# The cursor wanders: repeats and back-tracks are dropped, the order kept.
	var path: Array = []
	for i in cells.size():
		path.append(cells[i])
		path.append(cells[i])
		if i > 0:
			path.append(cells[i - 1])
	for c in path:
		p.now = pick(c)
		b.sample()
	var sent := b.release(Vector2(620, 340))
	check(s.edits.size() == 1, name + ": one edit sent (%d)" % s.edits.size())
	check_payload(sent, want, name)
	check(s.edits.size() == 1 and s.edits[0] == sent, name + ": the edit sent is the payload")


## A click on an animal (one job, hunt) paints at once: its cell and its id.
func test_hunt_click() -> void:
	var want: Dictionary = fixture("edit_paint_hunt_click.json")
	var op: Dictionary = want["colony"]
	var s := FakeSession.new()
	s.replies["jobs_at"] = fixture("reply_jobs_at_animal.json")
	var p := FakePicker.new()
	var b := make_brush(p, s)
	b.radius = int(op["radius"])
	var animal := int(op["animals"][0])
	# The click lands on the animal's body: a stamped cell, with its id.
	var body := [64, 9, 1]
	p.now = pick(body, animal)
	check(b.press(Vector2(300, 300)) == Brush.State.PAINTING, "hunt click: one job paints at once")
	var asked: Array = s.queries[0]
	check(asked[0] == "jobs_at" and int(asked[1]["animal"]) == animal and asked[1]["cell"] == body,
		"hunt click: jobs_at asked about the pick (%s)" % str(asked))
	var sent := b.release(Vector2(301, 300))
	check_payload(sent, want, "hunt click")


func test_tree_ring_gather() -> void:
	var s := FakeSession.new()
	s.replies["jobs_at"] = fixture("reply_jobs_at_tree.json")
	var p := FakePicker.new()
	var b := make_brush(p, s)
	p.now = pick([77, 33, 41])
	b.press(Vector2(400, 400))
	check(b.state == Brush.State.RING and b.ring_jobs == s.replies["jobs_at"]["jobs"], "tree: the ring holds its jobs")
	var gather: int = b.ring_jobs.find("gather")
	# Inside the pick distance nothing is chosen yet, but the segment is lit.
	b.motion(Vector2(400, 400) + Brush.ring_direction(gather, b.ring_jobs.size()) * 20.0)
	check(b.state == Brush.State.RING and b.ring_hot == gather, "tree: the segment under the pointer is lit, not chosen")
	b.motion(Vector2(400, 400) + Brush.ring_direction(gather, b.ring_jobs.size()) * 90.0)
	check(b.state == Brush.State.PAINTING and b.kind == "gather", "tree: a flick through gather paints gather")
	# The choice holds for the whole stroke: crossing back over the ring changes nothing.
	b.motion(Vector2(400, 400) + Brush.ring_direction(1 - gather, 2) * 90.0)
	check(b.kind == "gather", "tree: one ring per stroke")
	var sent := b.release(Vector2(500, 400))
	check(not sent.is_empty() and sent["colony"]["kind"] == "gather", "tree: the edit is a gather paint")


## PICK-STAND: a press on a tree's crown (a stamped plant cell above the root, with the stand id
## the renderer's pick names there) asks `jobs_at` with that stand and the face hit; the tree's
## two jobs open the ring; the flick through fell paints fell, and the stroke carries the stand
## once in `stands` (the crown cells stay in `at`), however often the cursor crosses it.
func test_crown_pick_names_its_stand() -> void:
	var s := FakeSession.new()
	s.replies["jobs_at"] = fixture("reply_jobs_at_tree.json")
	var p := FakePicker.new()
	var b := make_brush(p, s)
	var stand := 4242
	var crown := [80, 47, 41]
	p.now = {"cell": Vector3i(80, 47, 41), "animal": -1, "stand": stand, "face": 4, "kind": 2, "sky": false}
	b.press(Vector2(400, 400))
	var asked: Array = s.queries[0] if not s.queries.is_empty() else ["", {}]
	check(asked[0] == "jobs_at" and int(asked[1].get("stand", -1)) == stand and asked[1]["cell"] == crown
		and int(asked[1].get("face", -1)) == 4 and int(asked[1]["animal"]) == -1,
		"crown: jobs_at asked with the pick's stand and face (%s)" % str(asked))
	check(b.state == Brush.State.RING and b.ring_jobs.size() == 2, "crown: the ring opens for the tree's two jobs (%s)" % str(b.ring_jobs))
	var fell: int = b.ring_jobs.find("fell")
	b.motion(Vector2(400, 400) + Brush.ring_direction(fell, b.ring_jobs.size()) * 90.0)
	check(b.state == Brush.State.PAINTING and b.kind == "fell", "crown: a flick through fell paints fell")
	p.now = {"cell": Vector3i(81, 47, 41), "animal": -1, "stand": stand, "face": 1, "kind": 2, "sky": false}
	b.sample()
	b.sample()
	var sent := b.release(Vector2(500, 400))
	var op: Dictionary = sent.get("colony", {})
	check(op.get("stands", []) == [stand], "crown: the stroke names the stand once (%s)" % str(op))
	check(op.get("at", []) == [crown, [81, 47, 41]], "crown: the crown cells stay in at (%s)" % str(op.get("at")))
	# A stroke with no stand under it leaves `stands` out, as the frozen payload has it.
	var b2 := make_brush(p, s)
	p.now = pick([77, 33, 41])
	b2.press(Vector2(400, 400))
	b2.motion(Vector2(400, 400) + Brush.ring_direction(0, b2.ring_jobs.size()) * 90.0)
	var plain := b2.release(Vector2(500, 400))
	check(not plain.get("colony", {}).has("stands"), "no stand picked: no stands key (%s)" % str(plain))


## ORDERS-UI-LIVE-5: stand id 0 is a real stand (capture 4 pressed on Vaulttree 0): the press
## asks `jobs_at` with stand 0, and the stroke names stand 0 in `stands`.
func test_stand_zero_pick() -> void:
	var s := FakeSession.new()
	s.replies["jobs_at"] = {"jobs": ["fell"], "target": "stand", "species": "Vaulttree"}
	var p := FakePicker.new()
	var b := make_brush(p, s)
	p.now = {"cell": Vector3i(108, 38, 30), "animal": -1, "stand": 0, "face": 0, "kind": 2, "sky": false}
	check(b.press(Vector2(400, 400)) == Brush.State.PAINTING and b.kind == "fell", "stand 0: one job (fell) paints at once")
	var asked: Array = s.queries[0] if not s.queries.is_empty() else ["", {}]
	check(asked[0] == "jobs_at" and int(asked[1].get("stand", -1)) == 0, "stand 0: jobs_at asked with stand 0 (%s)" % str(asked))
	p.now = {"cell": Vector3i(108, 37, 30), "animal": -1, "stand": 0, "face": 0, "kind": 2, "sky": false}
	b.sample()
	var sent := b.release(Vector2(420, 400))
	check(sent.get("colony", {}).get("stands", []) == [0], "stand 0: the stroke names stand 0 (%s)" % str(sent))
	check(b.last_reply is Dictionary and b.last_state == "ready", "stand 0: the stroke's reply is taken (%s, %s)" % [str(b.last_reply), b.last_state])


## ORDERS-UI-LIVE-5: one log line per edit. A fell stroke that made three orders says "Marked 3"
## once, not "Marked 1" three times; its "mark is down" waits until all three are down and is
## said once; an order of another edit keeps its own lines.
func test_one_line_per_edit() -> void:
	var flying := func(id: int, cells: int) -> Dictionary:
		return {"id": id, "kind": "fell", "status": "open", "by": null, "cells": cells, "blocked": null, "priority": 3,
			"at": [float(id), 5.0, 6.0], "not_delivered": {"reason": "en_route", "eta_tick": 100, "eta_s": 2.0,
			"from": [0.0, 0.0, 0.0], "launched_tick": 60}, "interrupted": null, "refused": []}
	var down := func(d: Dictionary) -> Dictionary:
		var x: Dictionary = d.duplicate(true)
		x["not_delivered"] = null
		return x
	var edit_of := {80: 80, 81: 80, 82: 80}
	var said := {}
	var base := {"designations": [], "colonists": []}
	var a := {"designations": [flying.call(80, 1), flying.call(81, 1), flying.call(82, 1), flying.call(90, 4)], "colonists": []}
	var made: Array = Log.group(Log.diff(base, a), edit_of, a, said)
	check(_keys(made) == ["made", "made"], "edit: three orders of one edit and one of another make two lines (%s)" % str(_keys(made)))
	if made.size() == 2:
		check(int(made[0]["count"]) == 3 and int(made[0]["designation"]) == 80, "edit: the edit's line counts its three orders (%s)" % str(made[0]))
		check(int(made[1]["count"]) == 4 and int(made[1]["designation"]) == 90, "edit: the other order keeps its own line (%s)" % str(made[1]))
	# Two of the three land: nothing yet for the edit.
	var b := {"designations": [down.call(a["designations"][0]), down.call(a["designations"][1]), a["designations"][2], a["designations"][3]], "colonists": []}
	check(Log.group(Log.diff(a, b), edit_of, b, said).is_empty(), "edit: no line while one of its marks is still en route")
	# The last lands: one line for the edit.
	var c := {"designations": [b["designations"][0], b["designations"][1], down.call(a["designations"][2]), a["designations"][3]], "colonists": []}
	var landed: Array = Log.group(Log.diff(b, c), edit_of, c, said)
	check(_keys(landed) == ["delivered"] and int(landed[0]["count"]) == 3, "edit: one 'mark is down' line when all three are down (%s)" % str(landed))
	# Taken is about a colonist and one order: not folded.
	var t: Dictionary = c["designations"][0].duplicate(true)
	t["by"] = 9001
	var e := {"designations": [t, c["designations"][1], c["designations"][2], c["designations"][3]], "colonists": []}
	check(_keys(Log.group(Log.diff(c, e), edit_of, e, said)) == ["taken"], "edit: a colonist taking one order keeps its line")


func test_release_inside_ring() -> void:
	var s := FakeSession.new()
	s.replies["jobs_at"] = fixture("reply_jobs_at_tree.json")
	var p := FakePicker.new()
	var b := make_brush(p, s)
	p.now = pick([77, 33, 41])
	b.press(Vector2(400, 400))
	b.motion(Vector2(410, 405))
	var sent := b.release(Vector2(410, 405))
	check(sent.is_empty() and s.edits.is_empty(), "ring: releasing inside it sends nothing")
	check(b.state == Brush.State.IDLE and b.armed, "ring: cancelled, the brush stays armed")


func test_ground_press() -> void:
	var s := FakeSession.new()
	s.replies["jobs_at"] = fixture("reply_jobs_at_ground.json")
	var p := FakePicker.new()
	var b := make_brush(p, s)
	p.now = pick([20, 30, 40])
	check(b.press(Vector2(200, 200)) == Brush.State.IDLE, "ground: no stroke")
	check(b.hint != "", "ground: a hint")
	b.motion(Vector2(300, 260))
	b.sample()
	var sent := b.release(Vector2(300, 260))
	check(sent.is_empty() and s.edits.is_empty(), "ground: nothing sent")
	# The sky: nothing picked, nothing asked.
	p.now = {"animal": -1, "sky": true}
	var asked := s.queries.size()
	b.press(Vector2(10, 10))
	check(s.queries.size() == asked and b.state == Brush.State.IDLE, "sky: nothing asked, no stroke")


func test_refused_paint_hints() -> void:
	var s := FakeSession.new()
	s.replies["jobs_at"] = fixture("reply_jobs_at_animal.json")
	s.edit_reply = fixture("reply_edit_error.json")
	var p := FakePicker.new()
	var b := make_brush(p, s)
	p.now = pick([64, 9, 1], 7)
	b.press(Vector2(10, 10))
	b.release(Vector2(10, 10))
	check(s.edits.size() == 1 and b.hint.contains(str(s.edit_reply["error"])), "refused paint: the hint says why (%s)" % b.hint)
	var ok: Dictionary = fixture("reply_edit_paint.json")
	check(ok.get("ids") is Array and ok["ids"].size() >= 1, "reply_edit_paint: ids is a list")


func test_ring_segments() -> void:
	for n in [2, 3, 4]:
		for i in n:
			check(Brush.ring_segment(Brush.ring_direction(i, n) * 60.0, n) == i, "ring: segment %d of %d maps back" % [i, n])
	check(Brush.ring_segment(Vector2.ZERO, 2) == -1, "ring: no direction, no segment")


# --- the log and the marks -------------------------------------------------------------------

## Orders 57 to 60 exercise interrupted, impossible, refused and not delivered: four
## mark states, and four different log keys when each case arises.
func test_four_states() -> void:
	var r: Dictionary = fixture("reply_colony.json")
	var want := {57: Log.INTERRUPTED, 58: Log.IMPOSSIBLE, 59: Log.REFUSED, 60: Log.NOT_DELIVERED}
	var states := {}
	for d in r["designations"]:
		var id := int(d["id"])
		if id == 58:
			# HUD-WAITING: the fixture's waiting reason no longer exercises impossible.
			d["blocked"] = "unreachable"
		if want.has(id):
			states[id] = Log.order_state(d)
			check(states[id] == want[id], "mark: order %d is %s (%s)" % [id, want[id], states[id]])
	# Each case arising: the baseline has none of them; order 60 fails delivery after flying.
	var before: Dictionary = r.duplicate(true)
	for d in before["designations"]:
		d["blocked"] = null
		d["interrupted"] = null
		d["refused"] = []
		d["by"] = null if int(d["id"]) != 57 else d["by"]
	var after: Dictionary = r.duplicate(true)
	for d in after["designations"]:
		if int(d["id"]) == 60:
			d["not_delivered"] = {"reason": "no_drone_origin", "eta_tick": null, "eta_s": null}
	var keys := {}
	for e in Log.diff(before, after):
		if want.has(e["designation"]) and e["key"] in Log.FOUR:
			keys[e["designation"]] = e["key"]
	var distinct := {}
	for id in want:
		check(keys.get(id) == want[id], "log: order %d's line key is %s (%s)" % [id, want[id], keys.get(id)])
		distinct[keys.get(id)] = true
	check(distinct.size() == 4, "log: four different keys for the four cases")
	# Every key has a line, and the reasons in the fixture have words.
	for e in Log.diff(before, after):
		var line := preload("res://ui/colony/colony_words.gd").line(e)
		check(line != "" and not line.contains("{"), "words: %s has a filled line (%s)" % [e["key"], line])


## Made, delivered, taken, done; the first reply is the baseline; a cancel reads as called off.
func test_log_lifecycle() -> void:
	var base := {"designations": [], "colonists": [{"id": 9001, "at": [1.0, 2.0, 3.0]}]}
	check(Log.diff({}, base).is_empty(), "log: the first reply says nothing")
	var flying := {"id": 70, "kind": "fell", "status": "open", "by": null, "cells": 3, "blocked": null, "priority": 3,
		"at": [4.0, 5.0, 6.0], "not_delivered": {"reason": "en_route", "eta_tick": 100, "eta_s": 2.0,
		"from": [0.0, 0.0, 0.0], "launched_tick": 60}, "interrupted": null, "refused": []}
	var a := {"designations": [flying], "colonists": base["colonists"]}
	check(_keys(Log.diff(base, a)) == ["made"], "log: a new order with its drone out is made (%s)" % str(_keys(Log.diff(base, a))))
	var landed: Dictionary = flying.duplicate(true)
	landed["not_delivered"] = null
	var b := {"designations": [landed], "colonists": base["colonists"]}
	check(_keys(Log.diff(a, b)) == ["delivered"], "log: its drone arrives")
	var taken: Dictionary = landed.duplicate(true)
	taken["by"] = 9001
	taken["status"] = "claimed"
	var c := {"designations": [taken], "colonists": base["colonists"]}
	var e: Array = Log.diff(b, c)
	check(_keys(e) == ["taken"] and e[0]["colonist"] == 9001, "log: taken, by whom")
	var gone := {"designations": [], "colonists": base["colonists"]}
	check(_keys(Log.diff(c, gone)) == ["done"], "log: a vanished order is done")
	check(_keys(Log.diff(c, gone, {70: true})) == ["cancelled"], "log: one this HUD cancelled is called off")


## BRUSH-REASON: each reason the assignment pass sets on an order nobody takes has its own words
## (not the name fallback); an order that shows one and is then taken reads impossible, then
## logs taken and reads claimed.
func test_pass_reasons() -> void:
	const Words := preload("res://ui/colony/colony_words.gd")
	for why in ["no_colonist_free", "all_resting", "route_not_ready", "no_store_room", "no_reachable_store",
			"unreachable", "claimed_by_another", "waiting_to_commit"]:
		check(Words.REASONS["impossible"].has(why), "words: the pass reason %s has its own words" % why)
	var open := {"id": 80, "kind": "fell", "status": "open", "by": null, "cells": 1, "blocked": null, "priority": 3,
		"at": [4.0, 5.0, 6.0], "not_delivered": null, "interrupted": null, "refused": []}
	var stuck: Dictionary = open.duplicate(true)
	stuck["blocked"] = "no_store_room"
	var a := {"designations": [open], "colonists": []}
	var b := {"designations": [stuck], "colonists": []}
	var e: Array = Log.diff(a, b)
	check(_keys(e) == ["impossible"] and Words.line(e[0]).contains(Words.REASONS["impossible"]["no_store_room"]),
		"log: a full store reads impossible with its words (%s)" % str(_keys(e)))
	check(Log.order_state(stuck) == Log.IMPOSSIBLE, "mark: the stuck order is impossible")
	var taken: Dictionary = open.duplicate(true)
	taken["by"] = 9001
	taken["status"] = "claimed"
	var c := {"designations": [taken], "colonists": []}
	check(_keys(Log.diff(b, c)) == ["taken"], "log: the reason clears when it is taken (%s)" % str(_keys(Log.diff(b, c))))
	check(Log.order_state(taken) == "claimed", "mark: then claimed")


func test_dev_box() -> void:
	var drags = JSON.parse_string(FileAccess.get_file_as_string("res://tests/colony_fixtures/drags.json"))
	for d in drags:
		var got := Dev.box_payload(d["kind"], normal(d["a"]), normal(d["b"]), d["layer"], normal(d["face"]), int(d["width"]), int(d["depth"]), bool(d["wrap_z"]))
		var want = normal(JSON.parse_string(FileAccess.get_file_as_string("res://tests/colony_fixtures/" + d["edit"])))
		check(got == want, "dev box: %s (%s)" % [d["name"], JSON.stringify(got)])


# --- the HUD's routing -----------------------------------------------------------------------

## Through the HUD as the WorldView feeds it: B arms, a press and release on an animal sends
## the hunt; the log fills from successive replies; Esc disarms.
func test_hud_routing() -> void:
	var s := FakeSession.new()
	s.replies["jobs_at"] = fixture("reply_jobs_at_animal.json")
	s.replies["summary"] = {"voxel_m": 0.125, "width": 512}
	var r: Dictionary = fixture("reply_colony.json")
	s.replies["colony"] = {"designations": [], "colonists": r["colonists"]}
	var v := FakeView.new()
	var hud = HudScene.instantiate()
	root.add_child(hud)
	await process_frame
	hud.setup(s, v)
	hud.set_active(true)
	hud.refresh()
	var key := InputEventKey.new()
	key.physical_keycode = KEY_B
	key.pressed = true
	check(hud.tool_key(key) and hud.brush.armed, "hud: B arms the brush")
	v.picker.now = pick([64, 9, 1], 4242)
	check(hud.tool_input(button(MOUSE_BUTTON_LEFT, true, Vector2(300, 300))), "hud: the armed press is the brush's")
	check(hud.tool_input(button(MOUSE_BUTTON_LEFT, false, Vector2(300, 300))), "hud: so is the release")
	check(s.edits.size() == 1 and s.edits[0]["colony"]["op"] == "paint" and s.edits[0]["colony"]["animals"] == [4242],
		"hud: the click hunts the animal (%s)" % str(s.edits))
	s.replies["colony"] = r
	hud.refresh()
	check(hud.entries.size() >= 4, "hud: the log has lines for the new orders (%d)" % hud.entries.size())
	# A log line for a colonist follows it; one for an order focuses its place.
	var by_colonist := -1
	var by_place := -1
	for i in hud.entries.size():
		var e: Dictionary = hud.entries[i]
		if e["key"] in ["taken", "interrupted", "refused"] and by_colonist < 0:
			by_colonist = i
		elif e.get("place") is Array and by_place < 0 and not (e["key"] in ["taken", "interrupted", "refused"]):
			by_place = i
	if by_colonist >= 0:
		hud._on_log_row(hud.entries[by_colonist])
		check(v.followed.size() == 1, "hud: a colonist's line follows it")
	if by_place >= 0:
		hud._on_log_row(hud.entries[by_place])
		var at: Array = hud.entries[by_place]["place"]
		check(v.focused.size() == 1 and v.focused[0].is_equal_approx(Vector3(at[0], at[1], at[2]) / 0.125),
			"hud: an order's line focuses its place, in voxels")
	# Unarmed, the left button is the view's again.
	check(hud.escape() and not hud.brush.armed, "hud: Esc disarms")
	check(not hud.tool_input(button(MOUSE_BUTTON_LEFT, true, Vector2(900, 900))), "hud: unarmed, a press on nothing is the view's")
	await check_clock_paused(hud)
	hud.queue_free()


## ORDERS-UI-LIVE-5: through the HUD: a fell stroke whose reply names three orders, then the
## colony read showing them, puts one "Marked 3" line in the log (capture 4: 5+ identical lines).
func test_hud_one_line_per_edit() -> void:
	var s := FakeSession.new()
	s.replies["jobs_at"] = {"jobs": ["fell"], "target": "stand", "species": "Vaulttree"}
	s.replies["summary"] = {"voxel_m": 0.125, "width": 512}
	s.replies["colony"] = {"designations": [], "colonists": []}
	s.edit_reply = {"ok": true, "id": 80, "count": 3, "error": null, "ids": [80, 81, 82]}
	var v := FakeView.new()
	var hud = HudScene.instantiate()
	root.add_child(hud)
	await process_frame
	hud.setup(s, v)
	hud.set_active(true)
	hud.refresh()
	var key := InputEventKey.new()
	key.physical_keycode = KEY_B
	key.pressed = true
	hud.tool_key(key)
	v.picker.now = {"cell": Vector3i(108, 38, 30), "animal": -1, "stand": 0, "face": 0, "kind": 2, "sky": false}
	hud.tool_input(button(MOUSE_BUTTON_LEFT, true, Vector2(300, 300)))
	hud.tool_input(button(MOUSE_BUTTON_LEFT, false, Vector2(300, 300)))
	check(s.edits.size() == 1 and s.edits[0]["colony"]["kind"] == "fell", "hud edit: the fell stroke is sent (%s)" % str(s.edits))
	var rows := []
	for id in [80, 81, 82]:
		rows.append({"id": id, "kind": "fell", "status": "open", "by": null, "cells": 1, "blocked": null, "priority": 3,
			"at": [float(id), 5.0, 6.0], "not_delivered": {"reason": "en_route", "eta_tick": 100, "eta_s": 2.0,
			"from": [0.0, 0.0, 0.0], "launched_tick": 60}, "interrupted": null, "refused": []})
	s.replies["colony"] = {"designations": rows, "colonists": []}
	var before: int = hud.entries.size()
	hud.refresh()
	var made: Array = hud.entries.slice(before).filter(func(e): return e["key"] == "made")
	check(made.size() == 1 and int(made[0]["count"]) == 3, "hud edit: one 'Marked 3' line for the edit (%s)" % str(hud.entries.slice(before)))
	hud.queue_free()


## TOP-BAR: Paused is the shell's top bar's (the clock frame the HUD once had; main.gd hides its
## own badge while the bar shows): it shows while the session is paused, and the bar touches
## neither the tools (the dev menu open or not) nor the rail, which the HUD lays out under it.
func check_clock_paused(hud) -> void:
	# The app's smallest canvas (window_fit.gd), not the headless window's: the HUD and the bar
	# side by side in it, as main.gd's UI holds them.
	var canvas := Control.new()
	canvas.size = Vector2(1920, 1080)
	root.add_child(canvas)
	hud.reparent(canvas)
	hud.set_anchors_preset(Control.PRESET_TOP_LEFT)
	hud.size = Vector2(1920, 1080)
	var bar = TopBarScene.instantiate()
	canvas.add_child(bar)
	bar.setup(hud.session)
	bar.visible = true
	hud.set_top_bar(bar)
	for dev_open in [false, true]:
		hud.dev_menu.visible = dev_open
		await process_frame
		await process_frame
		var paused: Control = bar.get_node("Margin/Lines/Row/Paused")
		var r: Rect2 = bar.get_global_rect()
		check(paused.is_visible_in_tree(), "clock: Paused shows while the session is paused")
		check(not r.intersects(hud.tools.get_global_rect()) and not r.intersects(hud.dev_menu.get_global_rect()),
			"clock: clear of the tools, dev menu %s (%s vs %s)" % [dev_open, r, hud.tools.get_global_rect()])
		check(not hud.rail.visible or not r.intersects(hud.rail.get_global_rect()),
			"clock: clear of the rail (%s vs %s)" % [r, hud.rail.get_global_rect()])
	hud.dev_menu.visible = false
	hud.set_top_bar(null)
	hud.reparent(root)
	canvas.queue_free()


# --- helpers ---------------------------------------------------------------------------------

func make_brush(p, s) -> Brush:
	var b := Brush.new()
	b.picker = p
	b.session = s
	b.arm()
	return b


func pick(cell, animal := -1) -> Dictionary:
	var c: Array = normal(cell)
	return {"cell": Vector3i(c[0], c[1], c[2]), "animal": animal, "face": 1, "sky": false}


func button(index: MouseButton, pressed: bool, at: Vector2) -> InputEventMouseButton:
	var e := InputEventMouseButton.new()
	e.button_index = index
	e.pressed = pressed
	e.position = at
	return e


func fixture(name: String) -> Variant:
	var text := FileAccess.get_file_as_string(dir + name)
	var v = JSON.parse_string(text)
	if v == null:
		check(false, "fixture %s parses" % (dir + name))
		return {}
	return normal(v)


## JSON numbers as Godot parses them (floats) with whole ones turned to ints, like the payloads.
func normal(v) -> Variant:
	if v is Dictionary:
		var out := {}
		for k in v:
			out[k] = normal(v[k])
		return out
	if v is Array:
		var out := []
		for x in v:
			out.append(normal(x))
		return out
	if v is float and is_equal_approx(v, roundf(v)) and absf(v) < 9.0e15:
		return int(v)
	return v


## The payload has the fixture's keys (optional ones aside) with the same types all the way
## down, and the same values.
func check_payload(got: Dictionary, want: Dictionary, label: String) -> void:
	check(shape(got) == shape(want), "%s: keys and types (%s vs %s)" % [label, shape(got), shape(want)])
	var g: Dictionary = got.get("colony", {}).duplicate(true)
	var w: Dictionary = want.get("colony", {}).duplicate(true)
	for k in OPTIONAL:
		g.erase(k)
		w.erase(k)
	check(g == w, "%s: values (%s vs %s)" % [label, JSON.stringify(g), JSON.stringify(w)])


func shape(v) -> Variant:
	if v is Dictionary:
		var out := {}
		for k in v:
			if not (k in OPTIONAL):
				out[k] = shape(v[k])
		return out
	if v is Array:
		return ["array", shape(v[0]) if not v.is_empty() else "any"]
	return type_string(typeof(v))


func _first_animal(op: Dictionary) -> int:
	var a: Array = op.get("animals", [])
	return int(a[0]) if not a.is_empty() else -1


func _keys(entries: Array) -> Array:
	return entries.map(func(e): return e["key"])


func check(ok: bool, what: String) -> void:
	if ok:
		print("  ok   " + what)
	else:
		failures += 1
		print("  FAIL " + what)
