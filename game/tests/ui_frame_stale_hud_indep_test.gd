extends SceneTree
## APP-UI-FRAME-TESTS (independent): the colony HUD and the plan view still show what changed,
## by the next frame, now that they redo their work only on change. Headless, no renderer:
##   godot --headless --path game --script res://tests/ui_frame_stale_hud_indep_test.gd
##
## The HUD's view is the real WorldView over a stub renderer, so the camera key the HUD keys
## on is WorldView.shown_camera_key itself (its camera, its size and its picture's size). Every
## expected place comes from the stub's own projection, worked out here: an order's mark is
## centred on its order's point, a colonist's sits COLONIST_MARK_LIFT above its colonist, both
## in HUD pixels (screen pixels through the inverse of the UI scale).
##   - order marks follow the camera on every frame of a pan and of an orbit;
##   - they are right on the first frame after the HUD is shown again (the camera moved and a
##     new read landed while it was hidden), after a resize and after a UI scale change;
##   - colonist marks follow their colonists every frame with the camera still;
##   - the order card's words follow a new read of its order; its dots follow a new priority;
##   - a clicked dot shows the click, keeps it when the edit lands, snaps back when the edit is
##     refused or lost;
##   - the overlay draws every frame while the brush is armed or a drone flies, and draws once
##     more after either ends, without the ring or the drone;
##   - the plan view's overlay follows the brush radius, the pick, the tool, a beacon's new
##     radius in a read, the tab and a picked beacon.

const HudScene := preload("res://ui/colony/colony_hud.tscn")
const FIXTURES := "res://tests/colony_fixtures/"
const VOXEL_M := 0.125
## Mark centres are rounded to whole pixels (positions are rounded): 1 px covers that.
const PX_TOL := 1.01

var failures := 0


## The free camera's renderer, as WorldView reads it: a camera, picture pixels for a voxel
## point (a turn by yaw about the focus, 4 px a voxel at zoom 1), colonists' picture pixels
## and a pick. Every point asked for is logged (`asked`).
class StubRenderer:
	extends RefCounted
	var zoom := 1.0
	var yaw := 0.0
	var focus := Vector3(80, 40, 80)
	var animals := {}
	var asked: Array = []
	func free_camera() -> Dictionary:
		return {"drawn_zoom": zoom, "drawn_yaw": yaw, "drawn_pitch": 30.0, "drawn_focus": focus, "perspective": false}
	func raster_px(p: Vector3) -> Vector2:
		var d := p - focus
		var a := deg_to_rad(yaw)
		return Vector2(480.0 + (d.x * cos(a) - d.z * sin(a)) * 4.0 * zoom, 270.0 + (d.x * sin(a) + d.z * cos(a)) * 4.0 * zoom)
	func free_world_screen(p: Vector3) -> Vector2:
		asked.append(p)
		return raster_px(p)
	func free_animal_screen(id: int) -> Vector2:
		return animals.get(id, Vector2(-1, -1))
	func free_pick() -> Dictionary:
		return {"cell": Vector3i(80, 39, 80), "face": 1}


## Reads come back as new dictionaries each time (as the binding's do); edits answer as
## `edit_mode` says: ok, refused, lost, or pending until `release()`.
class FakeSession:
	extends RefCounted
	var replies := {}
	var edits: Array = []
	var edit_mode := "ok"
	var _next := 0
	var _answers := {}
	var _held: Array = []
	func query(name: String, _args) -> Variant:
		var r = replies.get(name, {"error": "unknown query %s" % name})
		return r.duplicate(true) if r is Dictionary else r
	func query_send(name: String, args) -> int:
		_next += 1
		_answers[_next] = {"state": "ready", "reply": query(name, args)}
		return _next
	func edit_send(p: Dictionary) -> int:
		edits.append(p)
		_next += 1
		match edit_mode:
			"ok":
				_answers[_next] = {"state": "ready", "reply": {"ok": true, "id": 1, "count": 1, "error": null, "ids": []}}
				# Applied, as the sim would: later reads carry the new priority.
				var op: Dictionary = p.get("colony", {})
				if op.get("op") == "priority" and replies.get("colony") is Dictionary:
					for d in replies["colony"]["designations"]:
						if int(d["id"]) == int(op["id"]):
							d["priority"] = int(op["dots"])
			"refused":
				_answers[_next] = {"state": "ready", "reply": {"ok": false, "id": null, "count": 0, "error": "no", "ids": []}}
			"lost":
				_answers[_next] = {"state": "lost", "why": "test"}
			_:
				_held.append(_next)
		return _next
	func take_reply(ticket: int) -> Dictionary:
		if ticket in _held:
			return {"state": "pending"}
		var a: Dictionary = _answers.get(ticket, {"state": "lost", "why": "unknown"})
		_answers.erase(ticket)
		return a
	func status() -> Dictionary:
		return {"tick": 1, "paused": false, "speed": 1.0}


