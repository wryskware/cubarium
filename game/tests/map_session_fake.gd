extends RefCounted
## Development-only map contract double. Nothing is written to disk; it cannot found
## a living world. advance() lets the fallback preview progress; tests drive complete().
## Checkpoint 2 (design/handoffs/map-editor-2-contract-2026-10-24.md §3): water, life and
## checks as the contract's fake behaviour; every number here is a stand-in, not the sim's.
## Checkpoint 3 (design/handoffs/map-editor-3-contract-2026-10-24.md §6): sculpt, paint and
## cover strokes whose replies wait for advance(), fake undo transactions (chunked when
## `big`), hand placement by editor ID, dens, Fill around, the heightmap and the catalog.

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
## Checkpoint 3 test hooks: replies of sculpt/paint/life_cover held for this many extra
## advances; the next pushed transaction runs as a chunked undo; the next den gets an
## expectation row; keep at most this many transactions (0: no limit, the fake's budget).
var lag_steps := 0
## The frame reads' double (review 2026-11-26, finding 5): while `busy` (the sim's command
## point holding the editor) map_state_try, map_checks_try, map_heightmap_try and
## map_life_entries_try give nothing, as the binding's do. Each read counts, so a test can see
## which ones a frame makes.
var busy := false
var reads := {"map_state": 0, "map_checks": 0, "map_state_try": 0, "map_checks_try": 0,
	"map_heightmap": 0, "map_heightmap_try": 0, "map_life_entries": 0, "map_life_entries_try": 0}
## The heightmap trails t (the command point has not rebuilt it yet): while set, the
## heightmap reads give the one last made, with its own t.
var heights_stale := false
## Try reads that find the editor held although `busy` is off: the command point took it
## between two reads of one frame (after the state read saw t or p move).
var held_reads: Array = []
var _heights := {}
var big_next := false
var den_expect_next := false
var undo_keep := 0
## The fake heightmap's side (contract: 8) and shape ("ramp": top = x + z; "hills" for pictures).
var heights_size := 8
var heights_shape := "ramp"
## Op rows (posted by edits, kept by id) beside the background run's rows.
var _op_rows: Array = []
## Population entries by editor ID: {id, kind, code, display, face, stage, pack, placed, refused, runtime}.
var _entries: Array = []
var _next_id := 1
var _placements := 0
## Undo: closed transactions, redo, the open stroke's transaction ({} none), why history was cleared.
var _undo: Array = []
var _redo: Array = []
var _open := {}
var _next_txn := 1
var _trimmed := 0
var _cleared_why := ""
## Sculpt/paint/cover replies waiting for advance(): {ticket, cmd, lag}.
var _held: Array = []
## A chunked undo or redo at work: {ticket, txn, redo, progress} ({} none).
var _undo_work := {}

## The fake's water and spring numbers (contract §3): Add water fills to this total.
const ADD_WATER_M3 := 100.0
const HOSE_M3_S := 0.5
const SPRING_SUPPLY_M3 := 50.0
const SPRING_RATE_M3_S := 0.01
const POPULATED := {"plants": 120, "animals": 24, "dens": 1, "cover": 30, "extras": 12}
const BUSY_OPS := ["add_water", "rebuild_water", "populate", "apply_life"]
## The fake's limits (contract §2.1's starting values; the UI reads them from map_state).
const LIMITS := {"radius_max": 16, "strength_cells_s": 4.0, "paint_depth_max": 8, "max_columns_per_step": 4096}
const KINDS := ["raise", "lower", "flatten", "smooth"]
## The catalog: the pack predator's code here is a placeholder, never its real identifier.
const CATALOG := {
	"lineages": [
		{"code": "fake_pack_lineage", "display": "Veilhound", "stages": ["adult", "juvenile"], "pack": true, "flyer": false},
		{"code": "frondgrazer", "display": "Frondgrazer", "stages": ["adult", "juvenile"], "pack": false, "flyer": false},
		{"code": "bellwing", "display": "Bellwing", "stages": ["adult"], "pack": false, "flyer": true}],
	"species": [
		{"code": "springturf", "display": "Springturf", "stages": ["seedling", "mature"]},
		{"code": "spiretree", "display": "Spiretree", "stages": ["sapling", "mature"]}]}
