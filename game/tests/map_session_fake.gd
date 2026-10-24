extends RefCounted
## Development-only map contract double. Nothing is written to disk; it cannot found
## a living world. advance() lets the fallback preview progress; tests drive complete().
## Checkpoint 2 (design/handoffs/map-editor-2-contract-2026-10-24.md §3): water, life and
## checks as the contract's fake behaviour; every number here is a stand-in, not the sim's.

var calls: Array = []
var saved := {}
var current := {}
var fail_next := ""
var lose_next := ""
var _state := {}
var _next := 0
var _pending := {}
var _replies := {}
## Check rows posted by the last background run (each tagged with the revisions it saw).
var _rows: Array = []
var _checks := {}
var _check_ticket := -1

## The fake's water and spring numbers (contract §3): Add water fills to this total.
const ADD_WATER_M3 := 100.0
const HOSE_M3_S := 0.5
const SPRING_SUPPLY_M3 := 50.0
const SPRING_RATE_M3_S := 0.01
const POPULATED := {"plants": 120, "animals": 24, "dens": 1, "cover": 30, "extras": 12}
const BUSY_OPS := ["add_water", "rebuild_water", "populate", "apply_life"]
const LABELS := {
	"add_water": ["Charging the stores", "Settling the water", "The opening pour"],
	"rebuild_water": ["Charging the stores", "Settling the water", "The opening pour"],
	"populate": ["Settling the water", "The opening shower", "Placing the founders", "Starting"],
	"apply_life": ["Placing the founders"],
}


func _init() -> void:
	_reset()


func _reset() -> void:
	_state = {"state": "none", "op": "", "progress": 0.0, "label": "", "error": "", "map": {}, "dirty": false,
		"revisions": {"t": 0, "w": 0, "p": 0, "water": 0}, "water": _dry_water(), "life": _no_life(),
		"checks": {"errors": 0, "expectations": 0, "removed": 0, "running": false, "progress": 0.0, "label": ""}}
	_rows = []
	_checks = {"quick": {"state": "idle", "as_of_tick": 0},
		"background": {"state": "idle", "run": 0, "progress": 0.0, "phase": "", "label": "", "error": ""}}
	_check_ticket = -1


func _dry_water() -> Dictionary:
	return {"stage": "dry", "running": false, "speed": 1.0, "tick": 0, "hose_m3_s": HOSE_M3_S,
		"books": {"total_m3": 0.0, "free_m3": 0.0, "pore_m3": 0.0, "aquifer_m3": 0.0, "reservoir_m3": 0.0,
			"atmosphere_m3": 0.0, "cloud_m3": 0.0, "authored_net_m3": 0.0, "expected_m3": 0.0, "residual_m3": 0.0,
			"displaced_out_m3": 0.0, "as_of_tick": 0, "last": null},
		"spring": null, "outlet": {"at": [0, 0, 0], "open": true},
		"inputs": {"water_table_head_m": 2.0, "lake_level_y": null, "raised_lakes": []}, "water_bin": "none"}


func _no_life() -> Dictionary:
	return {"mode": "none", "applied": false,
		"entries": {"plants": 0, "animals": 0, "dens": 0, "cover": 0, "extras": 0}, "refused": 0, "approximate": 0}


func query(what: String, _args) -> Dictionary:
	if what == "presets":
		var catalog: Dictionary = JSON.parse_string(FileAccess.get_file_as_string("res://data/catalog.json"))
		return {"terrain": catalog["terrain"]}
	return {}


func map_blank(spec: Dictionary) -> int:
	return _send("blank", [spec.duplicate(true)])


func map_generate(spec: Dictionary) -> int:
	return _send("generate", [spec.duplicate(true)])


func map_save(dir: String, name: String, thumb_png: PackedByteArray) -> int:
	return _send("save", [dir, name, thumb_png])


func map_load(dir: String) -> int:
	return _send("load", [dir])


func map_add_water(spec: Dictionary) -> int:
	var refusal := _refusal("add_water")
	if refusal == "" and _water()["stage"] != "dry":
		refusal = "map_wet: the map already has water; use Rebuild"
	if refusal != "":
		return _answer("add_water", [spec], {"error": refusal})
	return _send("add_water", [spec.duplicate(true)])


