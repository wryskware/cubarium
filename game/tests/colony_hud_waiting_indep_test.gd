extends SceneTree
## HUD-WAITING-TESTS: independent checks of waiting vs impossible orders through the real
## colony HUD scene (fake session and view, no sim, no renderer), headless:
##   timeout 270 godot --headless --path game --script res://tests/colony_hud_waiting_indep_test.gd
## One order's colony rows are fed read by read through `refresh()`; the test reads the HUD's
## own mark (glyph text and state), log entries, hover tip and card. Requirements (the brief):
## - a waiting reason (no_colonist_free, all_resting, claimed_by_another, route_not_ready,
##   waiting_to_commit, occupied) leaves the order's mark plain open or claimed, writes no log
##   line, and its hover and card say why it waits;
## - every other reason (and an unknown one) is impossible;
## - refused shows over a waiting reason; not delivered wins over everything; a real impossible
##   beats interrupted and refused;
## - log: open → waiting and waiting → waiting write nothing; waiting → impossible writes the
##   impossible line once; impossible → waiting writes nothing and the mark leaves impossible.

const HudScene := preload("res://ui/colony/colony_hud.tscn")
const Words := preload("res://ui/colony/colony_words.gd")
const Look := preload("res://ui/colony/colony_look.gd")

const WAITING := ["no_colonist_free", "all_resting", "claimed_by_another", "route_not_ready", "waiting_to_commit", "occupied"]
const IMPOSSIBLE := ["no_store_room", "no_reachable_store", "unreachable", "out_of_reach", "target_gone",
	"missing_materials", "flooded", "no_progress", "a_reason_from_the_future"]
const ID := 41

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
	func edit_send(_payload: Dictionary) -> int:
		return _ticket({"ok": true, "id": 1, "count": 1, "error": null, "ids": [1]})
	func take_reply(ticket: int) -> Dictionary:
		var a: Dictionary = _answers.get(ticket, {"state": "lost", "why": "unknown"})
		_answers.erase(ticket)
		return a
	func _ticket(r) -> int:
		_next += 1
		_answers[_next] = {"state": "ready", "reply": r}
		return _next
	func status() -> Dictionary:
		return {"tick": 1000, "paused": true, "speed": 1.0}


class FakeView:
	extends RefCounted
	func free_pick() -> Dictionary:
		return {}
	func world_screen(p: Vector3) -> Vector2:
		return Vector2(200.0 + p.x * 2.0, 200.0 + p.z * 2.0)
	func animal_screen(_id: int) -> Vector2:
		return Vector2(-1, -1)
	func set_focus(_p: Vector3) -> void:
		pass
	func follow(_id: int) -> void:
		pass
	func free_focus() -> Variant:
		return Vector3(80, 40, 80)


func _initialize() -> void:
	await test_waiting_is_open_quiet_and_explained()
	await test_impossible_logs_once_and_the_mark_leaves_it()
	await test_precedence_on_the_mark()
	await test_an_open_card_follows_the_order_into_waiting()
	if failures == 0:
		print("colony_hud_waiting_indep_test: all passed")
	else:
		print("colony_hud_waiting_indep_test: %d FAILED" % failures)
	quit(1 if failures > 0 else 0)


## Every waiting reason, unheld and held: the mark is "+" (open / claimed), the read writes no
## line, the hover tip and the card name the reason's words; a later read of the same and then
## of another waiting reason writes nothing either.
## Rejects: a waiting reason drawn "!" or logged (now or on a later read); a blank or generic
## card/hover for a waiting order.
func test_waiting_is_open_quiet_and_explained() -> void:
	for why in WAITING:
		for held in [false, true]:
			var h = await make_hud()
			var s: FakeSession = h["session"]
			var hud = h["hud"]
			feed(hud, s, [row(null, held)])
			var n: int = hud.entries.size()
			feed(hud, s, [row(why, held)])
			var tag := "%s held=%s" % [why, held]
			var want := "claimed" if held else "open"
			check(mark_state(hud) == want and mark_text(hud) == Look.GLYPHS["open"],
				"%s: the mark is plain %s (%s, '%s')" % [tag, want, mark_state(hud), mark_text(hud)])
			check(hud.entries.size() == n, "%s: open -> waiting writes no line (%s)" % [tag, new_keys(hud, n)])
			var words: String = Words.REASONS["impossible"][why]
			var tip := hover(hud)
			check(tip.contains(words), "%s: the hover says why it waits ('%s')" % [tag, tip])
			var card := pin_card(hud)
			check(card.contains(words), "%s: the card says why it waits ('%s')" % [tag, card])
			feed(hud, s, [row(why, held)])
			var other: String = WAITING[(WAITING.find(why) + 1) % WAITING.size()]
			feed(hud, s, [row(other, held)])
			check(hud.entries.size() == n, "%s: later reads, then %s, write nothing (%s)" % [tag, other, new_keys(hud, n)])
			check(mark_text(hud) == Look.GLYPHS["open"], "%s: still plain after %s" % [tag, other])
			hud.queue_free()


