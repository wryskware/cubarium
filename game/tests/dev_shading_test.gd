extends SceneTree
## SHADE-LIVE: the colony dev menu's plan shading row, headless, with the real WorldView over a
## fake renderer (no GPU):
##   LIBGL_ALWAYS_SOFTWARE=1 timeout 270 godot --headless --path game --script res://tests/dev_shading_test.gd
## The row starts at the share the renderer reports; moving its slider calls the renderer's
## setter with the slider's share; it opens inside the plan view too; an extension without the
## setting greys the row and nothing fails. No share here is the preset's: the fake renderer
## reports what the test gives it.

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


## An extension from before SHADE-LIVE: the plan calls, no shading share.
class OldRenderer:
	extends RefCounted
	var plan_mode := false
	func set_plan_mode(on: bool) -> void:
		plan_mode = on
	func set_plan_treatment(_t: String) -> String:
		return ""
	func set_plan_highlight(_cells: Array) -> void:
		pass
	func animal_at(_id: int) -> Vector2:
		return Vector2(-1, -1)
	func detach() -> void:
		pass


## Today's extension: it clamps as the Rust side does and reports the share in use.
class Renderer:
	extends OldRenderer
	var share := 0.0
	var set_calls: Array = []
	func set_plan_solid_shading(s: float) -> void:
		set_calls.append(s)
		share = clampf(s, 0.0, 1.0)
	func get_plan_solid_shading() -> float:
		return share


func _initialize() -> void:
	run()


func run() -> void:
	await test_starts_at_the_renderers_share_and_drives_it()
	await test_opens_inside_the_plan_view()
	await test_an_older_extension()
	test_kept_until_the_renderer_starts()
	if failures == 0:
		print("dev_shading_test: all passed")
	else:
		print("dev_shading_test: %d FAILED" % failures)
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


func row(hud) -> Control:
	return hud.dev_menu.find_child("PlanShading", true, false)


func done(made: Array) -> void:
	made[0].queue_free()
	made[1].renderer = null
	made[1].free()
	await process_frame


func test_starts_at_the_renderers_share_and_drives_it() -> void:
	var r := Renderer.new()
	r.share = 0.35
	var made: Array = await make_hud(r)
	var hud = made[0]
	check(row(hud) != null, "the dev menu has a Plan shading row")
	check(hud.tool_key(key(KEY_QUOTELEFT)) and hud.dev_menu.visible, "backquote opens the dev menu")
	var slider: Control = hud.dev_shading
	check(slider.get("stops").size() == 21, "21 stops, 0 to 100 %% in fives (got %d)" % slider.get("stops").size())
	check(not slider.get("disabled"), "live with a renderer that has the setting")
	check(slider.get("index") == 7, "starts at the renderer's 35 %% (index %d)" % slider.get("index"))
	check(hud.dev_shading_value.text == "35 %", "shows the share as a percentage (%s)" % hud.dev_shading_value.text)
	check(row(hud).tooltip_text.contains("session") and row(hud).tooltip_text.contains("config"),
		"the hint says it is for this session and the lasting value is in the config")
	# A share the slider has no stop for is shown as it is.
	r.share = 0.37
	hud.tool_key(key(KEY_QUOTELEFT))
	hud.tool_key(key(KEY_QUOTELEFT))
	check(hud.dev_shading_value.text == "37 %" and slider.get("index") == 7,
		"reopened, it reads the renderer again: 37 %%, nearest stop 35 (%s, %d)" % [hud.dev_shading_value.text, slider.get("index")])
	slider.step(1)
	check(r.set_calls.size() == 1 and is_equal_approx(r.set_calls[0], 0.40), "a step right sets 40 %% (%s)" % [r.set_calls])
	check(hud.dev_shading_value.text == "40 %", "and shows it (%s)" % hud.dev_shading_value.text)
	slider.choose(20)
	check(is_equal_approx(r.set_calls.back(), 1.0) and hud.dev_shading_value.text == "100 %", "the right end is 100 %")
	slider.choose(0)
	check(is_equal_approx(r.set_calls.back(), 0.0) and hud.dev_shading_value.text == "0 %", "the left end is 0 %")
	# A click on the track snaps to the stop under it.
	var e := InputEventMouseButton.new()
	e.button_index = MOUSE_BUTTON_LEFT
	e.pressed = true
	e.position = Vector2(slider.call("_stop_x", 10), 20)
	slider._gui_input(e)
	check(is_equal_approx(r.set_calls.back(), 0.5), "a click on the middle stop sets 50 %% (%s)" % [r.set_calls.back()])
	check(r.set_calls.size() == 4, "one call per move (%d)" % r.set_calls.size())
	await done(made)


func test_opens_inside_the_plan_view() -> void:
	var r := Renderer.new()
	r.share = 0.25
	var made: Array = await make_hud(r)
	var hud = made[0]
	check(hud.tool_key(key(KEY_TAB)) and hud.plan_open(), "Tab opens the plan view")
	check(not hud.dev_menu.visible, "the dev menu is closed on entering")
	check(hud.tool_key(key(KEY_QUOTELEFT)) and hud.dev_menu.visible, "backquote opens it inside the plan view")
	await process_frame
	check(row(hud).is_visible_in_tree(), "with its plan shading row")
	check(not hud.dev_menu.find_child("Spawn", true, false).visible, "its world tools hidden (the pointer is the plan view's)")
	check(hud.dev_menu.position.y >= hud.plan.menu_bottom(), "under the plan view's menu")
	hud.dev_shading.step(-1)
	check(is_equal_approx(r.set_calls.back(), 0.20), "and drives the renderer there (%s)" % [r.set_calls])
	check(hud.tool_key(key(KEY_TAB)) and not hud.plan_open(), "Tab leaves")
	await process_frame
	check(hud.dev_menu.find_child("Spawn", true, false).visible, "the world tools are back")
	await done(made)


func test_an_older_extension() -> void:
	var made: Array = await make_hud(OldRenderer.new())
	var hud = made[0]
	hud.tool_key(key(KEY_QUOTELEFT))
	check(hud.dev_menu.visible and row(hud) != null, "the dev menu opens with the row")
	check(hud.dev_shading.get("disabled") and hud.dev_shading_value.text == "–", "greyed, no share shown")
	hud.dev_shading.set("disabled", false)
	hud.dev_shading.step(1)
	check(hud.dev_menu.visible, "a move still does nothing worse than nothing")
	await done(made)


func test_kept_until_the_renderer_starts() -> void:
	var view: Control = View.new()
	check(view.plan_solid_shading() < 0.0, "nothing asked, no renderer: unknown")
	view.set_plan_solid_shading(1.4)
	check(is_equal_approx(view.plan_solid_shading(), 1.0), "asked before the renderer starts: kept, clamped")
	var r := Renderer.new()
	view.renderer = r
	view._apply_plan()
	check(r.set_calls.size() == 1 and is_equal_approx(r.set_calls[0], 1.0), "applied when the renderer starts (%s)" % [r.set_calls])
	view.set_plan_solid_shading(-0.2)
	check(is_equal_approx(r.share, 0.0), "clamped at 0")
	view.renderer = null
	view.free()
