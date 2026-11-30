extends SceneTree
## APP-UI-FRAME: what the interface does per frame when nothing changes, by counts, headless
## with fake sessions and views (no renderer, no world):
##   godot --headless --path game --script res://tests/ui_frame_counts_test.gd
##
## Prints, per frame at rest: session calls, view calls (FFI projections and picks), theme
## changes and redraws in the colony HUD; then checks that
##   - a hidden panel (the HUD behind a page, the save slots, the new-world picker) makes no
##     session or view call in a frame (the HUD's reads still run on their timer);
##   - the HUD at rest (camera, read and pointer unchanged) changes no theme override, redraws
##     neither its overlay nor its order marks, and projects no order mark, while colonist
##     marks are still placed every frame (they move with the colonists);
##   - a moved camera re-places the order marks and redraws the overlay that same frame;
##   - the save slots read the shell's state once a frame, not once per row;
##   - a Gridlite label redrawn with unchanged words is not shaped again.

const HudScene := preload("res://ui/colony/colony_hud.tscn")
const SlotsScene := preload("res://ui/save_slots.tscn")
const NewWorldScene := preload("res://ui/new_world.tscn")
const FIXTURES := "res://tests/colony_fixtures/"
const FRAMES := 30

var failures := 0


## Counts every call by name.
class Counter:
	extends RefCounted
	var calls := {}
	func hit(name: String) -> void:
		calls[name] = int(calls.get(name, 0)) + 1
	func total() -> int:
		var n := 0
		for k in calls:
			n += int(calls[k])
		return n
	func reset() -> void:
		calls = {}


class FakeSession:
	extends RefCounted
	var c := Counter.new()
	var replies := {}
	var _next := 0
	var _answers := {}
	func query(name: String, _args) -> Variant:
		c.hit("query:" + name)
		return replies.get(name, {"error": "unknown query %s" % name})
	func query_send(name: String, _args) -> int:
		c.hit("query_send:" + name)
		_next += 1
		_answers[_next] = {"state": "ready", "reply": replies.get(name, {"error": "unknown"})}
		return _next
	func edit_send(_p: Dictionary) -> int:
		c.hit("edit_send")
		_next += 1
		_answers[_next] = {"state": "ready", "reply": {"ok": true, "id": 1, "count": 1, "error": null, "ids": [1]}}
		return _next
	func take_reply(ticket: int) -> Dictionary:
		c.hit("take_reply")
		var a: Dictionary = _answers.get(ticket, {"state": "lost", "why": "unknown"})
		_answers.erase(ticket)
		return a
	func status() -> Dictionary:
		c.hit("status")
		return {"tick": 72020, "paused": true, "speed": 1.0}
	func candidates() -> Array:
		c.hit("candidates")
		return []


## A free camera's view: every point on screen, the camera key the test sets.
class FakeView:
	extends RefCounted
	var c := Counter.new()
	var camera := [1.0, 30.0, 40.0, Vector3(80, 40, 80)]
	func free_pick() -> Dictionary:
		c.hit("free_pick")
		return {}
	func world_screen(p: Vector3) -> Vector2:
		c.hit("world_screen")
		return Vector2(200.0 + fposmod(p.x * 3.0, 1200.0), 200.0 + fposmod(p.z * 3.0, 600.0))
	func animal_screen(id: int) -> Vector2:
		c.hit("animal_screen")
		return Vector2(300.0 + (id % 50) * 10.0, 500.0)
	func shown_camera_key() -> Variant:
		c.hit("shown_camera_key")
		return camera.duplicate()
	func set_focus(_p: Vector3) -> void:
		pass
	func follow(_id: int) -> void:
		pass
	func free_focus() -> Variant:
		return Vector3(80, 40, 80)


## The same projection shifted 40 px: marks placed from it land elsewhere.
class ShiftView:
	extends FakeView
	func world_screen(p: Vector3) -> Vector2:
		return super.world_screen(p) + Vector2(40, 0)


