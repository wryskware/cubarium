extends SceneTree
## COLONY-WINDOW pictures: the colony window open over the colony HUD, on round 7's backdrop
## (round 6's capture of World 5's opening view), from the recorded colony reply
## (tests/colony_fixtures/reply_colony_crafting.json: the grill making its second of three meals,
## the workbench waiting for stone, three stores). A fake session and view; never a window on the
## screen:
##   LIBGL_ALWAYS_SOFTWARE=1 scripts/hidden.sh godot --path game --rendering-method gl_compatibility \
##       --resolution 1920x1080 \
##       --script res://tests/colony_window_shots.gd -- \
##       --backdrop design/ui/round6-goal-line/assets/world-5-opening.jpg --out DIR
## Writes DIR/crafting-grill.png, crafting-grill-keep.png, crafting-workbench-waiting.png,
## inventory-overview.png and inventory-store.png.

const HudScene := preload("res://ui/colony/colony_hud.tscn")

var backdrop := ""
var out := ""
var hud
var session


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
		return _ticket({"ok": true, "error": null})
	func take_reply(ticket: int) -> Dictionary:
		var a: Dictionary = _answers.get(ticket, {"state": "lost", "why": "unknown"})
		_answers.erase(ticket)
		return a
	func _ticket(r) -> int:
		_next += 1
		_answers[_next] = {"state": "ready", "reply": r}
		return _next
	func status() -> Dictionary:
		return {"tick": 72020, "paused": false, "speed": 1.0}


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
		return Vector3(160, 40, 100)


func _initialize() -> void:
	var args := OS.get_cmdline_user_args()
	for i in args.size() - 1:
		match args[i]:
			"--backdrop": backdrop = args[i + 1]
			"--out": out = args[i + 1]
	if out == "":
		out = OS.get_user_data_dir().path_join("colony_window")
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

	session = FakeSession.new()
	session.replies["summary"] = {"voxel_m": 0.125, "width": 512}
	session.replies["clock"] = {"day": 3, "hour": 6.4}
	session.replies["colony"] = JSON.parse_string(FileAccess.get_file_as_string("res://tests/colony_fixtures/reply_colony_crafting.json"))
	hud = HudScene.instantiate()
	root.add_child(hud)
	await _frames(2)
	hud.setup(session, FakeView.new())
	hud.set_active(true)
	hud.refresh()
	hud.settle()
	var w: ColonyWindow = hud.window

	# Crafting, the grill picked (as a click on it in the world opens it).
	hud.set_window_open(true, "crafting")
	w.pick_row(7)
	w.make_counts[7] = 3
	w.keep_counts[7] = 4
	w.pick_row(7)
	await _shot("crafting-grill")
	# The workbench, waiting for stone.
	w.pick_row(9)
	await _shot("crafting-workbench-waiting")
	# The grill keeping 4 meals in the store (2 there, 2 more being made).
	var c: Dictionary = session.replies["colony"]["crafting"][0]
	c["order"] = {"recipe": "meal", "mode": "keep", "count": 4, "made": 0, "remaining": 2}
	session.replies["colony"] = session.replies["colony"].duplicate(true)
	hud.refresh()
	w.pick_row(7)
	await _shot("crafting-grill-keep")
	# Inventory: the Overview, then one store.
	w.pick_tab("inventory")
	w.pick_row(-1)
	await _shot("inventory-overview")
	w.pick_row(14)
	await _shot("inventory-store")
	print("colony_window_shots: wrote %s" % out)
	quit(0)


func _frames(n: int) -> void:
	for i in n:
		await process_frame


func _shot(name: String) -> void:
	await _frames(6)
	await RenderingServer.frame_post_draw
	var img := root.get_texture().get_image()
	var path := out.path_join(name + ".png")
	img.save_png(path)
	print("colony_window_shots: %s" % path)
