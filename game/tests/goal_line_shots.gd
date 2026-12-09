extends SceneTree
## GOAL-LINE pictures: the colony HUD with the goal line (placement A, under the tools) over a
## game backdrop, with the shell's top bar and three colonists on the rail, a fake session and a
## flat fake projection (as colony_hud_nonblock_shots.gd does). Two frames: goal 3 at rest, and
## goal 3 ticked (held, 1 s after the tick). Never a window on the screen:
##   scripts/hidden.sh godot --path game --resolution 1920x1080 \
##       --script res://tests/goal_line_shots.gd -- --backdrop IMAGE --out DIR

const HudScene := preload("res://ui/colony/colony_hud.tscn")
const TopBarScene := preload("res://ui/top_bar.tscn")
const FIXTURES := "res://tests/colony_fixtures/"

var backdrop := ""
var out := ""


class FakeSession:
	extends RefCounted
	var replies := {}
	var _next := 0
	var _answers := {}
	func query(name: String, _args) -> Variant:
		return replies.get(name, {"error": "unknown"})
	func query_send(name: String, args) -> int:
		_next += 1
		_answers[_next] = {"state": "ready", "reply": query(name, args)}
		return _next
	func edit_send(_p: Dictionary) -> int:
		return query_send("edit", null)
	func take_reply(ticket: int) -> Dictionary:
		var a: Dictionary = _answers.get(ticket, {"state": "lost", "why": "unknown"})
		_answers.erase(ticket)
		return a
	func status() -> Dictionary:
		return {"tick": 72020, "paused": false, "speed": 1.0, "running": true}


class FakeView:
	extends RefCounted
	func free_pick() -> Dictionary:
		return {}
	func world_screen(_p: Vector3) -> Vector2:
		return Vector2(-1, -1)
	func animal_screen(_id: int) -> Vector2:
		return Vector2(-1, -1)
	func set_focus(_p: Vector3) -> void:
		pass
	func follow(_id: int) -> void:
		pass
	func free_focus() -> Variant:
		return null


func _initialize() -> void:
	var args := OS.get_cmdline_user_args()
	for i in args.size() - 1:
		match args[i]:
			"--backdrop": backdrop = args[i + 1]
			"--out": out = args[i + 1]
	if out == "":
		out = OS.get_user_data_dir().path_join("goal_line")
	DirAccess.make_dir_recursive_absolute(out)
	run()


func run() -> void:
	var back := TextureRect.new()
	back.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	back.stretch_mode = TextureRect.STRETCH_KEEP_ASPECT_COVERED
	back.expand_mode = TextureRect.EXPAND_IGNORE_SIZE
	var img := Image.load_from_file(backdrop) if backdrop != "" else null
	if img != null:
		back.texture = ImageTexture.create_from_image(img)
	root.add_child(back)

	var colony: Dictionary = JSON.parse_string(FileAccess.get_file_as_string(FIXTURES + "reply_colony.json"))
	var rows := []
	for i in 3:
		var c: Dictionary = colony["colonists"][i % colony["colonists"].size()].duplicate(true)
		c["id"] = 418 + i
		c["job"] = ["build", "haul", "gather"][i]
		rows.append(c)
	var s := FakeSession.new()
	s.replies["summary"] = {"voxel_m": 0.125, "width": 512}
	s.replies["clock"] = {"hour": 6.4, "day": 3}
	s.replies["colony"] = {"designations": [], "colonists": rows, "orders": colony.get("orders"),
		"goal": {"done": 2, "current": "spears", "started": true}}
	var hud = HudScene.instantiate()
	root.add_child(hud)
	var bar = TopBarScene.instantiate()
	root.add_child(bar)
	await _frames(2)
	if bar.has_method("setup"):
		bar.setup(s)
	hud.set_top_bar(bar)
	hud.setup(s, FakeView.new())
	hud.set_active(true)
	hud.refresh()
	hud.settle()
	await _shot("goal-line-in-game")

	s.replies["colony"]["goal"] = {"done": 3, "current": "stocked", "started": true}
	hud.refresh()
	hud.goal_line.advance(0.0)
	hud.goal_line.advance(1.0)
	await _shot("goal-line-ticked")
	print("goal_line_shots: wrote %s" % out)
	quit(0)


func _frames(n: int) -> void:
	for i in n:
		await process_frame


func _shot(name: String) -> void:
	await _frames(3)
	await RenderingServer.frame_post_draw
	var path := out.path_join(name + ".png")
	root.get_texture().get_image().save_png(path)
	print("goal_line_shots: %s" % path)
