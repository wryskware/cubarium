extends RefCounted
## MENU-TABS: a fake shell and session for the tabbed page's Populations and Colonists tabs,
## filled with round 5's sample (design/ui/round5/index.html: Colonists page A's 18 colonists,
## Populations D's counts) in the shapes the real queries answer (`colony`, `populations`,
## `counts`, `guide`, `clock`). Used by tests/menu_tabs_test.gd and tests/menu_tabs_shots.gd.

const DAY_S := 86400.0
const TICK_HZ := 20.0
## Day 3, 14:20 (the mockup's clock), the world begun at day 1 00:00.
const NOW_S := 2.0 * 86400.0 + (14.0 + 20.0 / 60.0) * 3600.0
const STEP_S := 300.0

## The mockup's colonists: id, job, phase, hunger, rest, fear (of 6), mark.
const C18 := [[418, "fell", "travel", 4, 5, 1, ""], [419, "haul", "deliver", 3, 2, 0, ""],
	[420, "hunt", "travel", 2, 3, 2, ""], [421, "sleep", "sleeping", 5, 1, 0, "x"],
	[422, "gather", "walk_to", 4, 4, 3, "||"], [423, "dig", "waiting", 3, 5, 0, "!"],
	[424, "build", "working", 2, 4, 0, ""], [425, "haul", "walk_to", 3, 3, 0, ""],
	[426, "eat", "eating", 5, 4, 0, ""], [427, "gather", "working", 5, 3, 1, "x"],
	[428, "butcher", "working", 3, 4, 0, ""], [429, "idle", "", 2, 5, 0, ""],
	[430, "fell", "working", 3, 3, 1, ""], [431, "relieve", "walk_to", 2, 4, 0, ""],
	[432, "dig", "", 4, 2, 0, ""], [433, "sleep", "sleeping", 3, 1, 0, ""],
	[434, "hunt", "muster", 2, 4, 2, ""], [435, "haul", "deliver", 4, 3, 0, ""]]
## Orders held (id -> [kind, order id]) and loads carried (id -> [item, items]).
const ORDERS := {418: ["fell", 51], 419: ["haul", 61], 420: ["hunt", 57], 423: ["dig", 48],
	424: ["build", 63], 425: ["haul", 62], 428: ["butcher", 59], 430: ["fell", 51], 432: ["dig", 49], 435: ["haul", 64]}
const CARRY := {419: ["wood", 3.0], 425: ["spoil", 2.0], 426: ["meal", 1.0], 428: ["meat", 4.0], 432: ["spoil", 1.0], 435: ["stone", 2.0]}

## Populations D's counts now (the field guide's species; plants the mockup didn't name get
## counts of their own). Lanternjaw: 5 adults and 2 juveniles.
const COUNTS := {"lanternjaw": 7, "chorister": 4, "frondgrazer": 42, "littershredder": 118, "bellwing": 23,
	"loftstrider": 3, "capgnawer": 31, "ripple-snail": 56, "seedporter": 19, "colonist": 18,
	"bloomcrown": 212, "umbrellafrond": 64, "springturf": 640, "stonecushion": 120, "velvetpad": 300,
	"glowcap": 73, "vaulttree": 146, "lanternberry": 88, "siphonreed": 45, "latticevine": 30}
const ANIMALS := ["lanternjaw", "chorister", "frondgrazer", "littershredder", "bellwing", "loftstrider",
	"capgnawer", "ripple-snail", "seedporter", "colonist"]
const PLANTS := ["bloomcrown", "umbrellafrond", "springturf", "stonecushion", "velvetpad", "glowcap",
	"vaulttree", "lanternberry", "siphonreed"]