## Brackets an overlay's own draw handler: counts its draws and keeps the voxel points the
## renderer was asked to project during the newest one.
class DrawLog:
	extends RefCounted
	var draws := 0
	var points: Array = []
	var all_points: Array = []
	var _log: Array
	var _from := 0
	func _init(log: Array) -> void:
		_log = log
	func start() -> void:
		_from = _log.size()
	func end() -> void:
		draws += 1
		points = _log.slice(_from)
		all_points.append_array(points)
	func reset() -> void:
		draws = 0
		points = []
		all_points = []
	func has(p: Vector3, in_all := false) -> bool:
		for q in (all_points if in_all else points):
			if q.is_equal_approx(p):
				return true
		return false


func bracket(overlay: Control, handler: Callable, log: Array) -> DrawLog:
	var d := DrawLog.new(log)
	overlay.draw.disconnect(handler)
	overlay.draw.connect(d.start)
	overlay.draw.connect(handler)
	overlay.draw.connect(d.end)
	return d


func _initialize() -> void:
	run()


func run() -> void:
	await test_order_marks()
	await test_card()
	await test_overlay()
	await test_plan_overlay()
	if failures == 0:
		print("ui_frame_stale_hud_indep_test: all passed")
	else:
		print("ui_frame_stale_hud_indep_test: %d FAILED" % failures)
	quit(1 if failures > 0 else 0)


func check(ok: bool, what: String) -> void:
	print(("  PASS " if ok else "  FAIL ") + what)
	if not ok:
		failures += 1


func frames(n: int) -> void:
	for i in n:
		await process_frame


func order(id: int, at: Array, extra := {}) -> Dictionary:
	var d := {"id": id, "kind": "dig", "status": "open", "at": at, "blocked": null, "by": null, "not_delivered": null,
		"interrupted": null, "refused": [], "priority": 3, "cells": 4}
	d.merge(extra, true)
	return d


func colony(designations: Array) -> Dictionary:
	var c: Dictionary = JSON.parse_string(FileAccess.get_file_as_string(FIXTURES + "reply_colony.json"))
	c["designations"] = designations
	# One colonist with a refusal: it has a mark.
	c["colonists"] = [{"id": 900, "job": "haul", "phase": "deliver", "blocked": null, "carry": null, "hunger": 0.5,
		"rest": 1.0, "fear": 0.0, "at": [10.0, 5.0, 10.0], "interrupted": null,
		"refused": [{"designation": designations[0]["id"], "by": 900, "why": "busy", "since": 1, "last": 2}]}]
	return c


## The HUD under a 1920x1080 frame (the shell's scaled UI), its view a WorldView over the stub.
func make_hud(designations: Array) -> Dictionary:
	var frame := Control.new()
	frame.size = Vector2(1920, 1080)
	root.add_child(frame)
	var r := StubRenderer.new()
	r.animals[900] = Vector2(400, 200)
	var view: WorldView = WorldView.new()
	view.renderer = r
	view.frame_free = true
	view.free_camera = true
	view.raster_size = Vector2i(960, 540)
	view.size = Vector2(1920, 1080)
	var s := FakeSession.new()
	s.replies["colony"] = colony(designations)
	s.replies["summary"] = {"voxel_m": VOXEL_M, "width": 512}
	s.replies["clock"] = {"day": 3, "hour": 9.5}
	var hud = HudScene.instantiate()
	frame.add_child(hud)
	await process_frame
	hud.setup(s, view)
	hud.set_active(true)
	hud.refresh()
	hud.settle()
	await frames(3)
	return {"hud": hud, "frame": frame, "view": view, "r": r, "s": s}


