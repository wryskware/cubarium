extends SceneTree
## LIVE-5B: grouped delivery counts and mark lines waiting for a stroke's reply, headless:
##   godot --headless --path game --script res://tests/colony_log_edit_count_test.gd

const Log := preload("res://ui/colony/colony_log.gd")
const HudScene := preload("res://ui/colony/colony_hud.tscn")
const EditTests := preload("res://tests/colony_log_edit_indep_test.gd")
const NonblockTests := preload("res://tests/colony_hud_nonblock_indep_test.gd")

var failures := 0


func _initialize() -> void:
	test_down_count_counts_each_mark_once()
	await test_marks_down_before_the_edit_reply()
	await test_lost_reply_releases_lines_despite_a_newer_stroke()
	if failures == 0:
		print("colony_log_edit_count_test: all passed")
	else:
		print("colony_log_edit_count_test: %d FAILED" % failures)
	quit(1 if failures > 0 else 0)


func test_down_count_counts_each_mark_once() -> void:
	var before := colony(true)
	var after := colony(false)
	var lines := Log.group(Log.diff(before, after), {60: 60, 61: 60, 62: 60}, after, {})
	check(lines.size() == 1 and int(lines[0]["count"]) == 3,
		"three marks down in one read: one line counting 3 (%s)" % str(lines))


func test_marks_down_before_the_edit_reply() -> void:
	var t := await make_hud()
	var hud = t[0]
	var s = t[1]
	paint_pending(hud, s)
	s.colony = colony(true)
	hud.refresh()
	check(hud.entries.is_empty(), "a read before the edit reply holds its made lines")
	s.colony = colony(false)
	hud.refresh()
	check(hud.entries.is_empty(), "marks down before the edit reply hold their down lines too")
	s.land()
	hud.brush.poll()
	hud._brush_outcomes()
	var made := of(hud, "made")
	var down := of(hud, "delivered")
	check(made.size() == 1 and int(made[0]["count"]) == 3,
		"the late reply releases one made line counting 3")
	check(down.size() == 1 and int(down[0]["count"]) == 3,
		"the late reply releases one down line counting 3")
	hud.refresh()
	hud.refresh()
	check(hud.entries.size() == 2, "unchanged reads repeat neither held line")
	s.colony = {"designations": [], "colonists": []}
	hud.refresh()
	check(hud._edit_of.is_empty() and hud._said.is_empty() and hud._edit_read.is_empty(),
		"a later read with the whole edit gone forgets its grouping state")
	hud.queue_free()
	await process_frame


func test_lost_reply_releases_lines_despite_a_newer_stroke() -> void:
	var t := await make_hud()
	var hud = t[0]
	var s = t[1]
	paint_pending(hud, s)
	s.colony = colony(true)
	hud.refresh()
	s.lose("no_reply")
	paint_pending(hud, s)
	hud._brush_outcomes()
	var made := of(hud, "made")
	check(made.size() == 3 and made.map(func(e): return int(e["designation"])) == [60, 61, 62],
		"a lost reply releases each order's made line while a newer stroke still waits")
	check(of(hud, "lost_stroke").size() == 1 and not hud.hint_box.visible,
		"the minute timeout keeps its lost-stroke log line and shows no refusal hint")
	s.colony = colony(false)
	hud.refresh()
	s.lose("no_reply")
	hud.brush.poll()
	hud._brush_outcomes()
	hud.refresh()
	check(of(hud, "made").size() == 3 and of(hud, "delivered").size() == 3,
		"settling the newer stroke releases three per-order down lines without repeating made lines")
	hud.queue_free()
	await process_frame


func make_hud() -> Array:
	var s := NonblockTests.FakeSession.new()
	s.jobs = {"jobs": ["fell"], "target": "stand", "species": "Vaulttree"}
	s.edit_ok = {"ok": true, "id": 60, "ids": [60, 61, 62], "count": 3, "error": null}
	s.colony = {"designations": [], "colonists": []}
	var v := EditTests.FakeView.new()
	v.now = {"cell": Vector3i(100, 38, 30), "animal": -1, "stand": 0, "face": 0}
	var hud = HudScene.instantiate()
	root.add_child(hud)
	await process_frame
	hud.setup(s, v)
	hud.refresh()
	return [hud, s]


func paint_pending(hud, s) -> void:
	hud.brush.arm()
	hud.brush.press(Vector2.ZERO)
	s.hold = true
	hud.brush.release(Vector2.ZERO)
	s.hold = false


func colony(en_route: bool) -> Dictionary:
	var rows := []
	for id in [60, 61, 62]:
		rows.append({"id": id, "kind": "fell", "status": "open", "by": null, "cells": 1,
			"at": [float(id), 5.0, 6.0], "blocked": null, "priority": 3,
			"not_delivered": {"reason": "en_route", "eta_s": 2.0} if en_route else null,
			"interrupted": null, "refused": []})
	return {"designations": rows, "colonists": []}


func of(hud, key: String) -> Array:
	return hud.entries.filter(func(e): return e["key"] == key)


func check(ok: bool, what: String) -> void:
	if ok:
		print("  ok   " + what)
	else:
		failures += 1
		push_error("FAIL " + what)