const ENTRY_KEYS := {"plant": "plants", "animal": "animals", "den": "dens", "cover": "cover", "extra": "extras"}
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
		"checks": {"errors": 0, "expectations": 0, "removed": 0, "running": false, "progress": 0.0, "label": ""},
		"sculpt": {"brush_water": "live", "carry_life": false, "stroke": null, "faded_m3": 0.0, "limits": LIMITS.duplicate()},
		"undo": {}, "heights_t": 0}
	_rows = []
	_op_rows = []
	_heights = {}
	_entries = []
	_placements = 0
	_undo = []
	_redo = []
	_open = {}
	_trimmed = 0
	_cleared_why = ""
	_held = []
	_undo_work = {}
	_sync_undo()
	_checks = {"quick": {"state": "idle", "as_of_tick": 0},
		"background": {"state": "idle", "run": 0, "progress": 0.0, "phase": "", "label": "", "error": ""}}
	_check_ticket = -1


func _dry_water() -> Dictionary:
	return {"stage": "dry", "running": false, "speed": 1.0, "tick": 0, "hose_m3_s": HOSE_M3_S,
		"books": {"total_m3": 0.0, "free_m3": 0.0, "pore_m3": 0.0, "aquifer_m3": 0.0, "reservoir_m3": 0.0,
			"atmosphere_m3": 0.0, "cloud_m3": 0.0, "authored_net_m3": 0.0, "expected_m3": 0.0, "residual_m3": 0.0,
			"displaced_out_m3": 0.0, "as_of_tick": 0, "last": null},
		"spring": null, "outlet": {"at": [0, 0, 0], "open": true},
		"inputs": {"water_table_head_m": 2.0, "lake_level_y": null, "raised_lakes": []}, "water_bin": "none",
		"stale_why": []}


func _no_life() -> Dictionary:
	return {"mode": "none", "applied": false,
		"entries": {"plants": 0, "animals": 0, "dens": 0, "cover": 0, "extras": 0}, "refused": 0, "approximate": 0,
		"dens": [], "fill_ready": false, "route_cache": {"state": "none", "as_of_tick": 0}}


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
	if refusal == "" and _entry_count() > 0 and not spec.get("replace", false) and not spec.get("fill", false):
		refusal = "map_populated: the map already has life; Fill around keeps it, Replace replaces it"
	if refusal != "":
		return _answer("populate", [spec], {"error": refusal})
	return _send("populate", [spec.duplicate(true)])


func map_life_apply() -> int:
	var refusal := _refusal("apply_life")
	if refusal != "":
		return _answer("apply_life", [], {"error": refusal})
	return _send("apply_life", [])


## Edits reply at the next "command point": here at once, through a ticket.
## Checkpoint 3: sculpt, paint and life_cover replies stay pending until the next advance()
## (lag_steps more); undo and redo of a `big` transaction run as a working operation.
func map_edit(cmd: Dictionary) -> int:
	var op := str(cmd.get("op", ""))
	if op in ["sculpt", "paint", "life_cover"]:
		_next += 1
		calls.append({"method": "edit", "args": [cmd.duplicate(true)]})
		_held.append({"ticket": _next, "cmd": cmd.duplicate(true), "lag": lag_steps})
		return _next
	if op in ["undo", "redo"]:
		var reply := _undo_op(op == "redo")
		if reply.has("_work"):
			_next += 1
			calls.append({"method": "edit", "args": [cmd.duplicate(true)]})
			_undo_work = {"ticket": _next, "txn": reply["_work"], "redo": op == "redo", "progress": 0.0}
			_state.merge({"state": "working", "op": op, "progress": 0.0, "label": "Undoing" if op == "undo" else "Redoing",
				"error": "", "committing": true}, true)
			_sync_undo()
			return _next
		return _answer("edit", [cmd.duplicate(true)], reply)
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
	reads["map_checks"] += 1
	return _checks_value()


func map_checks_try() -> Dictionary:
	reads["map_checks_try"] += 1
	return {} if busy else _checks_value()


func _checks_value() -> Dictionary:
	var revs := _revisions()
	var rows: Array = []
	for row in _rows + _op_rows:
		var r: Dictionary = row.duplicate(true)
		r["current"] = r["revisions"] == revs
		rows.append(r)
	var bg: Dictionary = _checks["background"].duplicate(true)
	bg.erase("revisions")
	bg.erase("tick")
	return {"revisions": revs, "quick": _checks["quick"].duplicate(true), "background": bg, "rows": rows}


## The binding's cancel: the working map operation fails with map_cancelled. A chunked
## undo is committing from its start, so cancel() leaves it running (contract §3.5).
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
	reads["map_state"] += 1
	return _state_value()


func map_state_try() -> Dictionary:
	reads["map_state_try"] += 1
	return {} if busy else _state_value()