## A shell for the save slots: busy and has_world counted; saves listed from memory.
class FakeSaves:
	extends RefCounted
	var slots: Array = []
	func list(_session) -> Array:
		return slots
	func exists(_n: String) -> bool:
		return false
	func next_name() -> String:
		return "World 9"
	func is_autosave(n: String) -> bool:
		return n.ends_with("autosave")


class FakeShell:
	extends RefCounted
	var c := Counter.new()
	var saves := FakeSaves.new()
	var session := FakeSession.new()
	func busy() -> String:
		c.hit("busy")
		return ""
	func has_world() -> bool:
		c.hit("has_world")
		return true
	func species_label(n: String) -> String:
		return n
	func founding_estimate_s(_k) -> float:
		return 0.0


## Counts theme changes and redraws over a subtree.
class Watch:
	extends RefCounted
	var themes := 0
	var draws := 0
	func watch(n: Node) -> void:
		if n is Control:
			(n as Control).theme_changed.connect(func(): themes += 1)
		if n is CanvasItem:
			(n as CanvasItem).draw.connect(func(): draws += 1)
		for k in n.get_children():
			watch(k)
	func reset() -> void:
		themes = 0
		draws = 0


func _initialize() -> void:
	run()


func run() -> void:
	await test_hud_at_rest()
	await test_hud_hidden()
	await test_save_slots()
	await test_new_world_hidden()
	await test_shaping()
	if failures == 0:
		print("ui_frame_counts_test: all passed")
	else:
		print("ui_frame_counts_test: %d FAILED" % failures)
	quit(1 if failures > 0 else 0)


func check(ok: bool, what: String) -> void:
	print(("  PASS " if ok else "  FAIL ") + what)
	if not ok:
		failures += 1


func fixture(name: String) -> Variant:
	return JSON.parse_string(FileAccess.get_file_as_string(FIXTURES + name))


func frames(n: int) -> void:
	for i in n:
		await process_frame


func make_hud(drones := false) -> Array:
	var frame := Control.new()
	frame.size = Vector2(1920, 1080)
	root.add_child(frame)
	var s := FakeSession.new()
	var colony: Dictionary = fixture("reply_colony.json")
	# A dozen colonists more, so the rail and the marks have rows.
	for i in 12:
		colony["colonists"].append({"id": 700 + i, "job": "haul", "phase": "deliver", "blocked": null,
			"carry": null, "hunger": 0.5, "rest": 1.0, "fear": 0.0, "at": [1.0, 2.0, 3.0],
			"interrupted": null, "refused": [{"designation": 57, "why": "busy", "tick": 1}]})
	# No drone in flight: its dot moves with the clock, so the overlay would redraw each frame.
	if not drones:
		for d in colony["designations"]:
			if d.get("not_delivered") is Dictionary:
				d["not_delivered"] = null
	s.replies["colony"] = colony
	s.replies["summary"] = {"voxel_m": 0.125, "width": 512}
	s.replies["clock"] = {"day": 3, "hour": 9.5}
	var v := FakeView.new()
	var hud = HudScene.instantiate()
	frame.add_child(hud)
	await process_frame
	hud.setup(s, v)
	hud.set_active(true)
	hud.refresh()
	hud.settle()
	await frames(3)
	return [hud, s, v, frame]


func per_frame(n: int) -> String:
	return "%.2f" % (float(n) / FRAMES)