## open -> waiting -> impossible -> (same, later read) -> waiting -> waiting, for every
## impossible reason: exactly one impossible line naming the reason, at the waiting ->
## impossible read; the mark is "!" while impossible and "+" again once it waits.
## Rejects: a waiting -> impossible line said twice or not at all; an impossible -> waiting
## that logs; the "!" glyph stuck after the order goes back to waiting.
func test_impossible_logs_once_and_the_mark_leaves_it() -> void:
	for why in IMPOSSIBLE:
		var h = await make_hud()
		var s: FakeSession = h["session"]
		var hud = h["hud"]
		feed(hud, s, [row(null)])
		var n: int = hud.entries.size()
		feed(hud, s, [row("all_resting")])
		feed(hud, s, [row(why)])
		var lines: Array = hud.entries.slice(n)
		check(lines.size() == 1 and lines[0]["key"] == "impossible" and lines[0]["reason"] == why,
			"%s: waiting -> impossible writes one impossible line (%s)" % [why, new_keys(hud, n)])
		check(mark_state(hud) == "impossible" and mark_text(hud) == Look.GLYPHS["impossible"],
			"%s: the mark is impossible (%s)" % [why, mark_state(hud)])
		feed(hud, s, [row(why)])
		check(hud.entries.size() == n + 1, "%s: a later read writes no second line (%s)" % [why, new_keys(hud, n)])
		feed(hud, s, [row("no_colonist_free")])
		feed(hud, s, [row("route_not_ready")])
		check(hud.entries.size() == n + 1, "%s: impossible -> waiting writes nothing (%s)" % [why, new_keys(hud, n)])
		check(mark_state(hud) == "open" and mark_text(hud) == Look.GLYPHS["open"],
			"%s: the mark leaves impossible (%s, '%s')" % [why, mark_state(hud), mark_text(hud)])
		hud.queue_free()


## The mark's precedence, read off the HUD's glyph: refused over each waiting reason; not
## delivered over an impossible reason with interruption and refusal; an impossible reason over
## interrupted and refused; a waiting reason under interrupted.
## Rejects: a refusal hidden under a waiting reason; a waiting reason hiding interrupted; an
## impossible beating not delivered; interrupted or refused beating a real impossible.
func test_precedence_on_the_mark() -> void:
	var h = await make_hud()
	var s: FakeSession = h["session"]
	var hud = h["hud"]
	feed(hud, s, [row(null)])
	for why in WAITING:
		var d := row(why)
		d["refused"] = [{"by": 7, "why": "tired", "last": 900}]
		feed(hud, s, [d])
		check(mark_state(hud) == "refused" and mark_text(hud) == Look.GLYPHS["refused"], "refused shows over %s (%s)" % [why, mark_state(hud)])
		d = row(why, true)
		d["interrupted"] = {"by": 7, "cause": "ate"}
		feed(hud, s, [d])
		check(mark_state(hud) == "interrupted", "interrupted shows over %s (%s)" % [why, mark_state(hud)])
	for why in ["no_store_room", "a_reason_from_the_future"]:
		var d := row(why)
		d["interrupted"] = {"by": 7, "cause": "ate"}
		d["refused"] = [{"by": 7, "why": "tired", "last": 900}]
		feed(hud, s, [d])
		check(mark_state(hud) == "impossible", "impossible %s beats interrupted and refused (%s)" % [why, mark_state(hud)])
		d["not_delivered"] = {"reason": "no_drone_origin", "eta_tick": null, "eta_s": null}
		feed(hud, s, [d])
		check(mark_state(hud) == "not_delivered" and mark_text(hud) == Look.GLYPHS["not_delivered"],
			"not delivered wins over %s, interrupted and refused (%s)" % [why, mark_state(hud)])
	var d := row("all_resting")
	d["not_delivered"] = {"reason": "en_route", "eta_tick": 2000, "eta_s": 5.0, "from": [0.0, 0.0, 0.0], "launched_tick": 900}
	feed(hud, s, [d])
	check(mark_state(hud) == "not_delivered", "not delivered wins over a waiting reason (%s)" % mark_state(hud))
	hud.queue_free()