func map_rebuild_water() -> int:
	var refusal := _refusal("rebuild_water")
	if refusal == "" and _water()["stage"] == "dry":
		refusal = "map_dry: the map has no water to rebuild"
	if refusal != "":
		return _answer("rebuild_water", [], {"error": refusal})
	return _send("rebuild_water", [])


func map_populate(spec: Dictionary) -> int:
	var refusal := _refusal("populate")
	if refusal == "" and _water()["stage"] == "dry":
		refusal = "map_dry: add water before placing life"
	if refusal == "" and _entry_count() > 0 and not spec.get("replace", false):
		refusal = "map_populated: the map already has life; ask to replace it"
	if refusal != "":
		return _answer("populate", [spec], {"error": refusal})
	return _send("populate", [spec.duplicate(true)])


func map_life_apply() -> int:
	var refusal := _refusal("apply_life")
	if refusal != "":
		return _answer("apply_life", [], {"error": refusal})
	return _send("apply_life", [])


## Edits reply at the next "command point": here at once, through a ticket.
func map_edit(cmd: Dictionary) -> int:
	var op := str(cmd.get("op", ""))
	var reply := _edit(op, cmd)
	return _answer("edit", [cmd.duplicate(true)], reply)


func map_checks_run() -> int:
	if current.is_empty():
		return _answer("checks_run", [], {"error": "map_none: no map is open"})
	var bg: Dictionary = _checks["background"]
	bg["run"] = int(bg["run"]) + 1
	bg.merge({"state": "running", "progress": 0.0, "phase": "walk_route", "label": "Walk route", "error": "",
		"revisions": _revisions(), "tick": _water()["tick"]}, true)
	_check_ticket = _answer("checks_run", [], {"ok": true, "run": bg["run"]})
	_sync_checks()
	return _check_ticket


func map_checks_cancel() -> void:
	calls.append({"method": "checks_cancel", "args": []})
	var bg: Dictionary = _checks["background"]
	if bg["state"] == "running":
		bg["state"] = "cancelled"
		bg["label"] = ""
	_sync_checks()


func map_checks() -> Dictionary:
	var revs := _revisions()
	var rows: Array = []
	for row in _rows:
		var r: Dictionary = row.duplicate(true)
		r["current"] = r["revisions"] == revs
		rows.append(r)
	var bg: Dictionary = _checks["background"].duplicate(true)
	bg.erase("revisions")
	bg.erase("tick")
	return {"revisions": revs, "quick": _checks["quick"].duplicate(true), "background": bg, "rows": rows}


## The binding's cancel: the working map operation fails with map_cancelled.
func cancel() -> void:
	calls.append({"method": "cancel", "args": []})
	if _pending.is_empty():
		return
	var ticket: int = _pending["ticket"]
	_pending = {}
	if _water()["stage"] == "preparing":
		_water()["stage"] = "dry"
	_state.merge({"state": "failed", "progress": 0.0, "label": "", "error": "map_cancelled: cancelled"}, true)
	_replies[ticket] = {"state": "ready", "reply": {"error": "map_cancelled: cancelled"}}


func map_state() -> Dictionary:
	return _state.duplicate(true)


func map_info(dir: String) -> Dictionary:
	return saved.get(dir, {"error": "Map does not exist."}).duplicate(true)


func map_list(root: String) -> Array:
	calls.append({"method": "list", "args": [root]})
	var out: Array = []
	for dir in saved:
		if dir.get_base_dir() == root:
			out.append(map_info(dir))
	return out


func take_reply(ticket: int) -> Dictionary:
	if _replies.has(ticket):
		var answer: Dictionary = _replies[ticket]
		_replies.erase(ticket)
		return answer
	return {"state": "pending"} if _pending.get("ticket") == ticket else {"state": "lost", "why": "unknown"}


func _send(op: String, args: Array) -> int:
	_next += 1
	calls.append({"method": op, "args": args})
	_pending = {"ticket": _next, "op": op, "args": args}
	var label: String = LABELS[op][0] if LABELS.has(op) else "Preview · " + op
	_state.merge({"state": "working", "op": op, "progress": 0.0, "label": label, "error": ""}, true)
	if op in ["add_water", "rebuild_water"]:
		_water()["stage"] = "preparing"
		_water()["running"] = false
	return _next