## The HUD at rest: nothing moved, nothing read lands. Its reads come on their timer.
func test_hud_at_rest() -> void:
	var made: Array = await make_hud()
	var hud = made[0]
	var s: FakeSession = made[1]
	var v: FakeView = made[2]
	var w := Watch.new()
	w.watch(hud)
	# Its reads come every REFRESH_S: the frames counted fall between two of them.
	hud._since = -1000.0
	s.c.reset()
	v.c.reset()
	var overlay0: int = hud.overlay_redraws
	await frames(FRAMES)
	var marks: int = hud._glyphs.size()
	var colonist_marks := 0
	for k in hud._glyphs:
		if not String(k).begins_with("d"):
			colonist_marks += 1
	print("hud at rest, per frame over %d frames (%d marks, %d of them colonists'):" % [FRAMES, marks, colonist_marks])
	print("  session calls %s %s" % [per_frame(s.c.total()), s.c.calls])
	print("  view calls %s %s" % [per_frame(v.c.total()), v.c.calls])
	print("  theme changes %s, redraws %s, overlay redraws asked %s" % [per_frame(w.themes), per_frame(w.draws),
		per_frame(hud.overlay_redraws - overlay0)])
	check(w.themes == 0, "hud at rest: no theme change in %d frames (%d)" % [FRAMES, w.themes])
	check(hud.overlay_redraws - overlay0 == 0, "hud at rest: the overlay is not redrawn (%d)" % (hud.overlay_redraws - overlay0))
	check(int(v.c.calls.get("world_screen", 0)) == 0, "hud at rest: no order mark projected (%d)" % int(v.c.calls.get("world_screen", 0)))
	check(int(v.c.calls.get("animal_screen", 0)) == colonist_marks * FRAMES,
		"hud at rest: each colonist mark placed every frame (%d for %d marks)" % [int(v.c.calls.get("animal_screen", 0)), colonist_marks])
	check(int(v.c.calls.get("shown_camera_key", 0)) == FRAMES, "hud at rest: the camera read once a frame (%d)" % int(v.c.calls.get("shown_camera_key", 0)))
	check(s.c.total() == 0, "hud at rest: no session call between reads (%s)" % s.c.calls)
	# The camera moves: the order marks follow it, and the overlay, that frame.
	var order_marks := marks - colonist_marks
	var some: Label = null
	for k in hud._glyphs:
		if String(k).begins_with("d") and hud._glyphs[k].visible:
			some = hud._glyphs[k]
			break
	var before: Vector2 = some.position if some != null else Vector2.ZERO
	v.c.reset()
	overlay0 = hud.overlay_redraws
	v.camera = [1.0, 31.0, 40.0, Vector3(81, 40, 80)]
	await process_frame
	check(int(v.c.calls.get("world_screen", 0)) >= order_marks and order_marks > 0,
		"camera moved: every order mark projected again (%d for %d)" % [int(v.c.calls.get("world_screen", 0)), order_marks])
	check(hud.overlay_redraws - overlay0 == 1, "camera moved: the overlay redrawn once (%d)" % (hud.overlay_redraws - overlay0))
	# A view that moves its marks: shift every point and see the mark follow.
	var shifted := ShiftView.new()
	shifted.camera = [2.0, 0.0, 0.0, Vector3.ZERO]
	hud.view = shifted
	await process_frame
	check(some != null and some.position != before, "camera moved: an order mark moved (%s -> %s)" % [before, some.position if some else Vector2.ZERO])
	# The brush armed: the cursor ring follows the pick, so the overlay redraws every frame.
	hud.view = v
	overlay0 = hud.overlay_redraws
	hud.brush.armed = true
	await frames(5)
	check(hud.overlay_redraws - overlay0 == 5, "brush armed: the overlay redrawn every frame (%d of 5)" % (hud.overlay_redraws - overlay0))
	hud.brush.armed = false
	await frames(2)
	overlay0 = hud.overlay_redraws
	await frames(5)
	check(hud.overlay_redraws - overlay0 == 0, "brush disarmed: the overlay rests again (%d)" % (hud.overlay_redraws - overlay0))
	made[3].queue_free()
	await process_frame
	# A drone in flight: its dot moves along its path with the clock, so the overlay redraws
	# every frame while it flies.
	made = await make_hud(true)
	hud = made[0]
	hud._since = -1000.0
	overlay0 = hud.overlay_redraws
	await frames(5)
	check(hud.overlay_redraws - overlay0 == 5, "drone in flight: the overlay redrawn every frame (%d of 5)" % (hud.overlay_redraws - overlay0))
	made[3].queue_free()
	await process_frame