## checks.rev moves whenever what map_checks() reports does (here: a hash of it).
func _state_value() -> Dictionary:
	var s := _state.duplicate(true)
	s["checks"]["rev"] = hash(_checks_value())
	return s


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
	if _held.any(func(h): return h["ticket"] == ticket) or _undo_work.get("ticket") == ticket:
		return {"state": "pending"}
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
	if not _undo_work.is_empty():
		return "map_busy: an undo is working"
	return ""


func advance(delta: float) -> void:
	_release_held()
	if not _undo_work.is_empty():
		_undo_work["progress"] = minf(1.0, float(_undo_work["progress"]) + delta * 2.0)
		_state["progress"] = _undo_work["progress"]
		if _undo_work["progress"] >= 1.0:
			finish_undo()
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
	for row in _rows + _op_rows:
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
				_clear_history("Blank" if op == "blank" else "Generate")
				_state["dirty"] = true
			"save":
				current["name"] = args[1]
				saved[args[0]] = current.duplicate(true)
				_state["dirty"] = false
			"load":
				if saved.has(args[0]):
					current = saved[args[0]].duplicate(true)
					_install_new()
					_clear_history("Load")
					_state["dirty"] = false
				else:
					error = "Map does not exist."
			"add_water", "rebuild_water":
				var water := _water()
				var net: float = water["books"]["authored_net_m3"] if op == "rebuild_water" else 0.0
				var total: float = ADD_WATER_M3 + net
				water["stage"] = "live"
				water["stale_why"] = []
				_state["sculpt"]["faded_m3"] = 0.0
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
				if not args[0].get("fill", false):
					_entries = []
				_populate_entries()
				life["approximate"] = 0
				_bump(["p"])
				_clear_history("Populate")
				_sync_life()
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
	_state["sculpt"]["faded_m3"] = 0.0
	_entries = []
	_op_rows = []
	_sync_checks()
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
	if not _undo_work.is_empty():
		return {"error": "map_busy: an undo is working"}
	var water := _water()
	var books: Dictionary = water["books"]
	var dry: bool = water["stage"] == "dry"
	if op.begins_with("life_") and dry:
		return {"error": "map_dry: add water before placing life"}
	match op:
		"stroke_end":
			if not _open.is_empty() and int(_open["stroke"]) == int(cmd.get("stroke", -1)):
				return {"ok": true, "txn": _close_open()}
			return {"ok": true, "txn": null}
		"brush_water":
			var mode := str(cmd.get("mode", ""))
			if not mode in ["live", "fade"]:
				return {"error": "map_brush: unknown brush water mode " + mode}
			_state["sculpt"]["brush_water"] = mode
			return {"ok": true, "mode": mode}
		"life_place":
			return _life_place(cmd)
		"life_den":
			return _life_den(cmd)
		"life_remove":
			return _life_remove(cmd)
		"life_move":
			return _life_move(cmd)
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
			if water["stage"] == "stale" and not "inputs" in water["stale_why"]:
				water["stale_why"].append("inputs")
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
	# A preset with its own extent (the stacked square) is generated at it.
	for t in catalog["terrain"]:
		if op != "blank" and t["name"] == spec.get("preset", "") and t.has("size"):
			dims = t["size"]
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


# --- Checkpoint 3 (map-editor-3 contract §6) ------------------------------------------------

func map_heightmap() -> Dictionary:
	reads["map_heightmap"] += 1
	calls.append({"method": "heightmap", "args": []})
	return _heightmap()


func map_heightmap_try() -> Dictionary:
	reads["map_heightmap_try"] += 1
	calls.append({"method": "heightmap", "args": []})
	return {} if busy or "map_heightmap_try" in held_reads else _heightmap()


## The heightmap at t, made again unless `heights_stale` holds the last one.
func _heightmap() -> Dictionary:
	if heights_stale and not _heights.is_empty():
		return _heights.duplicate()
	var n := heights_size
	var top := PackedByteArray()
	top.resize(n * n * 2)
	for z in n:
		for x in n:
			var h := x + z
			if heights_shape == "hills":
				h = int(24.0 + 10.0 * sin(x * 0.11) * cos(z * 0.07) + 6.0 * sin((x + z) * 0.05) + 0.03 * float(x + z))
			top.encode_u16(2 * (z * n + x), h)
	_state["heights_t"] = _state["revisions"]["t"]
	_heights = {"t": _state["revisions"]["t"], "width": n, "depth": n, "height": 64, "top": top}
	return _heights.duplicate()


func map_life_catalog() -> Dictionary:
	calls.append({"method": "life_catalog", "args": []})
	return CATALOG.duplicate(true)


