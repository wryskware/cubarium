extends SceneTree
## HUD-RAIL pictures: the colony HUD (round 5 option F) at rest and busy over round 5's own
## backdrop, with the mockup's sample colony (18 colonists, its log lines, its marks' places),
## for side-by-side sheets with the mockup. A fake session and a flat fake view (screen px =
## voxels). Never a window on the screen:
##   LIBGL_ALWAYS_SOFTWARE=1 scripts/hidden.sh godot --path game --resolution 1920x1080 \
##       --script res://tests/colony_hud_rail_shots.gd -- --backdrop design/ui/round5/assets/world-locked.jpg --out DIR
## Writes DIR/hud-rest.png and DIR/hud-busy.png; `python3 game/tests/colony_hud_rail_sheet.py`
## puts each beside the mockup's.

const HudScene := preload("res://ui/colony/colony_hud.tscn")
const InspectScene := preload("res://ui/inspect_panel.tscn")
const NoticesScene := preload("res://ui/notices.tscn")
const VOXEL_M := 0.125
## The mockup's sample colonists (index.html `C18`): id, job, phase, hunger, rest, fear (of 6)
## and mark (x refused, ! stuck, || interrupted).
const C18 := [[418, "fell", "travel", 4, 5, 1, ""], [419, "haul", "deliver", 3, 2, 0, ""],
	[420, "hunt", "travel", 2, 3, 2, ""], [421, "sleep", "sleeping", 5, 1, 0, "x"],
	[422, "gather", "walk_to", 4, 4, 3, "||"], [423, "dig", "waiting", 3, 5, 0, "!"],
	[424, "build", "working", 2, 4, 0, ""], [425, "haul", "walk_to", 3, 3, 0, ""],
	[426, "eat", "eating", 5, 4, 0, ""], [427, "gather", "working", 5, 3, 1, "x"],
	[428, "butcher", "working", 3, 4, 0, ""], [429, "idle", "", 2, 5, 0, ""],
	[430, "fell", "working", 3, 3, 1, ""], [431, "relieve", "walk_to", 2, 4, 0, ""],
	[432, "dig", "", 4, 2, 0, ""], [433, "sleep", "sleeping", 3, 1, 0, ""],
	[434, "hunt", "muster", 2, 4, 2, ""], [435, "haul", "deliver", 4, 3, 0, ""]]
## Where the mockup draws its marks (their centres): colonist 421's refusal, a pending order
## and one whose drone is still flying.
const COLONIST_PX := {421: Vector2(110, 658 + 26)}
const ORDER_PX := {54: Vector2(1198, 658), 48: Vector2(488, 268)}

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
		return _ticket({"ok": true, "id": 99, "count": 1, "error": null, "ids": [99]})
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
	func free_pick() -> Dictionary:
		return now
	func world_screen(p: Vector3) -> Vector2:
		return Vector2(p.x, p.z)
	func animal_screen(id: int) -> Vector2:
		return COLONIST_PX.get(id, Vector2(-1, -1))
	func set_focus(_p: Vector3) -> void:
		pass
	func follow(_id: int) -> void:
		pass
	func free_focus() -> Variant:
		return Vector3(160, 40, 100)


func _initialize() -> void:
	var args := OS.get_cmdline_user_args()
	for i in args.size() - 1:
		match args[i]:
			"--backdrop": backdrop = args[i + 1]
			"--out": out = args[i + 1]
	if out == "":
		out = OS.get_user_data_dir().path_join("colony_hud_rail")
	DirAccess.make_dir_recursive_absolute(out)
	run()