## The HUD behind a page: no session or view call in a frame between its reads.
func test_hud_hidden() -> void:
	var made: Array = await make_hud()
	var hud = made[0]
	var s: FakeSession = made[1]
	var v: FakeView = made[2]
	made[3].visible = false
	await process_frame
	hud._since = -1000.0
	s.c.reset()
	v.c.reset()
	await process_frame
	check(s.c.total() == 0 and v.c.total() == 0,
		"hud hidden: no session or view call in a frame (%s %s)" % [s.c.calls, v.c.calls])
	# Its reads go on while hidden (the Colonists page shows its log).
	hud._since = 1000.0
	await process_frame
	check(int(s.c.calls.get("query_send:colony", 0)) == 1, "hud hidden: the colony read still goes out on its timer (%s)" % s.c.calls)
	made[3].queue_free()
	await process_frame


func slot(name: String) -> Dictionary:
	return {"name": name, "loadable": true, "meta": null, "thumb": ""}


## The save slots, shown with 20 rows: the shell's state read once a frame, not per row.
func test_save_slots() -> void:
	var sh := FakeShell.new()
	for i in 20:
		sh.saves.slots.append(slot("World %d" % i))
	var p = SlotsScene.instantiate()
	p.shell = sh
	root.add_child(p)
	await process_frame
	p.open("load")
	await process_frame
	sh.c.reset()
	await frames(FRAMES)
	print("save slots shown, 20 rows, per frame: %s %s" % [per_frame(sh.c.total()), sh.c.calls])
	check(int(sh.c.calls.get("has_world", 0)) <= FRAMES and int(sh.c.calls.get("busy", 0)) <= FRAMES,
		"save slots: busy and has_world at most once a frame each (%s)" % sh.c.calls)
	p.visible = false
	sh.c.reset()
	await process_frame
	check(sh.c.total() == 0 and sh.session.c.total() == 0, "save slots hidden: no call in a frame (%s)" % sh.c.calls)
	p.queue_free()
	await process_frame


## The picker hidden with its cards kept (as after a founding, or Back): no candidates read.
func test_new_world_hidden() -> void:
	var sh := FakeShell.new()
	var p = NewWorldScene.instantiate()
	root.add_child(p)
	await process_frame
	p.shell = sh
	p._cards = [{"dummy": true}]
	p.visible = false
	sh.session.c.reset()
	await frames(5)
	check(int(sh.session.c.calls.get("candidates", 0)) == 0, "new world hidden: no candidates read (%s)" % sh.session.c.calls)
	p.visible = true
	await process_frame
	check(int(sh.session.c.calls.get("candidates", 0)) == 1, "new world shown: its cards read once a frame (%s)" % sh.session.c.calls)
	p._cards = []
	p.queue_free()
	await process_frame


## A Gridlite label redrawn with the same words is not shaped again; new words are.
func test_shaping() -> void:
	var l := Label.new()
	l.add_theme_font_override("font", load("res://ui/neon/fonts/chrome.tres"))
	l.add_theme_font_size_override("font_size", 26)
	l.text = "Shaped once 0451"
	root.add_child(l)
	await frames(2)
	var before: int = NeonDotField.shapes
	for i in 5:
		l.queue_redraw()
		await process_frame
	var again: int = NeonDotField.shapes - before
	l.text = "Shaped twice 0452"
	await frames(2)
	var fresh: int = NeonDotField.shapes - before - again
	print("gridlite label: %d shapings over 5 redraws with the same words, %d after new words" % [again, fresh])
	var fields := l.get_children(true).filter(func(c): return c is NeonDotField).size()
	check(again == 0, "a label redrawn with the same words is not shaped again (%d, %d fields)" % [again, fields])
	check(fresh > 0, "new words are shaped (%d)" % fresh)
	check(fields == 2, "the label has its two dot fields (%d)" % fields)
	l.queue_free()
	await process_frame