## Pages the fake entries by id: {kind?, offset?, limit?} → {total, entries}.
func map_life_entries(filter: Dictionary) -> Dictionary:
	reads["map_life_entries"] += 1
	return _life_entries(filter)


func map_life_entries_try(filter: Dictionary) -> Dictionary:
	reads["map_life_entries_try"] += 1
	if busy or "map_life_entries_try" in held_reads:
		calls.append({"method": "life_entries_try", "args": [filter.duplicate(true)]})
		return {}
	return _life_entries(filter)


func _life_entries(filter: Dictionary) -> Dictionary:
	calls.append({"method": "life_entries", "args": [filter.duplicate(true)]})
	var kind := str(filter.get("kind", ""))
	var listed: Array = _entries.filter(func(e): return kind == "" or e["kind"] == kind)
	var offset := maxi(0, int(filter.get("offset", 0)))
	var limit := maxi(0, int(filter.get("limit", 50)))
	var out: Array = []
	for e in listed.slice(offset, offset + limit):
		out.append(_public(e))
	return {"total": listed.size(), "entries": out}


## free_pick() as is: a fake runtime animal or stand id → its entry, else an entry on the face.
func map_life_pick(pick: Dictionary) -> Dictionary:
	calls.append({"method": "life_pick", "args": [pick.duplicate(true)]})
	var rid := int(pick.get("animal", -1))
	if rid < 0:
		rid = int(pick.get("stand", -1))
	for e in _entries:
		if rid >= 0 and e.get("runtime", -1) == rid:
			return _brief(e)
	var cell = pick.get("cell")
	if cell == null or pick.get("sky", false):
		return {}
	var at := [int(cell.x), int(cell.y), int(cell.z)] if cell is Vector3i else [int(cell[0]), int(cell[1]), int(cell[2])]
	for e in _entries:
		if e["face"] == at:
			return _brief(e)
	return {}


## Tests: mark an entry refused with a reason, as a re-apply on brushed ground would.
func refuse_entry(id: int, reason: String) -> void:
	var e := _find(id)
	if not e.is_empty():
		e["placed"] = false
		e["refused"] = reason
		e.erase("runtime")
		_bump(["p"])
		_sync_life()


## Finish a chunked undo or redo at once (tests); advance() also gets there.
func finish_undo() -> void:
	if _undo_work.is_empty():
		return
	var work := _undo_work
	_undo_work = {}
	var reply := _apply_txn(work["txn"], work["redo"])
	_state.merge({"state": "ready", "op": "redo" if work["redo"] else "undo", "progress": 1.0, "label": "",
		"committing": false}, true)
	_replies[work["ticket"]] = {"state": "ready", "reply": reply}
	_sync_undo()


func _release_held() -> void:
	var keep: Array = []
	var due: Array = []
	for h in _held:
		if int(h["lag"]) <= 0:
			due.append(h)
		else:
			h["lag"] = int(h["lag"]) - 1
			keep.append(h)
	_held = keep
	for h in due:
		_replies[h["ticket"]] = {"state": "ready", "reply": _stroke_step(h["cmd"])}