## A reply ready at once (an edit, or a refusal before any work).
func _answer(op: String, args: Array, reply: Dictionary) -> int:
	_next += 1
	calls.append({"method": op, "args": args})
	_replies[_next] = {"state": "ready", "reply": reply}
	return _next


func _refusal(_op: String) -> String:
	if current.is_empty():
		return "map_none: no map is open"
	if not _pending.is_empty() and _pending["op"] in BUSY_OPS:
		return "map_busy: the map is busy"
	return ""


func advance(delta: float) -> void:
	var water := _water()
	if water["running"] and water["stage"] in ["live", "stale"]:
		water["tick"] = int(water["tick"]) + maxi(1, int(round(delta * 20.0 * float(water["speed"]))))
		water["books"]["as_of_tick"] = water["tick"]
		var spring = water["spring"]
		if spring is Dictionary and not spring["empty"]:
			spring["supply_left_m3"] = maxf(0.0, float(spring["supply_left_m3"]) - float(spring["rate_m3_s"]) * delta)
			if spring["supply_left_m3"] <= 0.0:
				spring["empty"] = true
				spring["stream_m3_s"] = 0.0
	var bg: Dictionary = _checks["background"]
	if bg["state"] == "running":
		bg["progress"] = minf(1.0, float(bg["progress"]) + delta * 2.0)
		bg["label"] = "Walk route" if bg["progress"] < 0.5 else "Founding faces"
		bg["phase"] = "walk_route" if bg["progress"] < 0.5 else "founding_faces"
		if bg["progress"] >= 1.0:
			_post_rows()
		_sync_checks()
	if _pending.is_empty():
		return
	_state["progress"] = minf(1.0, _state["progress"] + delta * 2.0)
	var labels: Array = LABELS.get(_pending["op"], [])
	if not labels.is_empty():
		_state["label"] = labels[mini(labels.size() - 1, int(_state["progress"] * labels.size()))]
	if _state["progress"] >= 1.0:
		complete()


## Finish the background check run at once (tests); advance() also gets there.
func finish_checks() -> void:
	if _checks["background"]["state"] == "running":
		_post_rows()
		_sync_checks()


func _post_rows() -> void:
	var bg: Dictionary = _checks["background"]
	var revs: Dictionary = bg["revisions"]
	var tick: int = bg["tick"]
	bg.merge({"state": "done", "progress": 1.0, "phase": "", "label": ""}, true)
	_rows = [
		{"id": "walk_route:0", "tier": "background", "check": "walk_route", "group": "errors",
			"message": "Preview row · no walk route joins the two lowlands", "revisions": revs, "as_of_tick": tick,
			"at": [40, 12, 30]},
		{"id": "acceptance:0", "tier": "background", "check": "acceptance", "group": "expectations",
			"message": "Preview row · acceptance skipped, no life is placed", "revisions": revs, "as_of_tick": tick},
		{"id": "removed_by_edit:0", "tier": "background", "check": "removed_by_edit", "group": "removed",
			"message": "Preview row · 3 plants removed by edits", "revisions": revs, "as_of_tick": tick},
	]


func _sync_checks() -> void:
	var counts := {"errors": 0, "expectations": 0, "removed": 0}
	for row in _rows:
		counts[row["group"]] += 1
	var bg: Dictionary = _checks["background"]
	_state["checks"] = {"errors": counts["errors"], "expectations": counts["expectations"], "removed": counts["removed"],
		"running": bg["state"] == "running", "progress": bg["progress"], "label": bg["label"]}


