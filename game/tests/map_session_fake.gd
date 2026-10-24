extends RefCounted
## Development-only map contract double. Nothing is written to disk; it cannot found
## a living world. advance() lets the fallback preview progress; tests drive complete().

var calls: Array = []
var saved := {}
var current := {}
var fail_next := ""
var lose_next := ""
var _state := {"state": "none", "op": "", "progress": 0.0, "label": "", "error": "", "map": {}, "dirty": false}
var _next := 0
var _pending := {}
var _replies := {}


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
	_state.merge({"state": "working", "op": op, "progress": 0.0, "label": "Preview · " + op, "error": ""}, true)
	return _next


func advance(delta: float) -> void:
	if _pending.is_empty():
		return
	_state["progress"] = minf(1.0, _state["progress"] + delta * 2.0)
	if _state["progress"] >= 1.0:
		complete()


func complete() -> void:
	if _pending.is_empty():
		return
	var op: String = _pending["op"]
	var args: Array = _pending["args"]
	var error := fail_next
	var reply := {}
	if error == "":
		match op:
			"blank", "generate":
				current = _map(args[0], op)
				_state["dirty"] = true
			"save":
				current["name"] = args[1]
				saved[args[0]] = current.duplicate(true)
				_state["dirty"] = false
			"load":
				if saved.has(args[0]):
					current = saved[args[0]].duplicate(true)
					_state["dirty"] = false
				else:
					error = "Map does not exist."
	if error == "":
		reply = {"ok": true}
		reply["info" if op == "save" else "map"] = current.duplicate(true)
	else:
		reply = {"error": error}
	_state.merge({"state": "ready" if error == "" else "failed", "progress": 1.0,
		"error": error, "map": current.duplicate(true)}, true)
	_replies[_pending["ticket"]] = {"state": "ready", "reply": reply} if lose_next == "" else {"state": "lost", "why": lose_next}
	_pending = {}
	fail_next = ""
	lose_next = ""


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
	_state = {"state": "none", "op": "", "progress": 0.0, "label": "", "error": "", "map": {}, "dirty": false}