## One sculpt, paint or cover step at the fake's command point (contract §1.2, §6).
func _stroke_step(cmd: Dictionary) -> Dictionary:
	if current.is_empty():
		return {"error": "map_none: no map is open"}
	if (not _pending.is_empty() and _pending["op"] in BUSY_OPS) or not _undo_work.is_empty():
		return {"error": "map_busy: the map is busy"}
	var op := str(cmd.get("op", ""))
	var water := _water()
	var wet: bool = water["stage"] in ["live", "stale"]
	if op == "life_cover" and not wet:
		return {"error": "map_dry: add water before placing life"}
	if op == "sculpt" and not str(cmd.get("kind", "")) in KINDS:
		return {"error": "map_brush: unknown kind " + str(cmd.get("kind", ""))}
	if op == "paint":
		if not str(cmd.get("material", "")) in ["soil", "rock"]:
			return {"error": "map_brush: unknown material " + str(cmd.get("material", ""))}
		var depth := int(cmd.get("depth", 0))
		if depth < 1 or depth > int(LIMITS["paint_depth_max"]):
			return {"error": "map_brush: depth %d is outside 1..%d" % [depth, LIMITS["paint_depth_max"]]}
	var radius := int(cmd.get("radius", -1))
	if radius < 0:
		return {"error": "map_brush: radius"}
	if radius > int(LIMITS["radius_max"]):
		return {"error": "map_brush_size: radius %d is above %d" % [radius, LIMITS["radius_max"]]}
	var samples: Array = cmd.get("samples", [])
	if samples.is_empty():
		return {"error": "map_brush: no sample inside the world"}
	var stroke := int(cmd.get("stroke", 0))
	if not _open.is_empty() and int(_open["stroke"]) != stroke:
		_close_open()
	var label: String = str(cmd.get("kind")) if op == "sculpt" else ("paint " + str(cmd.get("material"))
		if op == "paint" else ("clear cover" if cmd.get("clear", false) else "cover"))
	if _open.is_empty():
		_open = {"id": _next_txn, "label": label, "stroke": stroke, "terrain": op != "life_cover", "removed": [],
			"added": [], "moved": [], "steps": 0, "cells": 0, "cover_id": -1}
		_next_txn += 1
	_open["steps"] = int(_open["steps"]) + 1
	var columns := maxi(1, int(round(PI * radius * radius)))
	var reply := {"ok": true, "stroke": stroke, "step": _open["steps"], "txn": _open["id"]}
	var rows: Array = []
	if op == "life_cover":
		var painted := 0
		var cleared := 0
		if cmd.get("clear", false):
			for e in _entries.filter(func(e): return e["kind"] == "cover" and _hit(e, samples, radius)):
				_entries.erase(e)
				_open["removed"].append(e)
				cleared += 1
		else:
			painted = columns
			if int(_open["cover_id"]) < 0:
				var e := _new_entry("cover", str(cmd.get("code", "springturf")), _cell_of(samples[0]))
				_open["cover_id"] = e["id"]
				_open["added"].append(e)
		_bump(["p"])
		reply.merge({"painted": painted, "cleared": cleared, "refused": 0})
	else:
		_open["cells"] = int(_open["cells"]) + columns
		_bump(["t"])
		var removed: Array = []
		for e in _entries.filter(func(e): return e["kind"] != "den" and _hit(e, samples, radius)):
			_entries.erase(e)
			_open["removed"].append(e)
			removed.append({"id": e["id"], "kind": e["kind"], "code": e["code"], "display": e["display"], "at": e["face"]})
		if not removed.is_empty():
			_bump(["p"])
			var n: int = _open["removed"].size()
			rows.append(_post({"id": "removed_by_edit:txn%d" % _open["id"], "check": "removed_by_edit", "group": "removed",
				"message": "Preview row · the %s stroke removed %d entr%s" % [label, n, "y" if n == 1 else "ies"],
				"at": removed[0]["at"]}))
		var faded := 0.0
		var mode: String = _state["sculpt"]["brush_water"]
		if mode == "fade" and wet:
			faded = 1.0
			_state["sculpt"]["faded_m3"] = float(_state["sculpt"]["faded_m3"]) + faded
			water["stage"] = "stale"
			if not "faded" in water["stale_why"]:
				water["stale_why"].append("faded")
			_bump(["water"])
			rows.append(_post({"id": "water_faded", "check": "water_faded", "group": "expectations",
				"message": "brushes faded %.1f m³ of water; Rebuild water to restore it" % _state["sculpt"]["faded_m3"]}))
		reply.merge({"changed": {"cells": columns, "columns": columns},
			"skipped": {"built": 0, "bedrock": 0, "ceiling": 0, "floor": 0}, "removed": removed, "carried": [],
			"water": {"mode": mode, "wet_cells": 0, "faded_m3": faded, "displaced_m3": 0.0, "last": null}})
	reply["rows"] = rows
	_state["sculpt"]["stroke"] = {"id": stroke, "kind": label, "steps": _open["steps"], "cells_changed": _open["cells"]}
	if cmd.get("end", false):
		_close_open()
	_state["dirty"] = true
	_sync_life()
	_sync_undo()
	return reply


