extends SceneTree
## STATIONS-A: the AI log's station lines from successive `query("colony")` replies, headless,
## no sim:
##   timeout 270 godot --headless --path game --script res://tests/colony_stations_log_test.gd

const Log := preload("res://ui/colony/colony_log.gd")
const Words := preload("res://ui/colony/colony_words.gd")

var failures := 0


func _initialize() -> void:
	test_open_take_leave_close()
	test_party_lines()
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


## HUNT-PARTY: a muster called, a colonist joining, the party setting off, a muster giving up.
func test_party_lines() -> void:
	var base := {"holder": 7, "kit": 7, "taken_by": 7, "taken_why": "only", "left_by": null, "left_why": null, "muster": null, "party": null}
	var calling := base.duplicate()
	calling["muster"] = {"id": 30, "quarry": 9, "seats": 3, "leader": 7, "members": [7], "mustered_s": 0.0}
	var e := Log.diff(reply(true, base), reply(true, calling))
	check(keys(e) == ["party_mustering"] and e[0]["colonist"] == 7 and e[0]["count"] == 3, "a muster called: %s" % [e])
	check(Words.line(e[0]) == "colonist 7 won't hunt alone and is calling a party of 3 at the hunter's rack.", Words.line(e[0]))
	var joined := base.duplicate()
	joined["muster"] = {"id": 30, "quarry": 9, "seats": 3, "leader": 7, "members": [7, 8], "mustered_s": 1.0}
	e = Log.diff(reply(true, calling), reply(true, joined))
	check(keys(e) == ["party_joined"] and e[0]["colonist"] == 8, "a colonist joined: %s" % [e])
	var off := base.duplicate()
	off["party"] = {"id": 30, "quarry": 9, "seats": 3, "members": [7, 8, 10], "end": "set_off"}
	e = Log.diff(reply(true, joined), reply(true, off))
	check(keys(e) == ["party_set_off"] and e[0]["count"] == 3, "the party set off: %s" % [e])
	check(Log.diff(reply(true, off), reply(true, off)).is_empty(), "an ended party is said once")
	var gave := base.duplicate()
	gave["party"] = {"id": 30, "quarry": 9, "seats": 3, "members": [7, 8], "end": "gave_up"}
	e = Log.diff(reply(true, joined), reply(true, gave))
	check(keys(e) == ["party_gave_up"] and e[0]["colonist"] == 7, "the muster gave up: %s" % [e])


func check(ok: bool, what: String) -> void:
	if not ok:
		failures += 1
		print("FAIL: ", what)
