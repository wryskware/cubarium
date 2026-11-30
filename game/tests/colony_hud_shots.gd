extends SceneTree
## ORDERS-UI-SHELL pictures: the colony HUD over a static backdrop (a free-camera still), with
## a fake session serving the colony fixtures and a fake view whose projection is flat (voxel
## x, z times SCALE). Never a window on the screen:
##   scripts/hidden.sh godot --path game --resolution 1920x1080 \
##       --script res://tests/colony_hud_shots.gd -- --backdrop PNG --out DIR
## Writes DIR/<shot>.png and DIR/marks.json (each mark's centre, for the sheet's crops), then
## `python3 game/tests/colony_hud_sheet.py DIR` makes the sheet.

const HudScene := preload("res://ui/colony/colony_hud.tscn")
const BrushScript := preload("res://ui/colony/colony_brush.gd")
const FIXTURES := "res://tests/colony_fixtures/"
## Screen pixels per voxel in the fake projection.
const SCALE := 6.0
const VOXEL_M := 0.125
## Where the fixture's orders and colonists sit in the picture (screen px), and the drone's
## origin: chosen to land on the backdrop's ground.
const ORDER_PX := {57: Vector2(640, 600), 58: Vector2(930, 520), 59: Vector2(1200, 640), 60: Vector2(1450, 560)}
const DRONE_FROM_PX := Vector2(1080, 800)
const COLONIST_PX := {9001: Vector2(800, 720), 9002: Vector2(1320, 780)}

var backdrop := ""
var out := ""
var hud
var session
var view


## Replies land on the first take (the session's send-now, take-later calls).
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
		return {"tick": 72020, "paused": true, "speed": 1.0}


class FakeView:
	extends RefCounted
	var now := {}
	func free_pick() -> Dictionary:
		return now
	func world_screen(p: Vector3) -> Vector2:
		return Vector2(p.x, p.z) * SCALE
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
		out = OS.get_user_data_dir().path_join("colony_hud")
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

	session = FakeSession.new()
	view = FakeView.new()
	var reply: Dictionary = _placed(_load("reply_colony.json"))
	session.replies["summary"] = {"voxel_m": VOXEL_M, "width": 512}
	session.replies["jobs_at"] = _load("reply_jobs_at_tree.json")
	# The log builds from a baseline with no orders, then the fixture's four.
	session.replies["colony"] = {"designations": [], "colonists": reply["colonists"], "orders": reply["orders"]}
	hud = HudScene.instantiate()
	root.add_child(hud)
	await _frames(2)
	hud.setup(session, view)
	hud.set_active(true)
	hud.refresh()
	session.replies["colony"] = reply
	hud.refresh()
	hud.pointer = Vector2(-1, -1)
	await _shot("rest")

	# The brush mid-stroke: armed, painting fell along a run of cells.
	hud.brush.arm()
	hud.brush.radius = 2
	view.now = {"cell": Vector3i(150, 30, 104), "animal": -1, "face": 1}
	session.replies["jobs_at"] = {"jobs": ["fell"], "target": "stand", "species": "vaulttree"}
	hud.brush.press(Vector2(900, 630))
	for i in 9:
		view.now = {"cell": Vector3i(150 + i * 3, 30, 104 + i), "animal": -1, "face": 1}
		hud.brush.sample()
	hud._sync_controls()
	hud.pointer = Vector2(1062, 678)
	await _shot("stroke")
	hud.brush.cancel()

	# The ring open on a tree (fell, gather), the pointer over gather.
	session.replies["jobs_at"] = _load("reply_jobs_at_tree.json")
	view.now = {"cell": Vector3i(120, 30, 70), "animal": -1, "face": 1}
	var at := Vector2(720, 420)
	hud.brush.press(at)
	var gather: int = hud.brush.ring_jobs.find("gather")
	hud.brush.motion(at + BrushScript.ring_direction(gather, hud.brush.ring_jobs.size()) * 30.0)
	hud.pointer = at + BrushScript.ring_direction(gather, hud.brush.ring_jobs.size()) * 30.0
	hud._sync_ring()
	await _shot("ring")
	hud.brush.disarm()
	hud._sync_controls()

	# The order card, pinned on the impossible order (58).
	hud.pointer = Vector2(-1, -1)
	hud.pinned = 58
	await _shot("card")
	hud.pinned = -1

	# Each state's mark with its hover line.
	var states := {57: "interrupted", 58: "impossible", 59: "refused", 60: "not_delivered"}
	var marks := {}
	for id in states:
		hud.pointer = ORDER_PX[id]
		marks[states[id]] = [ORDER_PX[id].x, ORDER_PX[id].y]
		await _shot("mark-" + states[id])
	hud.pointer = Vector2(-1, -1)

	# The log after more happens: 60's drone lands and 9001 takes it; 58 is done.
	var later: Dictionary = reply.duplicate(true)
	var keep := []
	for d in later["designations"]:
		if int(d["id"]) == 60:
			d["not_delivered"] = null
			d["by"] = 9001
			d["status"] = "claimed"
		if int(d["id"]) != 58:
			keep.append(d)
	later["designations"] = keep
	session.replies["colony"] = later
	hud.refresh()
	await _shot("log")

	# The dev menu (backquote).
	hud.dev_menu.visible = true
	await _shot("dev")

	var f := FileAccess.open(out.path_join("marks.json"), FileAccess.WRITE)
	f.store_string(JSON.stringify({"marks": marks, "colonists": {"9001": [800, 720], "9002": [1320, 780]}}, " "))
	f.close()
	print("colony_hud_shots: wrote %s" % out)
	quit(0)


## The fixture's places moved to the picture's chosen points (metres from screen pixels).
func _placed(r: Dictionary) -> Dictionary:
	for d in r["designations"]:
		var id := int(d["id"])
		if ORDER_PX.has(id):
			d["at"] = _metres(ORDER_PX[id])
		var nd = d.get("not_delivered")
		if nd is Dictionary and nd.get("from") is Array:
			nd["from"] = _metres(DRONE_FROM_PX)
	return r


func _metres(px: Vector2) -> Array:
	return [px.x / SCALE * VOXEL_M, 4.0, px.y / SCALE * VOXEL_M]


func _load(name: String) -> Dictionary:
	return JSON.parse_string(FileAccess.get_file_as_string(FIXTURES + name))


func _frames(n: int) -> void:
	for i in n:
		await process_frame


func _shot(name: String) -> void:
	await _frames(4)
	await RenderingServer.frame_post_draw
	var img := root.get_texture().get_image()
	var path := out.path_join(name + ".png")
	img.save_png(path)
	print("colony_hud_shots: %s" % path)
