extends SceneTree
## PICK-STAND-TESTS: independent headless test of requirement 5, the brush passing the pick's
## stand through: `jobs_at` on press gets the pick's `stand` and `face`; `paint` gets the
## stroke's stands; a stroke with no stand under it sends the frozen payload (no `stands`);
## one stroke's stands never leak into the next on the same brush; an animal pick adds no
## stand; and only the ticket API (query_send / edit_send) is used, never a blocking call.
##   scripts/hidden.sh godot --headless --path game --script res://tests/pick_stand_brush_indep_test.gd

const Brush := preload("res://ui/colony/colony_brush.gd")
## The frozen `paint` keys (ORDERS-BRUSH), plus the dev-only `instant` and optional `priority`.
const FROZEN := ["op", "kind", "at", "radius", "animals"]
const OPTIONAL := ["instant", "priority"]
const TREE := {"jobs": ["fell", "gather"], "target": "stand", "species": "Vaulttree"}

var failures := 0


class Picker:
	extends RefCounted
	var now := {}
	func free_pick() -> Dictionary:
		return now


## Answers on the first take; counts any blocking call (which would stall a frame).
class Session:
	extends RefCounted
	var queries: Array = []
	var edits: Array = []
	var blocking := 0
	var _next := 0
	var _answers := {}
	func query(_name: String, _args) -> Variant:
		blocking += 1
		return TREE
	func edit(_payload: Dictionary, _timeout = 0) -> Variant:
		blocking += 1
		return {"ok": true}
	func query_send(name: String, args) -> int:
		queries.append([name, args.duplicate(true)])
		return _ticket(TREE if name == "jobs_at" else {"error": "unknown"})
	func edit_send(payload: Dictionary) -> int:
		edits.append(payload.duplicate(true))
		return _ticket({"ok": true, "id": 9, "count": 1, "error": null, "ids": [9]})
	func take_reply(ticket: int) -> Dictionary:
		var a: Dictionary = _answers.get(ticket, {"state": "lost", "why": "unknown"})
		_answers.erase(ticket)
		return a
	func _ticket(r) -> int:
		_next += 1
		_answers[_next] = {"state": "ready", "reply": r}
		return _next
	func status() -> Dictionary:
		return {"tick": 1, "paused": true, "speed": 1.0}


func _initialize() -> void:
	test_stand_flows_into_one_stroke_and_not_the_next()
	if failures == 0:
		print("pick_stand_brush_indep_test: all passed")
	else:
		print("pick_stand_brush_indep_test: %d FAILED" % failures)
	quit(1 if failures > 0 else 0)


## Press on a crown (stand 77, face 4: a side of the crown cell), flick to fell, cross the crown
## again and an animal whose pick (wrongly) also carries a stand; release. Then, on the same
## brush, a stroke over plain ground whose pick has no `stand` key at all.
func test_stand_flows_into_one_stroke_and_not_the_next() -> void:
	var p := Picker.new()
	var s := Session.new()
	var b := Brush.new()
	b.picker = p
	b.session = s
	b.arm()
	var at := Vector2(400, 400)

	p.now = {"cell": Vector3i(30, 9, 12), "animal": -1, "stand": 77, "face": 4, "kind": 2, "sky": false}
	b.press(at)
	var asked: Array = s.queries[0] if s.queries.size() == 1 else ["", {}]
	check(asked[0] == "jobs_at" and int(asked[1].get("stand", -2)) == 77 and int(asked[1].get("face", -2)) == 4
		and asked[1].get("cell") == [30, 9, 12], "press: jobs_at carries the pick's cell, stand and face (%s)" % str(asked))
	check(b.state == Brush.State.RING, "press: the ring opens for the tree's two jobs")
	b.motion(at + Brush.ring_direction(TREE["jobs"].find("fell"), 2) * 90.0)
	check(b.state == Brush.State.PAINTING and b.kind == "fell", "flick: painting fell")
	p.now = {"cell": Vector3i(31, 10, 12), "animal": -1, "stand": 77, "face": 1, "kind": 2, "sky": false}
	b.sample()
	p.now = {"cell": Vector3i(33, 2, 12), "animal": 501, "stand": 55, "face": 1, "kind": 2, "sky": false}
	b.sample()
	var first: Dictionary = b.release(at + Vector2(100, 0)).get("colony", {})
	check(first.get("stands", []) == [77], "stroke 1: stands is the crown's stand once, none from the animal (%s)" % str(first))
	check(first.get("animals", []) == [501], "stroke 1: the animal is an animal (%s)" % str(first))

	# The second stroke: plain ground; the pick dictionary has no `stand` key (an older picker).
	p.now = {"cell": Vector3i(10, 1, 3), "animal": -1, "face": 1, "kind": 1, "sky": false}
	b.press(at)
	var asked2: Array = s.queries[1] if s.queries.size() == 2 else ["", {}]
	check(asked2[0] == "jobs_at" and int(asked2[1].get("stand", -2)) == -1,
		"press 2: no stand in the pick asks jobs_at with stand -1 (%s)" % str(asked2))
	b.motion(at + Brush.ring_direction(TREE["jobs"].find("gather"), 2) * 90.0)
	b.sample()
	var second: Dictionary = b.release(at + Vector2(100, 0)).get("colony", {})
	check(not second.is_empty() and not second.has("stands"), "stroke 2: no stand picked, no stands key (%s)" % str(second))
	var keys: Array = second.keys().filter(func(k): return not (k in OPTIONAL))
	keys.sort()
	var frozen := FROZEN.duplicate()
	frozen.sort()
	check(keys == frozen, "stroke 2: exactly the frozen paint keys (%s)" % str(second.keys()))
	check(s.edits.size() == 2, "two strokes, two paint edits sent (%d)" % s.edits.size())
	check(s.blocking == 0, "no blocking session call (%d)" % s.blocking)


func check(ok: bool, what: String) -> void:
	if ok:
		print("  ok   " + what)
	else:
		failures += 1
		print("  FAIL " + what)