class FakeSession:
	extends RefCounted
	var replies := {}
	var generation := 1
	var asked := {}
	## Every `counts` read's arguments, oldest first, and the samples each reply carried.
	var counts_reads: Array = []
	var _next := 0
	var _answers := {}
	func status() -> Dictionary:
		return {"generation": generation, "paused": false, "running": true}
	func query(name: String, args) -> Variant:
		asked[name] = int(asked.get(name, 0)) + 1
		if name == "counts":
			# As the session answers it: after tick `since` and simulated second `after_s`, the
			# oldest `limit`, `more` when some were left, `newest_s` the newest sample's time.
			var all: Dictionary = replies["counts"].duplicate(true)
			var held: Array = all["samples"]
			var a: Dictionary = args if args is Dictionary else {}
			var after: Array = held.filter(func(s): return _after(s, a))
			var limit: int = int(a.get("limit", after.size()))
			all["samples"] = after.slice(0, limit)
			all["more"] = after.size() > limit
			all["newest_s"] = float(held[-1]["sim_s"]) if not held.is_empty() else null
			counts_reads.append({"args": a.duplicate(), "samples": all["samples"].size()})
			return all
		return replies.get(name, {"error": "unknown"})
	static func _after(s: Dictionary, a: Dictionary) -> bool:
		return (not a.has("since") or int(s["tick"]) > int(a["since"])) and (not a.has("after_s") or float(s["sim_s"]) > float(a["after_s"]))
	func query_send(name: String, args) -> int:
		_next += 1
		_answers[_next] = {"state": "ready", "reply": query(name, args)}
		return _next
	func take_reply(ticket: int) -> Dictionary:
		var a: Dictionary = _answers.get(ticket, {"state": "lost", "why": "unknown"})
		_answers.erase(ticket)
		return a


## The colony HUD's part the Colonists tab reads: its log.
class FakeHud:
	extends Node
	signal colonists_page_requested(id: int)
	var entries: Array = []


class FakeShell:
	extends Node
	var session
	var colony
	var world := true
	var colonists := true
	## What the Settings tab reads from the shell.
	var settings := ConfigFile.new()
	func current_fine_enabled() -> bool:
		return true
	func has_world() -> bool:
		return world
	func colony_mode() -> bool:
		return world and colonists
	func current_motion() -> Dictionary:
		return {"movement": "smooth", "subpixel": true}


static func shell() -> FakeShell:
	var s := FakeShell.new()
	s.session = FakeSession.new()
	s.colony = FakeHud.new()
	s.add_child(s.colony)
	fill(s.session.replies)
	s.colony.entries = [
		{"key": "interrupted", "colonist": 419, "kind": "haul", "reason": "ate", "time": "05:12"},
		{"key": "relieved_latrine", "colonist": 419, "time": "05:51"},
		{"key": "taken", "colonist": 420, "kind": "hunt", "time": "05:58"},
		{"key": "taken", "colonist": 419, "kind": "haul", "time": "06:02"},
	]
	return s


static func tick_at(sim_s: float) -> int:
	return int(round(sim_s * TICK_HZ))


static func fill(r: Dictionary) -> void:
	r["clock"] = {"tick": tick_at(NOW_S), "sim_elapsed_s": NOW_S, "day": 3, "hour": 14.0 + 20.0 / 60.0,
		"day_length_s": DAY_S}
	r["colony"] = colony()
	r["populations"] = populations()
	r["counts"] = counts()
	r["guide"] = {"animals": [
		{"name": "chorister", "prey": [{"name": "lanternjaw", "when": null}, {"name": "frondgrazer", "when": null}], "diet": []},
		{"name": "lanternjaw", "prey": [{"name": "littershredder", "when": null}], "diet": [{"food": "carrion", "sources": []}]},
		{"name": "frondgrazer", "prey": [], "diet": [{"food": "foliage", "sources": ["springturf"]}]}],
		"plants": [{"name": "springturf", "eaten_by": ["frondgrazer"]}, {"name": "bloomcrown", "eaten_by": []}]}