func _life_place(cmd: Dictionary) -> Dictionary:
	var code := str(cmd.get("code", ""))
	var known := _catalog_entry(code)
	var face = cmd.get("at", {}).get("face") if cmd.get("at") is Dictionary else null
	if face == null:
		face = cmd.get("at", {}).get("aloft") if cmd.get("at") is Dictionary else null
	if fail_next == "life_place" or known.is_empty() or not face is Array:
		var why := "preview refusal" if fail_next == "life_place" else ("unknown code" if known.is_empty() else "no place")
		fail_next = ""
		var at = _cell_of(face) if face is Array else null
		var row := _post({"id": "place:refused:%d" % _next_txn, "check": "place", "group": "errors",
			"message": "Preview row · %s refused: %s" % [known.get("display", "?"), why], "at": at,
			"subject": {"lineage": code}})
		return {"error": "map_place_refused: " + why, "rows": [row]}
	_close_open()
	var kind := "animal" if str(cmd.get("kind", "")) == "animal" else "plant"
	var e := _new_entry(kind, code, _cell_of(face))
	if cmd.has("stage"):
		e["stage"] = str(cmd["stage"])
	if cmd.has("pack"):
		e["pack"] = int(cmd["pack"])
	var mode: String = _life()["mode"]
	if mode == "none":
		_life()["mode"] = "authored"
	_placements += 1
	var rows: Array = []
	if _life()["route_cache"]["state"] != "current":
		rows.append(_post({"id": "route_pending", "check": "route_pending", "group": "expectations",
			"message": "route checks run when editing pauses"}))
	if _placements % 3 == 0:
		rows.append(_post({"id": "place:%d" % e["id"], "check": "place", "group": "expectations",
			"message": "Preview row · %s #%d is off its lineage's founding faces" % [e["display"], e["id"]], "at": e["face"]}))
	var txn := _push({"label": "place " + e["display"], "added": [e]})
	_bump(["p"])
	_sync_life()
	return {"ok": true, "id": e["id"], "entry": _public(e), "txn": txn, "mode": _life()["mode"], "rows": rows}


func _life_den(cmd: Dictionary) -> Dictionary:
	var face = cmd.get("face")
	if not face is Array or face.size() != 3:
		return {"error": "map_den: a den needs a face"}
	_close_open()
	var rows: Array = []
	if cmd.has("pack"):
		var den := _find(int(cmd["pack"]))
		if den.is_empty() or den["kind"] != "den":
			return {"error": "map_life_id: no den %d" % int(cmd["pack"])}
		var before := den.duplicate(true)
		den["face"] = _cell_of(face)
		var txn := _push({"label": "move den", "moved": [[before, den.duplicate(true)]]})
		_bump(["p"])
		_sync_life()
		return {"ok": true, "den": {"id": den["id"], "face": den["face"], "choice": "open"}, "members": _members(den["id"]),
			"txn": txn, "rows": rows}
	var lineage := _catalog_entry(str(cmd.get("code", "")))
	if lineage.is_empty() or not lineage.get("pack", false):
		return {"error": "map_den: not a pack lineage"}
	var den := _new_entry("den", lineage["code"], _cell_of(face))
	den["display"] = lineage["display"] + " den"
	var added := [den]
	for i in 4:
		var m := _new_entry("animal", lineage["code"], [den["face"][0] + i + 1, den["face"][1], den["face"][2]])
		m["pack"] = den["id"]
		added.append(m)
	if den_expect_next:
		den_expect_next = false
		rows.append(_post({"id": "den:%d" % den["id"], "check": "den", "group": "expectations",
			"message": "Preview row · the %s's walking component holds no prey" % den["display"], "at": den["face"]}))
	if _life()["mode"] == "none":
		_life()["mode"] = "authored"
	var txn := _push({"label": "den " + lineage["display"], "added": added})
	_bump(["p"])
	_sync_life()
	return {"ok": true, "den": {"id": den["id"], "face": den["face"], "choice": "open"}, "members": _members(den["id"]),
		"txn": txn, "rows": rows}


func _life_remove(cmd: Dictionary) -> Dictionary:
	var e := _find(int(cmd.get("id", -1)))
	if e.is_empty():
		return {"error": "map_life_id: no entry %d" % int(cmd.get("id", -1))}
	_close_open()
	var gone: Array = [e]
	if e["kind"] == "den":
		gone += _entries.filter(func(m): return m.get("pack") == e["id"])
	elif e.get("pack") != null:
		var others: Array = _entries.filter(func(m): return m.get("pack") == e["pack"] and m["id"] != e["id"])
		if others.is_empty():
			gone.append(_find(int(e["pack"])))
	gone = gone.filter(func(g): return not g.is_empty())
	for g in gone:
		_entries.erase(g)
	var txn := _push({"label": "remove " + e["display"], "removed": gone})
	_bump(["p"])
	_sync_life()
	return {"ok": true, "removed": gone.map(func(g): return {"id": g["id"], "kind": g["kind"], "code": g["code"],
		"display": g["display"], "at": g["face"]}), "txn": txn}


func _life_move(cmd: Dictionary) -> Dictionary:
	var e := _find(int(cmd.get("id", -1)))
	if e.is_empty():
		return {"error": "map_life_id: no entry %d" % int(cmd.get("id", -1))}
	var face = cmd.get("at", {}).get("face") if cmd.get("at") is Dictionary else null
	if not face is Array:
		return {"error": "map_place_refused: no place"}
	_close_open()
	var before := e.duplicate(true)
	e["face"] = _cell_of(face)
	if not e["placed"]:
		e["placed"] = true
		e["refused"] = null
		e["runtime"] = 5000 + int(e["id"])
	var txn := _push({"label": "move " + e["display"], "moved": [[before, e.duplicate(true)]]})
	_bump(["p"])
	_sync_life()
	return {"ok": true, "id": e["id"], "from": before["face"], "to": e["face"], "txn": txn, "rows": []}


