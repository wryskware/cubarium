extends SceneTree
## MODELS-WORLD: the colony dev menu's "Building models" rows, headless, with the real WorldView
## over a fake renderer (no GPU):
##   LIBGL_ALWAYS_SOFTWARE=1 timeout 270 godot --headless --path game --script res://tests/dev_models_test.gd
## Each subject's chip shows the candidate the renderer draws; a click steps it to the next
## candidate and wraps; a choice made before the renderer starts is kept and applied when it
## does; an extension without the calls leaves the chips inert. Candidate names are the test's.

const HudScene := preload("res://ui/colony/colony_hud.tscn")
const View := preload("res://world/world_view.gd")

var failures := 0


class FakeSession:
	extends RefCounted
	var replies := {}
	var _next := 0
	var _answers := {}
	func query(name: String, _args) -> Variant:
		return replies.get(name, {"error": "unknown query %s" % name})
	func query_send(name: String, args) -> int:
		return _ticket(query(name, args))
	func edit_send(_p: Dictionary) -> int:
		return _ticket({"ok": true, "id": 1, "count": 1, "error": null, "ids": []})
	func take_reply(ticket: int) -> Dictionary:
		var a: Dictionary = _answers.get(ticket, {"state": "lost", "why": "unknown"})
		_answers.erase(ticket)
		return a
	func _ticket(r) -> int:
		_next += 1
		_answers[_next] = {"state": "ready", "reply": r}
		return _next
	func status() -> Dictionary:
		return {"tick": 1, "paused": false, "speed": 1.0}



class OldRenderer:
	extends RefCounted
	func set_plan_mode(_on: bool) -> void:
		pass
	func set_plan_treatment(_t: String) -> String:
		return ""
	func set_plan_highlight(_cells: Array) -> void:
		pass
	func animal_at(_id: int) -> Vector2:
		return Vector2(-1, -1)
	func detach() -> void:
		pass


class Renderer:
	extends OldRenderer
	var shown := {"store": "s-a", "workbench": "b-a", "rack": "r-a", "latrine": "l-a", "beacon": "x-a"}
	var lists := {"store": ["s-a", "s-b", "s-c"], "workbench": ["b-a"], "rack": ["r-a", "r-b"], "latrine": [], "beacon": ["x-a", "x-b"]}
	var calls: Array = []
	func set_building_model(subject: String, model: String) -> String:
		calls.append([subject, model])
		shown[subject] = model
		return ""
	func building_model(subject: String) -> String:
		return shown.get(subject, "")
	func building_candidates(subject: String) -> PackedStringArray:
		return PackedStringArray(lists.get(subject, []))


func _initialize() -> void:
	run()


func run() -> void:
	await test_chips_show_and_step_the_renderers_candidates()
	await test_an_older_extension()
	test_kept_until_the_renderer_starts()
	if failures == 0:
		print("dev_models_test: all passed")
	else:
		print("dev_models_test: %d FAILED" % failures)
	quit(1 if failures > 0 else 0)


func check(ok: bool, what: String) -> void:
	if not ok:
		failures += 1
		print("  FAIL " + what)


func make_hud(renderer) -> Array:
	var session := FakeSession.new()
	session.replies["summary"] = {"voxel_m": 0.125, "width": 64, "depth": 64}
	session.replies["clock"] = {"day": 1, "hour": 6.0}
	session.replies["colony"] = {"orders": {"levels": 5, "normal": 3}, "colonists": [], "designations": []}
	session.replies["buildings"] = {"buildings": []}
	session.replies["plan"] = {"pieces": [], "chunks": []}
	var view: Control = View.new()
	view.renderer = renderer
	var hud = HudScene.instantiate()
	root.add_child(hud)
	await process_frame
	hud.setup(session, view)
	hud.set_active(true)
	hud.refresh()
	return [hud, view]


func key(code: Key) -> InputEventKey:
	var k := InputEventKey.new()
	k.physical_keycode = code
	k.pressed = true
	return k


func done(made: Array) -> void:
	made[0].queue_free()
	made[1].renderer = null
	made[1].free()
	await process_frame



func chip(hud, subject: String) -> BaseButton:
	return hud.dev_menu.find_child("Model_" + subject, true, false)


func shown(hud, subject: String) -> String:
	return (chip(hud, subject).get_node("Content/Text") as Label).text


func test_chips_show_and_step_the_renderers_candidates() -> void:
	var r := Renderer.new()
	var made: Array = await make_hud(r)
	var hud = made[0]
	check(hud.tool_key(key(KEY_QUOTELEFT)) and hud.dev_menu.visible, "backquote opens the dev menu")
	for subject in ["store", "workbench", "rack", "latrine", "beacon"]:
		check(chip(hud, subject) != null, "a chip for %s" % subject)
	check(shown(hud, "store").contains("s-a"), "the store chip names its candidate (%s)" % shown(hud, "store"))
	chip(hud, "store").pressed.emit()
	check(r.calls.back() == ["store", "s-b"] and shown(hud, "store").contains("s-b"), "a click steps to the next (%s)" % [r.calls])
	chip(hud, "store").pressed.emit()
	chip(hud, "store").pressed.emit()
	check(r.shown["store"] == "s-a", "and wraps to the first (%s)" % r.shown["store"])
	var n := r.calls.size()
	chip(hud, "latrine").pressed.emit()
	check(r.calls.size() == n, "no candidates: a click does nothing")
	chip(hud, "workbench").pressed.emit()
	check(r.shown["workbench"] == "b-a", "one candidate: stays on it")
	# A renderer drawing a name not in the list: the click goes to the first.
	r.shown["rack"] = "gone"
	chip(hud, "rack").pressed.emit()
	check(r.shown["rack"] == "r-a", "an unlisted candidate steps to the first (%s)" % r.shown["rack"])
	# Reopening reads the renderer again.
	r.shown["beacon"] = "x-b"
	hud.tool_key(key(KEY_QUOTELEFT))
	hud.tool_key(key(KEY_QUOTELEFT))
	check(shown(hud, "beacon").contains("x-b"), "reopened, the chips read the renderer (%s)" % shown(hud, "beacon"))
	await done(made)


func test_an_older_extension() -> void:
	var made: Array = await make_hud(OldRenderer.new())
	var hud = made[0]
	hud.tool_key(key(KEY_QUOTELEFT))
	check(hud.dev_menu.visible and chip(hud, "store") != null, "the dev menu opens with the chips")
	chip(hud, "store").pressed.emit()
	check(hud.dev_menu.visible, "a click does nothing worse than nothing")
	await done(made)


func test_kept_until_the_renderer_starts() -> void:
	var view: Control = View.new()
	check(view.building_model("store") == "", "nothing asked, no renderer: none")
	check(view.set_building_model("store", "s-c") == "", "asked before the renderer starts: taken")
	check(view.building_model("store") == "s-c", "and kept")
	var r := Renderer.new()
	view.renderer = r
	view.call("_apply_plan")
	check(r.shown["store"] == "s-c", "applied when the renderer starts (%s)" % [r.calls])
	view.renderer = null
	view.free()