static func colony() -> Dictionary:
	var colonists := []
	var designations := []
	for c in C18:
		var id: int = c[0]
		var row := {"id": id, "job": c[1], "phase": c[2], "hunger": c[3] / 6.0, "rest": c[4] / 6.0,
			"fear": c[5] / 6.0, "at": [0, 0, 0], "blocked": null, "interrupted": null, "refused": [],
			"carry": null, "relieve": 0.2, "relieved": null}
		if CARRY.has(id):
			row["carry"] = {"id": id * 10, "item": CARRY[id][0], "items": CARRY[id][1]}
		match id:
			421: row["refused"] = [{"designation": 54, "by": 421, "why": "danger", "since": 10, "last": 20}]
			427: row["refused"] = [{"designation": 54, "by": 427, "why": "hunger", "since": 10, "last": 21}]
			422: row["interrupted"] = {"designation": 52, "by": 422, "cause": "fled", "since": 30}
			423: row["blocked"] = "flooded"
			419: row["relieved"] = {"how": "latrine", "tick": tick_at(NOW_S - (14.0 + 20.0 / 60.0 - 5.85) * 3600.0)}
		colonists.append(row)
	var seen := {}
	for id in ORDERS:
		var o: Array = ORDERS[id]
		if seen.has(o[1]):
			continue
		seen[o[1]] = true
		designations.append({"id": o[1], "kind": o[0], "status": "claimed", "by": id, "cells": 4, "priority": 3,
			"blocked": null, "refused": [], "interrupted": null, "not_delivered": null, "at": [0, 0, 0]})
	designations.append({"id": 54, "kind": "hunt", "status": "open", "by": null, "cells": 1, "priority": 3,
		"blocked": null, "refused": [], "interrupted": null, "not_delivered": null, "at": [0, 0, 0]})
	designations.append({"id": 52, "kind": "gather", "status": "open", "by": null, "cells": 3, "priority": 3,
		"blocked": null, "refused": [], "interrupted": null, "not_delivered": null, "at": [0, 0, 0]})
	return {"orders": {"levels": 5, "normal": 3}, "colonists": colonists, "designations": designations,
		"stores": [], "loose": [], "backlog": {"ops": 0, "next_flush_tick": 0}}


static func populations() -> Dictionary:
	var animals := []
	for id in ANIMALS:
		var n: int = COUNTS[id]
		var young := 2 if id == "lanternjaw" else n / 4
		animals.append({"species": id, "adults": n - young, "juveniles": young, "pups": 0, "riders": 0, "alive": n})
	var plants := []
	for id in PLANTS:
		plants.append({"species": id, "stands": COUNTS[id], "stages": []})
	return {"animals": animals, "plants": plants, "vines": {"vines": COUNTS["latticevine"], "faces": 90}}


## Each species' count every five game minutes since day 1 00:00, wandering around its count
## now and ending on it (round 5's `series`: a seeded walk).
static func counts() -> Dictionary:
	var species: Array = ANIMALS + PLANTS + ["latticevine"]
	var n := int(NOW_S / STEP_S) + 1
	var series := []
	for k in species.size():
		var base := float(COUNTS[species[k]])
		var v := base
		var s := 3 + k * 13
		var out := PackedFloat32Array()
		out.resize(n)
		for i in n:
			s = (s * 9301 + 49297) % 233280
			v += (s / 233280.0 - 0.5) * maxf(base * 0.05, 0.6)
			v = clampf(v, base * 0.4, base * 1.6)
			out[n - 1 - i] = v
		out[n - 1] = base
		series.append(out)
	var samples := []
	for i in n:
		var counts := []
		for k in species.size():
			counts.append(int(round(series[k][i])))
		samples.append({"tick": tick_at(i * STEP_S), "sim_s": i * STEP_S, "counts": counts})
	return {"step_s": STEP_S, "day_length_s": DAY_S, "span_days": 10.0, "species": species, "samples": samples,
		"today": {"day": 3, "born": {"lanternjaw": 3, "littershredder": 9},
			"died": {"lanternjaw": {"aged": 1, "starved": 1}, "littershredder": {"killed_by_lanternjaw": 4}},
			"kills": {"lanternjaw": {"littershredder": 4}}, "meals": {"lanternjaw": {"carrion": 0.8}, "frondgrazer": {"foliage": 3.0}}}}