func complete() -> void:
	if _pending.is_empty():
		return
	var op: String = _pending["op"]
	var args: Array = _pending["args"]
	var error := fail_next
	var reply := {}
	var extra := {}
	if error == "":
		match op:
			"blank", "generate":
				current = _map(args[0], op)
				_install_new()
				_state["dirty"] = true
			"save":
				current["name"] = args[1]
				saved[args[0]] = current.duplicate(true)
				_state["dirty"] = false
			"load":
				if saved.has(args[0]):
					current = saved[args[0]].duplicate(true)
					_install_new()
					_state["dirty"] = false
				else:
					error = "Map does not exist."
			"add_water", "rebuild_water":
				var water := _water()
				var net: float = water["books"]["authored_net_m3"] if op == "rebuild_water" else 0.0
				var total: float = ADD_WATER_M3 + net
				water["stage"] = "live"
				water["water_bin"] = "rebuilt" if op == "rebuild_water" else "none"
				water["books"].merge({"total_m3": total, "free_m3": total * 0.4, "aquifer_m3": total * 0.6,
					"authored_net_m3": net, "expected_m3": total, "residual_m3": 0.0, "last": null}, true)
				_bump(["water"] if op == "rebuild_water" else ["w", "water"])
				_state["dirty"] = true
				extra = {"water": water.duplicate(true)}
				if op == "rebuild_water":
					extra["applied"] = {"added_m3": maxf(net, 0.0), "withdrawn_m3": maxf(-net, 0.0), "short_m3": 0.0}
			"populate":
				var life := _life()
				life["mode"] = "authored"
				life["applied"] = true
				life["entries"] = POPULATED.duplicate()
				life["refused"] = 0
				life["approximate"] = 0
				_bump(["p"])
				_state["dirty"] = true
				extra = {"placed": POPULATED.duplicate(), "life": life.duplicate(true)}
			"apply_life":
				_life()["applied"] = true
				extra = {"applied": _entry_count(), "refused": [], "approximate": 0}
	if _water()["stage"] == "preparing":
		_water()["stage"] = "dry"
	if error == "":
		reply = {"ok": true}
		if op in ["blank", "generate", "load", "save"]:
			reply["info" if op == "save" else "map"] = current.duplicate(true)
		reply.merge(extra, true)
	else:
		reply = {"error": error}
		if op == "populate":
			reply["refused"] = ["Preview refusal · no founding face for the Veilhound den"]
	_state.merge({"state": "ready" if error == "" else "failed", "progress": 1.0,
		"error": error, "map": current.duplicate(true)}, true)
	_replies[_pending["ticket"]] = {"state": "ready", "reply": reply} if lose_next == "" else {"state": "lost", "why": lose_next}
	_pending = {}
	fail_next = ""
	lose_next = ""


## A new map (blank, generate, load) is dry and lifeless, and every install bumps all revisions.
func _install_new() -> void:
	_state["water"] = _dry_water()
	_state["life"] = _no_life()
	_bump(["t", "w", "p", "water"])


