extends SceneTree
## PLAN-VIEW pictures: the plan view (round 5 option C) in its three states over a real plan
## picture (the render core's minimal treatment, from crates/cubarium/examples/plan_capture.rs on
## the RTX 5090), with a sample colony placed where that picture shows its shelter and dig. A
## fake session and a flat fake view. Never a window on the screen:
##   LIBGL_ALWAYS_SOFTWARE=1 scripts/hidden.sh godot --path game --resolution 1920x1080 \
##       --script res://tests/plan_view_shots.gd -- --backdrop PLAN.png --out DIR
## Writes DIR/plan-build.png, plan-beacon.png, plan-orders.png and plan-dev.png; `python3
## game/tests/plan_view_sheet.py` puts each beside the mockup's.

const HudScene := preload("res://ui/colony/colony_hud.tscn")
const VOXEL_M := 0.125
## The fake projection: a voxel's x and z to screen px (the ring reads as the mockup's ellipse).
const K := Vector2(17.5, 9.6)

var backdrop := ""
var out := ""
var hud
var session
var view


class FakeSession:
	extends RefCounted
	var replies := {}
	var _next := 0
	var _answers := {}
	func query(name: String, _args) -> Variant:
		return replies.get(name, {"error": "unknown"})
	func query_send(name: String, args) -> int:
		return _ticket(query(name, args))
	func edit_send(_p: Dictionary) -> int:
		return _ticket({"ok": true, "id": 99, "count": 1, "error": null, "ids": []})
	func take_reply(ticket: int) -> Dictionary:
		var a: Dictionary = _answers.get(ticket, {"state": "lost", "why": "unknown"})
		_answers.erase(ticket)
		return a
	func _ticket(r) -> int:
		_next += 1
		_answers[_next] = {"state": "ready", "reply": r}
		return _next
	func status() -> Dictionary:
		return {"tick": 72020, "paused": true, "speed": 2.0}


class FakeView:
	extends RefCounted
	var now := {}
	var highlight: Array = []
	var plan_mode := false
	var shading := 0.5
	func plan_solid_shading() -> float:
		return shading
	func set_plan_solid_shading(share: float) -> void:
		shading = share
	func free_pick() -> Dictionary:
		return now
	func world_screen(p: Vector3) -> Vector2:
		return Vector2(p.x * K.x, p.z * K.y)
	func animal_screen(_id: int) -> Vector2:
		return Vector2(-1, -1)
	func set_focus(_p: Vector3) -> void:
		pass
	func follow(_id: int) -> void:
		pass
	func set_plan_mode(on: bool) -> void:
		plan_mode = on
	func set_plan_treatment(_t: String) -> String:
		return ""
	func set_plan_highlight(cells: Array) -> void:
		highlight = cells


func _initialize() -> void:
	var args := OS.get_cmdline_user_args()
	for i in args.size() - 1:
		match args[i]:
			"--backdrop": backdrop = args[i + 1]
			"--out": out = args[i + 1]
	if out == "":
		out = OS.get_user_data_dir().path_join("plan_view")
	DirAccess.make_dir_recursive_absolute(out)
	run()


## Voxel cell [x, y, z] at screen point `px`.
static func cell(px: Vector2, y := 10) -> Array:
	return [int(px.x / K.x), y, int(px.y / K.y)]


static func metres(px: Vector2) -> Array:
	return [px.x / K.x * VOXEL_M, 1.0, px.y / K.y * VOXEL_M]


func run() -> void:
	var back := TextureRect.new()
	back.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	back.stretch_mode = TextureRect.STRETCH_KEEP_ASPECT_COVERED
	back.expand_mode = TextureRect.EXPAND_IGNORE_SIZE
	var img := Image.load_from_file(backdrop) if backdrop != "" else null
	if img != null:
		back.texture = ImageTexture.create_from_image(img)
	root.add_child(back)

	session = FakeSession.new()
	view = FakeView.new()
	session.replies["summary"] = {"voxel_m": VOXEL_M, "width": 512, "depth": 512}
	session.replies["clock"] = {"day": 3, "hour": 6.4}
	session.replies["colony"] = _colony()
	session.replies["buildings"] = {"buildings": [{"id": 40, "kind": "shelter", "origin": cell(Vector2(900, 330)),
		"at": metres(Vector2(760, 300)), "cells": 560, "built": 160, "orders": [41, 42]}]}
	var dig_cells := []
	for i in 18:
		dig_cells.append({"cell": cell(Vector2(760 + (i % 6) * 40, 900 + int(i / 6) * 30), 6), "target": "air", "priority": 4, "piece": 60, "state": "dig"})
	session.replies["plan"] = {"pieces": [], "chunks": [{"chunk": 0, "cells": dig_cells}]}
	var preview := []
	for i in 560:
		preview.append([100 + i % 10, 10 + int(i / 100), 60 + int(i / 10) % 10])
	session.replies["blueprint_preview"] = {"cells": preview, "error": null}
	session.replies["order_cells"] = {"id": 40, "cells": [[1, 2, 3]]}
	hud = HudScene.instantiate()
	root.add_child(hud)
	await _frames(2)
	hud.setup(session, view)
	hud.set_active(true)
	hud.refresh()
	_log_lines()
	hud.settle()

	# Building: the shelter armed in timber, its preview's cells counted, a latrine refused.
	hud.set_plan_open(true, "build")
	view.now = {"cell": Vector3i(80, 10, 70), "face": 1}
	hud.plan.arm("shelter")
	await _frames(4)
	hud.plan.pointer = Vector2(1080, 470)
	hud.plan._refused({"error": "a blueprint needs solid ground under it"}, "Latrine")
	await _shot("plan-build")

	hud.plan._refusal_left = 0.0
	hud.plan.get_node("Refusal").visible = false
	# Placing a beacon: fell armed at the pointer, the gather beacon working.
	hud.set_plan_open(true, "beacons")
	view.now = {"cell": Vector3i(int(1250 / K.x), 10, int(700 / K.y)), "face": 1}
	hud.plan.arm("fell")
	hud.plan.pointer = Vector2(1250, 700)
	hud.plan._preview()
	await _shot("plan-beacon")

	# The orders overview: every open order and plan, the shelter picked.
	hud.plan.arm("")
	hud.set_plan_open(true, "orders")
	await _frames(4)
	for e in hud.plan.orders():
		if e["what"] == "blueprint":
			hud.plan.pick_order(e)
	await _shot("plan-orders")
	# The dev menu inside the plan view: only its plan shading row.
	hud._toggle_dev_menu()
	await _shot("plan-dev")
	print("plan_view_shots: wrote %s" % out)
	quit(0)


