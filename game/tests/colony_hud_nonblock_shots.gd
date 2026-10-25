extends SceneTree
## HUD-NONBLOCK pictures: what changed on screen. The colonist bar's interim fit with 6 and 12
## colonists (the dev menu open on the second), a stroke whose reply is still pending (its
## footprint stays as the AI's amber intent, no hint), and a lost reply's log line. Over a
## static backdrop, with a fake session (replies held on demand) and a flat fake projection,
## as colony_hud_shots.gd does. Never a window on the screen:
##   scripts/hidden.sh godot --path game --resolution 1920x1080 \
##       --script res://tests/colony_hud_nonblock_shots.gd -- --backdrop PNG --out DIR
##   python3 game/tests/colony_hud_nonblock_sheet.py DIR

const HudScene := preload("res://ui/colony/colony_hud.tscn")
const FIXTURES := "res://tests/colony_fixtures/"
const SCALE := 6.0

var backdrop := ""
var out := ""


class FakeSession:
	extends RefCounted
	var replies := {}
	var hold := false
	var _next := 0
	var _answers := {}
	var _held := {}
	func query(name: String, _args) -> Variant:
		return replies.get(name, {"error": "unknown"})
	func query_send(name: String, args) -> int:
		return _ticket(query(name, args))
	func edit_send(_p: Dictionary) -> int:
		return _ticket({"ok": true, "id": 99, "count": 1, "error": null, "ids": [99]})
	func take_reply(ticket: int) -> Dictionary:
		if _held.has(ticket):
			return {"state": "pending"}
		var a: Dictionary = _answers.get(ticket, {"state": "lost", "why": "unknown"})
		_answers.erase(ticket)
		return a
	func lose_held(why: String) -> void:
		hold = false
		for t in _held:
			_answers[t] = {"state": "lost", "why": why}
		_held = {}
	func _ticket(r) -> int:
		_next += 1
		_answers[_next] = {"state": "ready", "reply": r}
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
		return Vector2(p.x, p.z) * SCALE
	func animal_screen(_id: int) -> Vector2:
		return Vector2(-1, -1)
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
		out = OS.get_user_data_dir().path_join("colony_hud_nonblock")
	DirAccess.make_dir_recursive_absolute(out)
	run()


func run() -> void:
	var back := TextureRect.new()
	back.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	back.stretch_mode = TextureRect.STRETCH_SCALE
	var img := Image.load_from_file(backdrop) if backdrop != "" else null
	if img != null:
		back.texture = ImageTexture.create_from_image(img)
	root.add_child(back)

	var colony: Dictionary = JSON.parse_string(FileAccess.get_file_as_string(FIXTURES + "reply_colony.json"))
	for n in [6, 12]:
		var s := FakeSession.new()
		s.replies["summary"] = {"voxel_m": 0.125, "width": 512}
		s.replies["colony"] = {"designations": [], "colonists": _colonists(colony, n), "orders": colony.get("orders")}
		var hud = await _hud(s, FakeView.new())
		hud.dev_menu.visible = n == 12
		await _shot("bar-%d%s" % [n, "-dev" if n == 12 else ""])
		hud.queue_free()

	# A stroke released while the loop is busy: its reply pending, then lost.
	var s := FakeSession.new()
	var v := FakeView.new()
	s.replies["summary"] = {"voxel_m": 0.125, "width": 512}
	s.replies["colony"] = {"designations": [], "colonists": _colonists(colony, 2), "orders": colony.get("orders")}
	s.replies["jobs_at"] = {"jobs": ["fell"], "target": "stand", "species": "vaulttree"}
	var hud = await _hud(s, v)
	hud.brush.arm()
	hud.brush.radius = 2
	v.now = {"cell": Vector3i(150, 30, 104), "animal": -1, "face": 1}
	hud.brush.press(Vector2(900, 630))
	for i in 9:
		v.now = {"cell": Vector3i(150 + i * 3, 30, 104 + i), "animal": -1, "face": 1}
		hud.brush.sample()
	s.hold = true
	hud.brush.release(Vector2(1062, 678))
	hud._sync_controls()
	hud.pointer = Vector2(1062, 678)
	await _shot("pending")
	s.lose_held("no_reply")
	await _frames(2)
	await _shot("lost")
	print("colony_hud_nonblock_shots: wrote %s" % out)
	quit(0)


func _hud(s, v) -> Variant:
	var hud = HudScene.instantiate()
	root.add_child(hud)
	await _frames(2)
	hud.setup(s, v)
	hud.set_active(true)
	hud.refresh()
	hud.pointer = Vector2(-1, -1)
	return hud


## `n` colonists from the fixture's first, with varied jobs and phases.
func _colonists(colony: Dictionary, n: int) -> Array:
	var rows := []
	var jobs := ["haul", "fell", "gather", "hunt"]
	var phases := ["walking", "working", "to the store"]
	for i in n:
		var c: Dictionary = colony["colonists"][i % colony["colonists"].size()].duplicate(true)
		c["id"] = 9001 + i
		c["job"] = jobs[i % jobs.size()]
		c["phase"] = phases[i % phases.size()]
		rows.append(c)
	return rows


func _frames(n: int) -> void:
	for i in n:
		await process_frame


func _shot(name: String) -> void:
	await _frames(4)
	await RenderingServer.frame_post_draw
	var path := out.path_join(name + ".png")
	root.get_texture().get_image().save_png(path)
	print("colony_hud_nonblock_shots: %s" % path)