func drop(m: Dictionary) -> void:
	m["frame"].queue_free()
	await process_frame
	m["view"].free()


## Where an order's mark belongs, in HUD pixels: its point through the stub and the view.
func order_px(m: Dictionary, at: Array) -> Vector2:
	var view: WorldView = m["view"]
	var raster: Vector2 = m["r"].raster_px(Vector3(at[0], at[1], at[2]) / VOXEL_M)
	var screen := raster * view.size / Vector2(view.raster_size)
	return screen / m["frame"].scale


func colonist_px(m: Dictionary, id: int) -> Vector2:
	var view: WorldView = m["view"]
	var screen: Vector2 = m["r"].animals[id] * view.size / Vector2(view.raster_size)
	return screen / m["frame"].scale - Vector2(0, m["hud"].COLONIST_MARK_LIFT)


func mark(m: Dictionary, key: String) -> Label:
	return m["hud"].marks.get_node_or_null("Mark_" + key)


func centre(l: Label) -> Vector2:
	return l.position + l.size * 0.5


## Every order mark listed is shown and centred where its order is now.
func marks_right(m: Dictionary, orders: Array) -> Array:
	var worst := 0.0
	var wrong := []
	for d in orders:
		var l := mark(m, "d%d" % d["id"])
		if l == null or not l.visible:
			wrong.append("d%d missing" % d["id"])
			continue
		var e := centre(l).distance_to(order_px(m, d["at"]))
		worst = maxf(worst, e)
		if e > PX_TOL:
			wrong.append("d%d at %s, belongs at %s" % [d["id"], centre(l), order_px(m, d["at"])])
	return [wrong.is_empty(), "worst %.2f px %s" % [worst, wrong]]


func test_order_marks() -> void:
	var a := order(101, [10.0, 5.0, 10.0])
	var b := order(102, [12.0, 5.0, 11.0], {"kind": "fell", "priority": 2})
	var m := await make_hud([a, b])
	var r: StubRenderer = m["r"]
	var got := marks_right(m, [a, b])
	check(got[0], "marks: placed at their orders to start with (%s)" % got[1])
	# A pan: the focus moves a little every frame.
	var pan_ok := true
	var pan_note := ""
	for i in 5:
		r.focus += Vector3(1.5, 0, 0.5)
		await process_frame
		got = marks_right(m, [a, b])
		if not got[0]:
			pan_ok = false
			pan_note = "frame %d: %s" % [i, got[1]]
	check(pan_ok, "marks: follow a pan on every frame %s" % pan_note)
	# An orbit: the yaw turns every frame.
	var orbit_ok := true
	var orbit_note := ""
	for i in 5:
		r.yaw += 12.0
		await process_frame
		got = marks_right(m, [a, b])
		if not got[0]:
			orbit_ok = false
			orbit_note = "frame %d: %s" % [i, got[1]]
	check(orbit_ok, "marks: follow an orbit on every frame %s" % orbit_note)
	# A zoom, then rest: still right after the camera stops.
	r.zoom = 1.5
	await frames(3)
	got = marks_right(m, [a, b])
	check(got[0], "marks: right after a zoom and three still frames (%s)" % got[1])

	# Hidden behind a page: the camera moves and a read with a new order lands meanwhile.
	m["frame"].visible = false
	await process_frame
	r.focus += Vector3(-6, 0, 4)
	var c := order(103, [9.0, 5.0, 9.5], {"kind": "hunt"})
	m["s"].replies["colony"] = colony([a, b, c])
	m["hud"].refresh()
	await frames(2)
	m["frame"].visible = true
	await process_frame
	got = marks_right(m, [a, b, c])
	check(got[0], "marks: right on the first frame shown again, camera moved and a new order read while hidden (%s)" % got[1])

	# The window resized: the view (and so its picture's scale on screen) changes size.
	m["view"].size = Vector2(1600, 900)
	m["frame"].size = Vector2(1600, 900)
	await process_frame
	got = marks_right(m, [a, b, c])
	check(got[0], "marks: right the frame after a resize (%s)" % got[1])

	# The UI scale changes (WindowFit: the scaled canvas under which the HUD sits).
	m["frame"].scale = Vector2(0.8, 0.8)
	m["frame"].size = Vector2(1600, 900) / 0.8
	await process_frame
	got = marks_right(m, [a, b, c])
	check(got[0], "marks: right the frame after the UI scale changes to 0.8 (%s)" % got[1])

	# Colonist marks: the colonist walks with the camera still; its mark keeps up each frame.
	var walk_ok := true
	var walk_note := ""
	for i in 4:
		r.animals[900] += Vector2(7, 3)
		await process_frame
		var l := mark(m, "c900")
		var e := centre(l).distance_to(colonist_px(m, 900)) if l != null else INF
		if e > PX_TOL:
			walk_ok = false
			walk_note = "frame %d: %s vs %s" % [i, centre(l) if l else Vector2.INF, colonist_px(m, 900)]
	check(walk_ok, "colonist mark: follows its colonist every frame, camera still %s" % walk_note)
	await drop(m)