## A sample colony as the sim's colony reply: the shelter's Build orders, a refused hunt, a
## dig plan piece, a gather beacon working and a fell order whose drone is still out.
func _colony() -> Dictionary:
	var rows := []
	for id in [418, 419, 420, 421, 422]:
		rows.append({"id": id, "job": "idle", "phase": "", "blocked": null, "carry": null, "hunger": 0.5,
			"rest": 0.8, "fear": 0.0, "at": [0.0, 0.0, 0.0], "interrupted": null, "refused": []})
	var build := func(id: int, status: String) -> Dictionary:
		return {"id": id, "at": metres(Vector2(900, 330)), "kind": "build", "status": status, "by": null, "cells": 560,
			"blocked": null, "priority": 5, "not_delivered": null, "interrupted": null, "refused": []}
	return {"orders": {"levels": 5, "normal": 3}, "colonists": rows, "designations": [
		build.call(41, "open"), build.call(42, "open"),
		{"id": 54, "at": metres(Vector2(1640, 900)), "kind": "hunt", "status": "open", "by": null, "cells": 1,
			"blocked": null, "priority": 3, "not_delivered": null, "interrupted": null,
			"refused": [{"designation": 54, "by": 421, "why": "danger", "since": 71900, "last": 72010}]},
		{"id": 70, "at": metres(Vector2(560, 690)), "kind": "gather", "status": "claimed", "by": 422, "cells": 1,
			"blocked": null, "priority": 3, "not_delivered": null, "interrupted": null, "refused": [], "beacon": 80},
		{"id": 66, "at": metres(Vector2(1500, 330)), "kind": "fell", "status": "open", "by": null, "cells": 1,
			"blocked": null, "priority": 2, "not_delivered": {"reason": "en_route", "eta_tick": 72400, "eta_s": 19.0,
			"from": metres(Vector2(300, 1000)), "launched_tick": 72000}, "interrupted": null, "refused": []},
	], "beacons": [{"id": 80, "kind": "gather", "at": metres(Vector2(420, 640)), "cell": cell(Vector2(420, 640)),
		"radius": 8.0, "crew": 3, "until": null, "priority": 3, "state": "working", "why": null, "not_delivered": null,
		"done": 14, "withdrawn": 0, "open": [71], "taken": [70, 72], "placed_tick": 60000, "arrived_tick": 60400,
		"finished_tick": null}],
		"plan": [{"id": 60, "tile": [0, 0], "chunk": 0, "cells": 18, "dig": 18, "fill": 0, "working": 0, "done": 0,
			"blocked": {}, "orders": [61], "building": null,
			# The piece's tag aggregates, as the session's plan rows carry them.
			"centre": cell(Vector2(715, 860), 6), "material": null, "priority": 4}]}


func _log_lines() -> void:
	for l in [["06:18", {"key": "interrupted", "kind": "gather", "colonist": 422, "reason": "fled"}],
			["06:21", {"key": "impossible", "kind": "dig", "reason": "flooded"}],
			["06:24", {"key": "refused", "kind": "hunt", "colonist": 421, "reason": "danger"}]]:
		var e: Dictionary = {"reason": "", "kind": "", "designation": -1, "colonist": -1, "count": 0,
			"place": null, "eta_s": 0.0}
		e.merge(l[1], true)
		hud._clock_text = l[0]
		hud._add_entry(e)
	hud._clock_text = "06:24"


func _frames(n: int) -> void:
	for i in n:
		await process_frame


func _shot(name: String) -> void:
	await _frames(8)
	await RenderingServer.frame_post_draw
	var img := root.get_texture().get_image()
	var path := out.path_join(name + ".png")
	img.save_png(path)
	print("plan_view_shots: %s" % path)
