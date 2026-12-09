extends SceneTree
## GOAL-LINE: the colony HUD's goal line, headless, against a fake session (no renderer, no world):
##   scripts/hidden.sh godot --headless --path game --script res://tests/goal_line_test.gd
##
## What it checks, from the mock-up's README (design/ui/round6-goal-line/README.md) and Wrysk's
## picks (placement A, wording S, ending E1):
## - hidden before the colonists land and with no goal in the reply;
## - the first reply shows its current goal at once, with no tick;
## - a goal done: the box ticks (on by 0.25 s), the ticked goal holds until 1.4 s, the next has
##   replaced it after its lift (0.3 s) and rise (0.35 s), with the frame's width following;
## - two done at once run one after the other; after the last tick the frame fades out (0.6 s)
##   and stays gone;
## - placed 30 px under the tools frame as laid out (a taller tools frame moves it), the animal
##   panel under it.

const HudScene := preload("res://ui/colony/colony_hud.tscn")
const Words := preload("res://ui/colony/colony_words.gd")

var failures := 0


class FakeSession:
	extends RefCounted
	var replies := {}
	var _next := 0
	var _answers := {}
	func query(name: String, _args) -> Variant:
		return replies.get(name, {"error": "unknown query %s" % name})
	func query_send(name: String, args) -> int:
		_next += 1
		_answers[_next] = {"state": "ready", "reply": query(name, args)}
		return _next
	func edit_send(_payload: Dictionary) -> int:
		_next += 1
		_answers[_next] = {"state": "ready", "reply": {"ok": true}}
		return _next
	func take_reply(ticket: int) -> Dictionary:
		var a: Dictionary = _answers.get(ticket, {"state": "lost", "why": "unknown"})
		_answers.erase(ticket)
		return a
	func status() -> Dictionary:
		return {"tick": 1000, "paused": true, "speed": 1.0}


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
	var s := FakeSession.new()
	var hud = HudScene.instantiate()
	root.add_child(hud)
	await process_frame
	hud.setup(s, FakeView.new())
	hud.set_active(true)
	# The HUD's own frame clock is not the test's: every step below is driven by hand.
	hud.set_process(false)
	var line = hud.goal_line

	_reply(hud, s, null)
	check(not line.visible, "no goal row: hidden")
	_reply(hud, s, {"done": 0, "current": "store_and_cistern", "started": false})
	check(not line.visible, "before the landing: hidden")

	# The first row seen: its goal at once, no tick.
	_reply(hud, s, {"done": 2, "current": "spears", "started": true})
	check(line.visible and line.shown_goal() == "spears", "first row: goal 3 shown at once (%s)" % line.shown_goal())
	check(line.shown_text() == Words.GOALS["spears"] and line.shown_text() == "Make spears", "wording S: %s" % line.shown_text())
	line.advance(0.5)
	check(not line.busy() and not line.item.button_pressed, "first row: nothing ticks")
	await _settle_layout(hud)
	_placement(hud, "at rest")

	# Goal 3 done: tick, hold, change.
	var w_before: float = line.size.x
	_reply(hud, s, {"done": 3, "current": "stocked", "started": true})
	line.advance(0.0)
	check(line.busy(), "done: the tick starts")
	line.advance(0.1)
	check(line.item.button_pressed and line.item.get("tick_color").a < 1.0, "0.1 s: the tick is coming in")
	line.advance(0.2)
	check(is_equal_approx(line.item.get("tick_color").a, 1.0), "0.3 s: ticked")
	line.advance(1.0)
	check(line.shown_goal() == "spears" and line.item.modulate.a == 1.0, "1.3 s: the ticked goal holds")
	line.advance(0.25)
	check(line.item.modulate.a < 1.0 and line.item.position.y < 0.0, "1.55 s: it lifts and fades")
	line.advance(0.6)
	check(not line.busy() and line.shown_goal() == "stocked" and line.shown_text() == "Fill the store and cistern",
		"2.15 s: goal 4 has replaced it (%s)" % line.shown_goal())
	check(not line.item.button_pressed and line.item.position.y == 0.0 and line.item.modulate.a == 1.0, "goal 4 settled, unticked")
	await _settle_layout(hud)
	check(line.size.x > w_before, "the frame follows the longer goal (%.0f -> %.0f)" % [w_before, line.size.x])
	_placement(hud, "after a change")

	# Goals 4 and 5 done at once (the season already came through): one after the other, then E1.
	_reply(hud, s, {"done": 5, "current": null, "started": true})
	for i in 23:
		line.advance(0.1)
	check(line.visible and line.shown_goal() == "dry_season" and line.shown_text() == "Survive the dry season",
		"goal 5 comes up after goal 4's change (%s)" % line.shown_goal())
	check(line.busy(), "goal 5, already met, ticks at once")
	line.advance(1.45)
	check(line.visible and line.modulate.a < 1.0 and line.modulate.a > 0.0, "after the last hold the frame fades (%.2f)" % line.modulate.a)
	line.advance(0.6)
	check(not line.visible and not line.busy(), "E1: gone after the fade, nothing replaces it")
	_reply(hud, s, {"done": 5, "current": null, "started": true})
	line.advance(1.0)
	check(not line.visible, "and stays gone")

	# A load at the end: nothing shown.
	hud.reset()
	_reply(hud, s, {"done": 5, "current": null, "started": true})
	check(not line.visible, "a world whose goals are all done shows none")

	# A taller tools frame (another row): the line follows its bottom edge.
	hud.reset()
	_reply(hud, s, {"done": 1, "current": "grill", "started": true})
	var row := Control.new()
	row.custom_minimum_size = Vector2(0, 46)
	hud.tools.get_node("Margin/List").add_child(row)
	await _settle_layout(hud)
	_placement(hud, "a taller tools frame")

	if failures == 0:
		print("goal_line_test: all passed")
	else:
		print("goal_line_test: %d FAILED" % failures)
	quit(1 if failures > 0 else 0)


func _reply(hud, s: FakeSession, goal) -> void:
	var r := {"orders": {"levels": 5, "normal": 3}, "colonists": [], "designations": [], "stores": [], "loose": []}
	if goal != null:
		r["goal"] = goal
	s.replies["colony"] = r
	hud.refresh()


func _settle_layout(hud) -> void:
	await process_frame
	await process_frame
	hud._layout()


## Placement A: 30 px under the tools frame as laid out, its left edge on the tools'; the animal
## panel under the line.
func _placement(hud, when: String) -> void:
	var line: Control = hud.goal_line
	var tools: Control = hud.tools
	var want: float = tools.position.y + tools.size.y + hud.FRAME_GAP
	check(is_equal_approx(line.position.y, want) and is_equal_approx(line.position.x, tools.position.x),
		"%s: 30 px under the tools (%s, tools bottom %.0f)" % [when, str(line.position), tools.position.y + tools.size.y])
	check(is_equal_approx(line.size.y, 58.0), "%s: 58 px tall (%.0f)" % [when, line.size.y])
	check(hud.inspect_top() >= line.position.y + line.size.y + hud.INSPECT_GAP - 0.01,
		"%s: the animal panel opens under the line (%.0f)" % [when, hud.inspect_top()])


func check(ok: bool, what: String) -> void:
	if ok:
		print("  ok: " + what)
	else:
		failures += 1
		print("  FAIL: " + what)
