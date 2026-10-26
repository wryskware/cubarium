extends SceneTree
## DIRT-PILE: the AI log's pile lines from successive `query("colony")` replies, and the
## colonist bar's words at a pile, headless, no sim:
##   timeout 270 godot --headless --path game --script res://tests/colony_pile_log_test.gd

const Log := preload("res://ui/colony/colony_log.gd")
const Words := preload("res://ui/colony/colony_words.gd")

var failures := 0


func _initialize() -> void:
	test_made_then_full()
	test_doing_words()
	if failures == 0:
		print("colony_pile_log_test: all passed")
	else:
		print("colony_pile_log_test: %d FAILED" % failures)
	quit(1 if failures > 0 else 0)


func reply(piles: Array) -> Dictionary:
	return {"designations": [], "colonists": [], "piles": piles}


func pile(piled: int, capacity: int) -> Dictionary:
	return {"id": 7, "building": 6, "at": [2.0, 0.5, 2.0], "origin": [10, 4, 10], "cols": 3,
		"piled": piled, "capacity": capacity}


func keys(entries: Array) -> Array:
	var out := []
	for e in entries:
		out.append(e["key"])
	return out


func check(ok: bool, what: String) -> void:
	if not ok:
		failures += 1
		print("FAIL: " + what)


## A pile set out says so once, at its place; filling up says so once; neither repeats.
func test_made_then_full() -> void:
	var none := reply([])
	var e := Log.diff(none, reply([pile(0, 4)]))
	check(keys(e) == ["pile_made"], "a new pile: %s" % [keys(e)])
	check(e.size() == 1 and e[0]["place"] == [2.0, 0.5, 2.0], "it is said at the pile")
	check(not Words.line(e[0]).is_empty() and Words.line(e[0]) != "pile_made", "it has words: %s" % [Words.line(e[0]) if e.size() > 0 else ""])
	e = Log.diff(reply([pile(0, 4)]), reply([pile(3, 4)]))
	check(e.is_empty(), "filling says nothing until full: %s" % [keys(e)])
	e = Log.diff(reply([pile(3, 4)]), reply([pile(4, 4)]))
	check(keys(e) == ["pile_full"], "full: %s" % [keys(e)])
	e = Log.diff(reply([pile(4, 4)]), reply([pile(4, 4)]))
	check(e.is_empty(), "full again says nothing: %s" % [keys(e)])


## Each of the sim's `doing` names has words.
func test_doing_words() -> void:
	for name in ["piling", "taking"]:
		check(Words.DOING.has(name) and str(Words.DOING[name]) != name, "words for doing %s" % name)
