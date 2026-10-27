extends SceneTree
## LATRINE: the AI log's lines for where a colonist went, from successive `query("colony")`
## replies, headless, no sim:
##   timeout 270 godot --headless --path game --script res://tests/colony_relief_log_test.gd

const Log := preload("res://ui/colony/colony_log.gd")
const Words := preload("res://ui/colony/colony_words.gd")

var failures := 0


func _initialize() -> void:
	test_a_newer_relief_says_where_it_went()
	test_an_interruption_to_go_has_words()
	if failures == 0:
		print("colony_relief_log_test: all passed")
	else:
		print("colony_relief_log_test: %d FAILED" % failures)
	quit(1 if failures > 0 else 0)


func colonist(id: int, relieved) -> Dictionary:
	return {"id": id, "job": "idle", "phase": "idle", "blocked": null, "carry": null, "hunger": 0.0, "rest": 0.0,
		"fear": 0.0, "at": [1.0, 0.5, 2.0], "interrupted": null, "refused": [], "relieve": 0.0, "relieved": relieved}


func reply(colonists: Array) -> Dictionary:
	return {"designations": [], "colonists": colonists, "stations": []}


func keys(entries: Array) -> Array:
	var out := []
	for e in entries:
		out.append(e["key"])
	return out


func test_a_newer_relief_says_where_it_went() -> void:
	var before := reply([colonist(7, null), colonist(8, {"how": "latrine", "tick": 100})])
	var after := reply([colonist(7, {"how": "away", "tick": 140}), colonist(8, {"how": "latrine", "tick": 100})])
	var e := Log.diff(before, after)
	check(keys(e) == ["relieved_away"], "only the colonist that went since says so: %s" % [keys(e)])
	check(e.size() == 1 and e[0]["colonist"] == 7, "who went: %s" % [e])
	check(e.size() == 1 and e[0]["place"] == [1.0, 0.5, 2.0], "where it stood: %s" % [e])
	for how in ["latrine", "away", "here", "accident"]:
		var line := Words.line({"key": "relieved_" + how, "colonist": 7})
		check(line.begins_with("colonist 7 ") and not line.contains("{"), "%s reads as words: %s" % [how, line])
	var again := reply([colonist(7, {"how": "accident", "tick": 300}), colonist(8, {"how": "latrine", "tick": 100})])
	check(keys(Log.diff(after, again)) == ["relieved_accident"], "a later relief is said again")
	check(Log.diff(again, again).is_empty(), "the same relief is said once")
	var newcomer := reply([colonist(7, {"how": "accident", "tick": 300}), colonist(8, {"how": "latrine", "tick": 100}),
		colonist(9, {"how": "here", "tick": 290})])
	check(Log.diff(again, newcomer).is_empty(), "a colonist new in the reply is its own baseline")


func test_an_interruption_to_go_has_words() -> void:
	var line := Words.line({"key": "interrupted", "reason": "relieved", "kind": "gather", "colonist": 7})
	check(line == "colonist 7 left the gather order: went to relieve themselves.", line)


func check(ok: bool, what: String) -> void:
	if not ok:
		failures += 1
		print("FAIL: ", what)