func test_card() -> void:
	var a := order(101, [10.0, 5.0, 10.0], {"blocked": "flooded", "priority": 3})
	var b := order(102, [12.0, 5.0, 11.0], {"kind": "fell", "priority": 2})
	var m := await make_hud([a, b])
	var hud = m["hud"]
	var s: FakeSession = m["s"]
	hud.pinned = 101
	await process_frame
	check(hud.card.visible and hud.card_state.text.contains("under water"),
		"card: pinned on a flooded order it says so (%s)" % hud.card_state.text)
	check(hud.card_dots.index == 2, "card: three dots lit for priority 3 (index %d)" % hud.card_dots.index)
	# A new read: the order is no longer blocked, and its priority is now 5.
	var a2 := a.duplicate(true)
	a2["blocked"] = null
	a2["priority"] = 5
	s.replies["colony"] = colony([a2, b])
	hud.refresh()
	await process_frame
	var words: String = hud.card_state.text
	check(words.contains("open") and not words.contains("under water"),
		"card: its words follow the new read of its order (%s)" % words)
	check(hud.card_dots.index == 4, "card: its dots follow the new priority 5 (index %d)" % hud.card_dots.index)
	# Another order pinned: the card's words are that order's.
	hud.pinned = 102
	await process_frame
	check(hud.card_title.text != "" and hud.card_dots.index == 1 and not hud.card_state.text.contains("under water"),
		"card: another order pinned shows its own dots (index %d)" % hud.card_dots.index)
	hud.pinned = 101
	await process_frame

	# A click on the second dot (priority 2) whose edit lands: the click shows and stays.
	s.edit_mode = "ok"
	hud.card_dots.choose(1)
	var sent: Dictionary = s.edits.back() if not s.edits.is_empty() else {}
	check(sent.get("colony", {}) == {"op": "priority", "id": 101, "dots": 2}, "dot click: the priority edit is sent (%s)" % sent)
	check(hud.card_dots.index == 1, "dot click: shows at once (index %d)" % hud.card_dots.index)
	await frames(3)
	check(hud.card_dots.index == 1, "dot click: a landed edit keeps the click (index %d after 3 frames)" % hud.card_dots.index)
	# Refused: the card goes back to the order's priority (2, from the landed edit).
	s.edit_mode = "refused"
	hud.card_dots.choose(3)
	await process_frame
	check(hud.card_dots.index == 1, "dot click: a refused edit snaps back to the order's priority (index %d)" % hud.card_dots.index)
	s.edit_mode = "lost"
	hud.card_dots.choose(4)
	await process_frame
	check(hud.card_dots.index == 1, "dot click: a lost edit snaps back too (index %d)" % hud.card_dots.index)
	# Still pending: the order's priority is what the sim holds until the edit lands.
	s.edit_mode = "pending"
	hud._since = -1000.0  # no colony read on its timer in these frames: the dots alone
	hud.card_dots.choose(0)
	await frames(2)
	check(hud.card_dots.index == 1, "dot click: while the edit is pending the order's priority shows (index %d)" % hud.card_dots.index)
	await drop(m)