## Undo or redo: the top transaction backwards or forwards; a `big` one is returned as work.
func _undo_op(redo: bool) -> Dictionary:
	if current.is_empty():
		return {"error": "map_none: no map is open"}
	if (not _pending.is_empty() and _pending["op"] in BUSY_OPS) or not _undo_work.is_empty():
		return {"error": "map_busy: the map is busy"}
	_close_open()
	var stack: Array = _redo if redo else _undo
	if stack.is_empty():
		return {"error": "map_nothing_to_redo: nothing to redo" if redo else "map_nothing_to_undo: nothing to undo"}
	var txn: Dictionary = stack.pop_back()
	if txn.get("big", false):
		return {"_work": txn}
	var reply := _apply_txn(txn, redo)
	_sync_undo()
	return reply


func _apply_txn(txn: Dictionary, redo: bool) -> Dictionary:
	var restored: Array = []
	var removed: Array = []
	var take: Array = txn.get("removed", []) if redo else txn.get("added", [])
	var give: Array = txn.get("added", []) if redo else txn.get("removed", [])
	for e in take:
		var live := _find(int(e["id"]))
		if not live.is_empty():
			_entries.erase(live)
			removed.append({"id": e["id"], "kind": e["kind"], "code": e["code"], "display": e["display"], "at": e["face"]})
	for e in give:
		_entries.append(e.duplicate(true))
		restored.append(e["id"])
	for pair in txn.get("moved", []):
		var live := _find(int(pair[0]["id"]))
		if not live.is_empty():
			live.merge((pair[1] if redo else pair[0]).duplicate(true), true)
	_entries.sort_custom(func(a, b): return a["id"] < b["id"])
	var rows: Array = []
	if txn.get("terrain", false):
		_bump(["t"])
		if _water()["stage"] in ["live", "stale"]:
			rows.append(_post({"id": "undo_water", "check": "undo_water", "group": "expectations",
				"message": "water may differ from before the undone edit"}))
	if not take.is_empty() or not give.is_empty() or not txn.get("moved", []).is_empty():
		_bump(["p"])
	var row_id := "removed_by_edit:txn%d" % txn["id"]
	if redo:
		(_undo).append(txn)
	else:
		_op_rows = _op_rows.filter(func(r): return r["id"] != row_id)
		_redo.append(txn)
	_sync_life()
	_sync_checks()
	_sync_undo()
	_state["dirty"] = true
	return {"ok": true, "txn": txn["id"], "label": txn["label"], "removed": removed, "restored": restored, "refused": [],
		"water": {"authored_m3": 0.0, "short_m3": 0.0}, "rows": rows, "undo": _state["undo"].duplicate(true)}


## Close the open stroke's transaction onto the undo stack; its id, or null when none was open.
func _close_open():
	if _open.is_empty():
		return null
	var txn := _open
	_open = {}
	_state["sculpt"]["stroke"] = null
	return _push(txn)


func _push(txn: Dictionary) -> int:
	if not txn.has("id"):
		txn["id"] = _next_txn
		_next_txn += 1
	for key in ["removed", "added", "moved"]:
		if not txn.has(key):
			txn[key] = []
	if big_next:
		big_next = false
		txn["big"] = true
	_undo.append(txn)
	_redo = []
	_cleared_why = ""
	while undo_keep > 0 and _undo.size() > undo_keep:
		_undo.pop_front()
		_trimmed += 1
	_sync_undo()
	return txn["id"]


func _clear_history(why: String) -> void:
	_undo = []
	_redo = []
	_open = {}
	_cleared_why = "history cleared by " + why
	_sync_undo()


func _sync_undo() -> void:
	var top = _open if not _open.is_empty() else (_undo[-1] if not _undo.is_empty() else null)
	_state["undo"] = {"can_undo": top != null, "can_redo": not _redo.is_empty(),
		"undo_label": str(top["label"]) if top != null else _cleared_why,
		"redo_label": str(_redo[-1]["label"]) if not _redo.is_empty() else "",
		"depth": _undo.size() + (0 if _open.is_empty() else 1), "redo_depth": _redo.size(),
		"bytes": 1000 * (_undo.size() + _redo.size()), "budget_bytes": 256 * 1024 * 1024, "trimmed": _trimmed,
		"working": not _undo_work.is_empty()}