func run() -> void:
	var back := TextureRect.new()
	back.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	back.stretch_mode = TextureRect.STRETCH_KEEP_ASPECT_COVERED
	back.expand_mode = TextureRect.EXPAND_IGNORE_SIZE
	back.texture_filter = CanvasItem.TEXTURE_FILTER_NEAREST
	var img := Image.load_from_file(backdrop) if backdrop != "" else null
	if img != null:
		back.texture = ImageTexture.create_from_image(img)
	root.add_child(back)

	session = FakeSession.new()
	view = FakeView.new()
	session.replies["summary"] = {"voxel_m": VOXEL_M, "width": 512}
	session.replies["clock"] = {"day": 3, "hour": 6.4}
	session.replies["colony"] = _colony()
	hud = HudScene.instantiate()
	root.add_child(hud)
	await _frames(2)
	hud.setup(session, view)
	hud.set_active(true)
	hud.refresh()
	_log_lines()
	hud.pointer = Vector2(-1, -1)
	hud.settle()
	await _shot("hud-rest")

	# Busy: the brush armed, the Lanternjaw's panel, the hunt order's card pinned, 421's hover
	# line, a notice, the log open and colonist 421 picked.
	hud._toggle_brush()
	var inspect = InspectScene.instantiate()
	root.add_child(inspect)
	inspect.set_framed(true)
	# As main.gd places it in colony mode.
	inspect.anchor_left = 0.0
	inspect.anchor_right = 0.0
	inspect.anchor_top = 0.0
	inspect.anchor_bottom = 0.0
	inspect.offset_left = 24
	inspect.offset_right = 24 + 440
	inspect.offset_top = hud.inspect_top()
	inspect.offset_bottom = 1080 - 110
	hud.avoid(inspect)
	var notices = NoticesScene.instantiate()
	root.add_child(notices)
	notices.get_node("Warning").queue_free()
	notices.offset_left = 24
	notices.offset_top = -24
	notices.offset_bottom = -24
	hud.pinned = 54
	hud.pointer = COLONIST_PX[421] - Vector2(0, 26)
	hud.set_log_open(true)
	hud.pick_colonist(421)
	hud.settle()
	await _shot("hud-busy")
	print("colony_hud_rail_shots: wrote %s" % out)
	quit(0)


## The mockup's colony as the sim's colony reply.
func _colony() -> Dictionary:
	var rows := []
	for c in C18:
		var r := {"id": c[0], "job": c[1], "phase": c[2], "blocked": null, "carry": null,
			"hunger": c[3] / 6.0, "rest": c[4] / 6.0, "fear": c[5] / 6.0, "at": [0.0, 0.0, 0.0],
			"interrupted": null, "refused": [], "relieve": 0.5, "relieved": null}
		match c[6]:
			"x":
				r["refused"] = [{"designation": 54, "by": c[0], "why": "danger" if c[0] == 421 else "hunger", "since": 71900, "last": 72010}]
			"||":
				r["interrupted"] = {"designation": 52, "by": c[0], "cause": "fled", "since": 71990}
			"!":
				r["blocked"] = "flooded"
		rows.append(r)
	return {"orders": {"levels": 5, "normal": 3}, "colonists": rows, "designations": [
		_order(54, "hunt", ORDER_PX[54], null),
		_order(48, "dig", ORDER_PX[48], {"reason": "en_route", "eta_tick": 72400, "eta_s": 19.0,
			"from": _metres(Vector2(900, 900)), "launched_tick": 72000}),
	]}


func _order(id: int, kind: String, px: Vector2, nd) -> Dictionary:
	return {"id": id, "at": _metres(px), "kind": kind, "status": "open", "by": null, "cells": 1,
		"blocked": null, "priority": 3, "not_delivered": nd, "interrupted": null, "refused": []}


func _metres(px: Vector2) -> Array:
	return [px.x * VOXEL_M, 4.0, px.y * VOXEL_M]


## The mockup's six log lines, each at its game time, through the words table.
func _log_lines() -> void:
	for l in [["06:10", {"key": "made", "kind": "fell", "count": 6}],
			["06:12", {"key": "taken", "kind": "fell", "colonist": 418}],
			["06:15", {"key": "delivered", "kind": "gather"}],
			["06:18", {"key": "interrupted", "kind": "gather", "colonist": 422, "reason": "fled"}],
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
	await _frames(6)
	await RenderingServer.frame_post_draw
	var img := root.get_texture().get_image()
	var path := out.path_join(name + ".png")
	img.save_png(path)
	print("colony_hud_rail_shots: %s" % path)