func test_overlay() -> void:
	var a := order(101, [10.0, 5.0, 10.0])
	var b := order(102, [12.0, 5.0, 11.0], {"kind": "gather"})
	var m := await make_hud([a, b])
	var hud = m["hud"]
	var r: StubRenderer = m["r"]
	var log := bracket(hud.overlay, hud._draw_overlay, r.asked)
	# The cursor ring is drawn round the picked cell's top centre.
	var ring_at := Vector3(80.5, 40.0, 80.5)
	hud.pointer = Vector2(700, 700)
	await frames(2)
	log.reset()
	var b_key := InputEventKey.new()
	b_key.physical_keycode = KEY_B
	b_key.pressed = true
	check(hud.tool_key(b_key) and hud.brush.armed, "brush: B arms it")
	await frames(4)
	check(log.draws >= 4 and log.has(ring_at), "brush armed: the overlay draws every frame, the ring with it (%d draws in 4 frames)" % log.draws)
	check(hud.tool_key(b_key) and not hud.brush.armed, "brush: B again disarms it")
	log.reset()
	await frames(2)
	check(log.draws >= 1 and not log.has(ring_at), "brush disarmed: the overlay draws again without the ring (%d draws)" % log.draws)

	# A drone sets off: the overlay draws every frame while it flies.
	var from := [11.0, 5.0, 10.0]
	var from_v := Vector3(from[0], from[1], from[2]) / VOXEL_M
	var flying := b.duplicate(true)
	flying["not_delivered"] = {"reason": "en_route", "eta_tick": 200, "eta_s": 6.0, "from": from, "launched_tick": 0}
	m["s"].replies["colony"] = colony([a, flying])
	hud.refresh()
	await process_frame
	log.reset()
	await frames(4)
	check(log.draws >= 4 and log.has(from_v), "drone flying: the overlay draws every frame, its path with it (%d draws in 4 frames)" % log.draws)
	# It lands: a new read without it. One more drawing clears it.
	m["s"].replies["colony"] = colony([a, b])
	hud.refresh()
	log.reset()
	await frames(2)
	check(log.draws >= 1 and not log.has(from_v), "drone landed: the overlay draws again without it (%d draws)" % log.draws)
	await drop(m)


# --- plan view ------------------------------------------------------------------------------

## Plan view's view: a fixed camera (its key never changes unless the test says), every voxel
## point projected 10 px a voxel from (400, 400), logged.
class PlanFakeView:
	extends RefCounted
	var now := {}
	var key := [1.0, 0.0, 30.0, Vector3(20, 3, 20)]
	var asked: Array = []
	func free_pick() -> Dictionary:
		return now
	func world_screen(p: Vector3) -> Vector2:
		asked.append(p)
		return Vector2(400.0 + p.x * 10.0, 400.0 + p.z * 10.0)
	func animal_screen(_id: int) -> Vector2:
		return Vector2(-1, -1)
	func shown_camera_key() -> Variant:
		return key.duplicate()
	func set_focus(_p: Vector3) -> void:
		pass
	func follow(_id: int) -> void:
		pass
	func set_plan_mode(_on: bool) -> void:
		pass
	func set_plan_treatment(_t: String) -> String:
		return ""
	func set_plan_highlight(_cells: Array) -> void:
		pass


func beacon(radius: float) -> Dictionary:
	return {"id": 80, "kind": "fell", "at": [2.5, 0.5, 3.75], "cell": [20, 3, 30], "radius": radius, "crew": 2,
		"until": "never", "priority": 3, "state": "working", "why": null, "not_delivered": null, "done": 0,
		"withdrawn": 0, "open": [], "taken": [], "placed_tick": 1, "arrived_tick": 2, "finished_tick": null}


func motion(hud, at: Vector2) -> void:
	var e := InputEventMouseMotion.new()
	e.position = at
	hud.tool_input(e)


func ring_point(cell: Array, radius: float) -> Vector3:
	# The ring's first point (angle 0) is the centre moved by the radius along x.
	return Vector3(cell[0] + 0.5, cell[1] + 1.0, cell[2] + 0.5) + Vector3(radius, 0, 0)