## Post an op row (replacing one with the same id), tagged with the current revisions.
func _post(row: Dictionary) -> Dictionary:
	var r := row.duplicate(true)
	r.merge({"tier": "op", "revisions": _revisions(), "as_of_tick": _water()["tick"]}, true)
	if r.get("at") == null:
		r.erase("at")
	_op_rows = _op_rows.filter(func(o): return o["id"] != r["id"])
	_op_rows.append(r)
	_sync_checks()
	return r


func _sync_life() -> void:
	var life := _life()
	var counts := {"plants": 0, "animals": 0, "dens": 0, "cover": 0, "extras": 0}
	for e in _entries:
		counts[ENTRY_KEYS[e["kind"]]] += 1
	life["entries"] = counts
	life["refused"] = _entries.filter(func(e): return e["refused"] != null).size()
	life["dens"] = _entries.filter(func(e): return e["kind"] == "den").map(func(d): return {"id": d["id"], "code": d["code"],
		"display": d["display"], "face": d["face"], "members": _members(d["id"]).size(), "placed": d["placed"]})
	life["fill_ready"] = _water()["stage"] in ["live", "stale"] and not _entries.is_empty()
	var cache: Dictionary = life["route_cache"]
	if cache["state"] == "current" and _checks["background"].get("revisions") is Dictionary:
		var then: Dictionary = _checks["background"]["revisions"]
		if then["t"] != _state["revisions"]["t"] or then["water"] != _state["revisions"]["water"]:
			cache["state"] = "out_of_date"


## The table's life as entries (POPULATED's counts), spread over the map.
func _populate_entries() -> void:
	var kinds := {"plants": "plant", "animals": "animal", "dens": "den", "cover": "cover", "extras": "extra"}
	var pack: Dictionary = CATALOG["lineages"][0]
	for key in POPULATED:
		for i in int(POPULATED[key]):
			var kind: String = kinds[key]
			var code: String = CATALOG["species"][i % 2]["code"] if kind in ["plant", "cover"] else (
				pack["code"] if kind == "den" else CATALOG["lineages"][1 + i % 2]["code"])
			var id := _next_id
			var e := _new_entry(kind, code, [(id * 97) % maxi(1, int(current.get("width", 64))), 10,
				(id * 61) % maxi(1, int(current.get("depth", 64)))])
			if kind == "den":
				e["display"] = pack["display"] + " den"
			if kind == "extra":
				e["display"] = "Bellwing eggs"


func _new_entry(kind: String, code: String, face: Array) -> Dictionary:
	var known := _catalog_entry(code)
	var e := {"id": _next_id, "kind": kind, "code": code, "display": str(known.get("display", code)),
		"face": face, "stage": (known.get("stages", ["adult"]) as Array)[0] if not known.is_empty() else "adult",
		"pack": null, "placed": true, "refused": null}
	if kind in ["animal", "plant"]:
		e["runtime"] = 5000 + _next_id
	else:
		e["stage"] = null
	_next_id += 1
	_entries.append(e)
	return e


func _members(den_id: int) -> Array:
	return _entries.filter(func(m): return m.get("pack") == den_id).map(func(m): return m["id"])


func _find(id: int) -> Dictionary:
	for e in _entries:
		if int(e["id"]) == id:
			return e
	return {}


func _catalog_entry(code: String) -> Dictionary:
	for row in CATALOG["lineages"] + CATALOG["species"]:
		if row["code"] == code:
			return row
	return {}


func _public(e: Dictionary) -> Dictionary:
	return {"id": e["id"], "kind": e["kind"], "code": e["code"], "display": e["display"], "face": e["face"],
		"stage": e["stage"], "pack": e["pack"], "placed": e["placed"], "refused": e["refused"]}


func _brief(e: Dictionary) -> Dictionary:
	return {"id": e["id"], "kind": e["kind"], "code": e["code"], "display": e["display"], "face": e["face"]}


## Whether an entry's face is within `radius` columns of any sample.
static func _hit(e: Dictionary, samples: Array, radius: int) -> bool:
	for s in samples:
		var dx: int = int(e["face"][0]) - int(s[0])
		var dz: int = int(e["face"][2]) - int(s[2])
		if dx * dx + dz * dz <= radius * radius:
			return true
	return false


static func _cell_of(v) -> Array:
	if v is Vector3i:
		return [v.x, v.y, v.z]
	return [int(v[0]), int(v[1]), int(v[2])]