## A card pinned while the order is plain open stays open on screen; the next read says it waits
## (all_resting): the card now says why, and after it becomes impossible and back to waiting
## (no_colonist_free) it says that reason, never the earlier one.
## Rejects a card that keeps the line it was opened with while the order's state moves on.
func test_an_open_card_follows_the_order_into_waiting() -> void:
	var h = await make_hud()
	var s: FakeSession = h["session"]
	var hud = h["hud"]
	feed(hud, s, [row(null)])
	var opened := pin_card(hud)
	check(opened != "" and not opened.contains(Words.REASONS["impossible"]["all_resting"]), "fixture: the card opens on a plain open order ('%s')" % opened)
	for why in ["all_resting", "no_store_room", "no_colonist_free"]:
		feed(hud, s, [row(why)])
		hud._place_card()
		var card: String = hud.card_state.text
		check(card.contains(Words.REASONS["impossible"][why]), "the open card follows the order to %s ('%s')" % [why, card])
	hud.queue_free()


# --- helpers ---------------------------------------------------------------------------------

func make_hud() -> Dictionary:
	var s := FakeSession.new()
	s.replies["summary"] = {"voxel_m": 0.125, "width": 512}
	s.replies["colony"] = {"designations": [], "colonists": []}
	var hud = HudScene.instantiate()
	root.add_child(hud)
	await process_frame
	hud.setup(s, FakeView.new())
	hud.set_active(true)
	hud.refresh()
	return {"session": s, "hud": hud}


## One read of `rows`: the colony reply lands, the marks are placed.
func feed(hud, s: FakeSession, rows: Array) -> void:
	s.replies["colony"] = {"designations": rows, "colonists": [{"id": 7, "at": [4.0, 0.5, 4.0]}]}
	hud.refresh()
	hud._place_marks()


func row(blocked, held := false) -> Dictionary:
	return {"id": ID, "kind": "fell", "status": "claimed" if held else "open", "by": 7 if held else null, "cells": 1,
		"blocked": blocked, "priority": 3, "at": [8.0, 0.5, 8.0], "not_delivered": null, "interrupted": null, "refused": []}


func mark() -> String:
	return "d%d" % ID


func mark_state(hud) -> String:
	var l = hud._glyphs.get(mark())
	return str(l.get_meta("state")) if l != null else "<no mark>"


func mark_text(hud) -> String:
	var l = hud._glyphs.get(mark())
	return l.text if l != null else "<no mark>"


## The hover tip with the pointer on the order's mark.
func hover(hud) -> String:
	var l: Label = hud._glyphs.get(mark())
	if l == null or not l.visible:
		return "<no visible mark>"
	hud.pointer = l.position + l.size * 0.5
	hud._update_hover()
	var text: String = hud.tip_label.text if hud.tip.visible else "<no tip>"
	hud.pointer = Vector2(-1, -1)
	hud._update_hover()
	return text


## The card's state line, pinned on the order.
func pin_card(hud) -> String:
	hud.pinned = ID
	hud._place_card()
	return hud.card_state.text if hud.card.visible else "<no card>"


func new_keys(hud, n: int) -> String:
	return str(hud.entries.slice(n).map(func(e): return "%s:%s" % [e["key"], e.get("reason", "")]))


func check(ok: bool, what: String) -> void:
	if ok:
		print("  ok   " + what)
	else:
		failures += 1
		push_error("FAIL " + what)