func test_plan_overlay() -> void:
	var s := FakeSession.new()
	var view := PlanFakeView.new()
	s.replies["summary"] = {"voxel_m": VOXEL_M, "width": 64, "depth": 64}
	s.replies["clock"] = {"day": 1, "hour": 6.0}
	s.replies["colony"] = {"orders": {"levels": 5, "normal": 3}, "colonists": [], "designations": [], "beacons": [beacon(16.0)]}
	s.replies["buildings"] = {"buildings": []}
	s.replies["plan"] = {"pieces": [], "chunks": []}
	var hud = HudScene.instantiate()
	root.add_child(hud)
	await process_frame
	hud.setup(s, view)
	hud.set_active(true)
	hud.refresh()
	hud.set_plan_open(true, "beacons")
	var plan = hud.plan
	var log := bracket(plan.get_node("Overlay"), plan._draw_overlay, view.asked)
	var one := InputEventKey.new()
	one.physical_keycode = KEY_1
	one.pressed = true
	hud.tool_key(one)
	check(plan.tool == "fell", "plan: 1 arms a fell beacon (%s)" % plan.tool)
	var cell_a := [10, 5, 12]
	view.now = {"cell": Vector3i(10, 5, 12), "face": 1}
	motion(hud, Vector2(300, 300))
	await frames(3)
	var r0 := float(plan.radius_stops[plan.radius_index])
	check(log.has(ring_point(cell_a, r0)), "plan: the beacon being placed is ringed at its radius %s" % r0)
	check(log.has(ring_point([20, 3, 30], 16.0)), "plan: the colony's beacon is ringed at its radius 16")

	# The radius slider: the next frame's ring has the new radius, not the old.
	var k: int = 0 if plan.radius_index != 0 else 1
	var r1 := float(plan.radius_stops[k])
	log.reset()
	plan.get_node("Detail/Margin/List/Radius/Slider").choose(k)
	await process_frame
	check(log.draws >= 1 and log.has(ring_point(cell_a, r1)) and not log.has(ring_point(cell_a, r0)),
		"plan: a new radius (%s -> %s) is drawn the next frame (%d draws)" % [r0, r1, log.draws])

	# The pick moves under the pointer: the ring moves with it.
	# (Not 4 cells along x: the marker over the new cell would sit on the old ring's point.)
	var cell_b := [17, 5, 15]
	view.now = {"cell": Vector3i(17, 5, 15), "face": 1}
	log.reset()
	motion(hud, Vector2(340, 300))
	await process_frame
	check(log.draws >= 1 and log.has(ring_point(cell_b, r1)) and not log.has(ring_point(cell_a, r1)),
		"plan: a new pick is ringed the next frame and the old one is gone (%d draws)" % log.draws)

	# The tool let go: the ring of the beacon being placed goes.
	log.reset()
	plan.arm("")
	await process_frame
	check(log.draws >= 1 and not log.has(ring_point(cell_b, r1)) and log.has(ring_point([20, 3, 30], 16.0)),
		"plan: the tool let go, its ring is gone the next frame and the colony's beacon stays (%d draws)" % log.draws)

	# A read gives the colony's beacon a new radius.
	s.replies["colony"]["beacons"] = [beacon(8.0)]
	log.reset()
	hud.refresh()
	await process_frame
	check(log.draws >= 1 and log.has(ring_point([20, 3, 30], 8.0)) and not log.has(ring_point([20, 3, 30], 16.0)),
		"plan: a beacon's new radius in a read is drawn the next frame (%d draws)" % log.draws)

	# Another tab: beacons are not drawn; a picked beacon is again.
	log.reset()
	plan.set_tab("build")
	await process_frame
	check(log.draws >= 1 and not log.has(ring_point([20, 3, 30], 8.0)),
		"plan: on Build the beacons' rings are gone the next frame (%d draws)" % log.draws)
	log.reset()
	plan.pick_beacon(80)
	await process_frame
	check(log.draws >= 1 and log.has(ring_point([20, 3, 30], 8.0)),
		"plan: a picked beacon is ringed the next frame (%d draws)" % log.draws)
	hud.queue_free()
	await process_frame
