extends SceneTree
## STATIONS-A: the AI log's station lines from successive `query("colony")` replies, headless,
## no sim:
##   timeout 270 godot --headless --path game --script res://tests/colony_stations_log_test.gd

const Log := preload("res://ui/colony/colony_log.gd")
const Words := preload("res://ui/colony/colony_words.gd")

var failures := 0


func _initialize() -> void:
	test_open_take_leave_close()
	if failures == 0:
		print("colony_stations_log_test: all passed")
	else:
		print("colony_stations_log_test: %d FAILED" % failures)
	quit(1 if failures > 0 else 0)


func reply(open: bool, post: Dictionary) -> Dictionary:
	return {"designations": [], "colonists": [], "stations": [{"id": 4, "kind": "hunters_rack", "open": open,
		"at": [1.0, 0.5, 1.0], "posts": [post]}]}


func keys(entries: Array) -> Array:
	var out := []
	for e in entries:
		out.append(e["key"])
	return out


func test_open_take_leave_close() -> void:
	var none := {"holder": null, "kit": null, "taken_by": null, "taken_why": null, "left_by": null, "left_why": null}
	var closed := reply(false, none)
	var taken := reply(true, {"holder": 7, "kit": null, "taken_by": 7, "taken_why": "practice", "left_by": null, "left_why": null})
	var e := Log.diff(closed, taken)
	check(keys(e) == ["post_open", "post_taken"], "opening and taking: %s" % [keys(e)])
	check(e[1]["colonist"] == 7 and e[1]["reason"] == "practice", "who took it and why")
	check(Words.line(e[1]) == "colonist 7 took the hunter's rack post: they have the most practice.", Words.line(e[1]))
	var ate := reply(true, {"holder": null, "kit": 7, "taken_by": 7, "taken_why": "practice", "left_by": 7, "left_why": "ate"})
	e = Log.diff(taken, ate)
	check(keys(e) == ["post_left"] and e[0]["reason"] == "ate" and e[0]["colonist"] == 7, "leaving to eat: %s" % [e])
	var shut := reply(false, {"holder": null, "kit": null, "taken_by": 7, "taken_why": "practice", "left_by": 7, "left_why": "closed"})
	e = Log.diff(taken, shut)
	check(keys(e) == ["post_closed"], "a closing says itself, not a leaving: %s" % [keys(e)])
	check(Log.diff(shut, shut).is_empty(), "nothing changed, nothing said")


func check(ok: bool, what: String) -> void:
	if not ok:
		failures += 1
		print("FAIL: ", what)
