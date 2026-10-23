extends SceneTree
## HUD-WAITING: order marks, hover/card words and log transitions, headless, no sim:
##   timeout 270 godot --headless --path game --script res://tests/colony_waiting_test.gd

const Log := preload("res://ui/colony/colony_log.gd")
const Words := preload("res://ui/colony/colony_words.gd")

var failures := 0


func _initialize() -> void:
	test_refused_over_waiting()
	test_waiting_stays_open_and_quiet()
	test_impossible_once()
	test_waiting_hover_card_words()
	test_not_delivered_wins()
	if failures == 0:
		print("colony_waiting_test: all passed")
	else:
		print("colony_waiting_test: %d FAILED" % failures)
	quit(1 if failures > 0 else 0)


func test_refused_over_waiting() -> void:
	var d := order("no_colonist_free")
	d["refused"] = [{"by": 7, "why": "tired", "last": 1}]
	check(Log.order_state(d) == Log.REFUSED, "refused shows over no_colonist_free")
	var e := Log.mark_entry(d)
	check(e["key"] == Log.REFUSED and e["reason"] == "tired" and e["colonist"] == 7,
		"refusal hover keeps the refusal reason and colonist")
	d["interrupted"] = {"by": 7, "cause": "ate"}
	check(Log.order_state(d) == Log.INTERRUPTED, "interrupted still beats refused while waiting")


func test_waiting_stays_open_and_quiet() -> void:
	var open := order(null)
	var resting := order("all_resting")
	var busy := order("no_colonist_free")
	check(Log.order_state(resting) == "open", "all_resting stays open")
	check(Log.diff(colony(open), colony(resting)).is_empty(), "open to all_resting writes no line")
	check(Log.diff(colony(resting), colony(busy)).is_empty(), "all_resting to no_colonist_free writes no line")
	for why in ["no_colonist_free", "all_resting", "claimed_by_another", "route_not_ready", "waiting_to_commit", "occupied"]:
		var d := order(why)
		check(Log.order_state(d) == "open" and Log.diff(colony(open), colony(d)).is_empty(),
			"waiting %s is open and quiet" % why)
		d["by"] = 7
		check(Log.order_state(d) == "claimed", "held waiting %s stays claimed" % why)


func test_impossible_once() -> void:
	var open := order(null)
	var stuck := order("no_store_room")
	check(Log.order_state(stuck) == Log.IMPOSSIBLE, "no_store_room is impossible")
	var lines := Log.diff(colony(open), colony(stuck))
	check(lines.size() == 1 and lines[0]["key"] == Log.IMPOSSIBLE and lines[0]["reason"] == "no_store_room",
		"open to no_store_room writes its impossible line")
	check(Log.diff(colony(stuck), colony(stuck)).is_empty(), "unchanged no_store_room writes no second line")
	lines = Log.diff(colony(order("all_resting")), colony(stuck))
	check(lines.size() == 1 and lines[0]["key"] == Log.IMPOSSIBLE,
		"waiting to impossible writes the impossible line")
	for why in ["no_store_room", "no_reachable_store", "unreachable", "out_of_reach", "target_gone", "missing_materials", "flooded", "no_progress", "future_reason"]:
		var d := order(why)
		d["interrupted"] = {"by": 7, "cause": "ate"}
		d["refused"] = [{"by": 7, "why": "tired"}]
		check(Log.order_state(d) == Log.IMPOSSIBLE, "impossible %s beats interrupted and refused" % why)
	check(Words.line(Log.mark_entry(order("future_reason"))).contains("future reason"),
		"unknown reason keeps the interim wording fallback")


func test_waiting_hover_card_words() -> void:
	for why in ["no_colonist_free", "all_resting", "claimed_by_another", "route_not_ready", "waiting_to_commit", "occupied"]:
		for held in [false, true]:
			var d := order(why)
			d["by"] = 7 if held else null
			# Both the HUD's hover and card render this exact shared entry and line.
			var line := Words.line(Log.mark_entry(d))
			var wording := Words.reason("impossible", why)
			check(wording != "" and line.contains(wording) and not line.contains("{") and not line.contains("Nobody can work"),
				"waiting hover/card explains %s (held=%s): %s" % [why, held, line])


func test_not_delivered_wins() -> void:
	for why in ["no_colonist_free", "no_store_room"]:
		var d := order(why)
		d["not_delivered"] = {"reason": "no_drone_origin"}
		d["interrupted"] = {"by": 7, "cause": "ate"}
		d["refused"] = [{"by": 7, "why": "tired"}]
		check(Log.order_state(d) == Log.NOT_DELIVERED, "not delivered wins over %s and all other states" % why)
		var e := Log.mark_entry(d)
		check(e["key"] == Log.NOT_DELIVERED and e["reason"] == "no_drone_origin",
			"not delivered keeps its hover reason over %s" % why)


func order(blocked) -> Dictionary:
	return {"id": 1, "kind": "fell", "status": "open", "by": null, "cells": 1,
		"blocked": blocked, "not_delivered": null, "interrupted": null, "refused": []}


func colony(d: Dictionary) -> Dictionary:
	return {"designations": [d], "colonists": []}


func check(ok: bool, what: String) -> void:
	if ok:
		print("  ok   " + what)
	else:
		failures += 1
		push_error("FAIL " + what)