func _edit(op: String, cmd: Dictionary) -> Dictionary:
	if current.is_empty():
		return {"error": "map_none: no map is open"}
	if op == "life_mode":
		var mode := str(cmd.get("mode", ""))
		if not mode in ["none", "automatic", "authored"]:
			return {"error": "map_mode: unknown mode " + mode}
		_life()["mode"] = mode
		_bump(["p"])
		return {"ok": true, "mode": mode}
	if not _pending.is_empty() and _pending["op"] in BUSY_OPS:
		return {"error": "map_busy: the map is busy"}
	var water := _water()
	var books: Dictionary = water["books"]
	var dry: bool = water["stage"] == "dry"
	match op:
		"hose", "drain":
			if dry:
				return {"error": "map_dry: add water first"}
			var volume := float(cmd.get("volume_m3", 0.0))
			if not is_finite(volume) or volume < 0.0:
				return {"error": "map_volume: the volume must be a finite amount, zero or more"}
			var before: float = books["total_m3"]
			var moved := volume if op == "hose" else minf(volume, before)
			var signed := moved if op == "hose" else -moved
			books["total_m3"] = before + signed
			books["free_m3"] = float(books["free_m3"]) + signed
			books["authored_net_m3"] = float(books["authored_net_m3"]) + signed
			books["expected_m3"] = books["total_m3"]
			books["last"] = {"action": op, "before_m3": before, "authored_m3": signed, "after_m3": books["total_m3"],
				"closed": true}
			_bump(["w", "water"])
			return {"ok": true, ("accepted_m3" if op == "hose" else "removed_m3"): moved, "books": books.duplicate(true)}
		"spring":
			if dry:
				return {"error": "map_dry: add water first"}
			var at = cmd.get("at")
			if at == null:
				water["spring"] = null
				_bump(["w", "water"])
				return {"ok": true, "spring": null}
			var supply := str(cmd.get("supply", water["spring"]["supply"] if water["spring"] is Dictionary else "aquifer"))
			if not supply in ["aquifer", "atmosphere", "core"]:
				return {"error": "map_supply: unknown supply " + supply}
			if supply == "core":
				return {"error": "map_supply: this map has no Core"}
			var old = water["spring"]
			var rate := float(cmd.get("rate_m3_s", old["rate_m3_s"] if old is Dictionary else SPRING_RATE_M3_S))
			var left: float = old["supply_left_m3"] if old is Dictionary and old["supply"] == supply else SPRING_SUPPLY_M3
			water["spring"] = {"at": at, "rate_m3_s": rate, "supply": supply, "supply_left_m3": left,
				"floor_head_m": 0.5, "seep_m3_s": 0.002, "stream_m3_s": rate if left > 0.0 else 0.0, "empty": left <= 0.0}
			_bump(["w", "water"])
			return {"ok": true, "spring": water["spring"].duplicate(true)}
		"outlet":
			water["outlet"]["open"] = bool(cmd.get("open", true))
			_bump(["w", "water"])
			return {"ok": true}
		"water_table", "lake_level", "raised_lake":
			var inputs: Dictionary = water["inputs"]
			if op == "water_table":
				inputs["water_table_head_m"] = float(cmd.get("head_m", 0.0))
			elif op == "lake_level":
				inputs["lake_level_y"] = cmd.get("y")
			elif cmd.get("action", "add") == "remove":
				inputs["raised_lakes"] = inputs["raised_lakes"].filter(func(l): return l["at"] != cmd.get("at"))
			else:
				if int(cmd.get("level_y", 0)) < 0:
					return {"error": "map_raised_lake: level"}
				inputs["raised_lakes"].append({"at": cmd.get("at"), "level_y": int(cmd.get("level_y", 0)),
					"sealed": bool(cmd.get("sealed", false)), "feed_m3_per_s": float(cmd.get("feed_m3_per_s", 0.0)),
					"valid": true, "why": ""})
			if water["stage"] == "live":
				water["stage"] = "stale"
			_bump(["w"])
			return {"ok": true, "stale": water["stage"] == "stale"}
		"water_run":
			if dry:
				return {"error": "map_dry: add water first"}
			water["running"] = bool(cmd.get("running", false))
			if cmd.has("speed"):
				water["speed"] = float(cmd["speed"])
			return {"ok": true}
		"water_step":
			if dry:
				return {"error": "map_dry: add water first"}
			water["tick"] = int(water["tick"]) + int(cmd.get("ticks", 1))
			books["as_of_tick"] = water["tick"]
			return {"ok": true}
	return {"error": "map_op: unknown edit " + op}


func _bump(keys: Array) -> void:
	for key in keys:
		_state["revisions"][key] = int(_state["revisions"][key]) + 1


func _revisions() -> Dictionary:
	return _state["revisions"].duplicate()


func _water() -> Dictionary:
	return _state["water"]


func _life() -> Dictionary:
	return _state["life"]


func _entry_count() -> int:
	var n := 0
	for key in _state["life"]["entries"]:
		n += int(_state["life"]["entries"][key])
	return n


func _map(spec: Dictionary, op: String) -> Dictionary:
	var catalog: Dictionary = JSON.parse_string(FileAccess.get_file_as_string("res://data/catalog.json"))
	var choices: Array = catalog["sizes"].filter(func(s): return s["id"] == spec["size"])
	var dims: Array = choices[0]["size"]
	return {"name": "", "size": spec["size"], "width": dims[0], "height": dims[1], "depth": dims[2],
		"voxel_m": 0.125, "topology": "torus" if spec["size"] == "w512" else "ring",
		"provenance": {"generator": "flat" if op == "blank" else spec["preset"], "seed": str(spec.get("seed", ""))}}


func close() -> void:
	for ticket in _replies:
		_replies[ticket] = {"state": "lost", "why": "closed"}
	if not _pending.is_empty():
		_replies[_pending["ticket"]] = {"state": "lost", "why": "closed"}
	_pending = {}
	current = {}
	_reset()
