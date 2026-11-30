extends RefCounted
## **The map editor's held brush** (design/handoffs/map-editor-3-contract-2026-10-24.md §1.3,
## §6): sculpt, paint and cover strokes. The shape is colony_brush.gd's (press, sample,
## release, poll; outcomes taken without waiting), not its code: this brush sends steps while
## the button is held, paced like the hose.
##
## - **One step in flight.** While a step waits for its reply the brush keeps sampling the
##   cursor: each column once (the latest cell wins), the latest `max_samples` kept. The next
##   step carries them all once the reply is taken.
## - `dt_s` is the time since the last send (since the press for the first step), capped at
##   `max_dt_s`, so a slow loop makes bigger steps at the same rate and a stall is no cliff.
## - `stroke` is the editor's press counter, passed to `press`.
## - The release's last step carries `end: true`; a release with no new samples sends
##   `stroke_end` instead (when the stroke sent anything).
##
## It reads a picker (`free_pick() -> Dictionary`, the world view or a test's double) and a
## session (`map_edit`, `take_reply`). Nothing here waits.

## The op this stroke paints, without the per-step keys: {"op": "sculpt", "kind", "strength"?,
## "falloff"?} | {"op": "paint", "material", "depth"} | {"op": "life_cover", "code", "amount",
## "clear"}.
var spec := {}
var picker = null
var session = null
var radius := 1
## The session's cap on dt_s (map_sculpt.max_dt_s); the editor sets it from map_state when given.
var max_dt_s := 0.25
## The session's max_samples_per_step.
var max_samples := 64
var stroke := 0
## The button is down.
var held := false
## The step waiting for its reply (−1 none) and its command.
var ticket := -1
var last_cmd := {}
## Steps sent in this stroke.
var steps := 0
## Cursor cells not yet sent, [x, y, z], each column once, oldest first.
var samples: Array = []
var _columns := {}
var _since := 0.0
## Released, and the last step (or stroke_end) not yet sent.
var _ending := false
## For the editor: {"key": "landed", "cmd", "reply"} | {"key": "refused", "cmd", "reply"} |
## {"key": "lost", "cmd", "why"}.
var _outcomes: Array = []


## The button went down: a new stroke with `p_spec`, numbered `p_stroke`.
func press(p_spec: Dictionary, p_stroke: int) -> void:
	spec = p_spec.duplicate(true)
	stroke = p_stroke
	held = true
	_ending = false
	steps = 0
	samples = []
	_columns = {}
	_since = 0.0
	sample()


## Once a frame while held: the cell under the cursor joins the next step.
func sample() -> void:
	if not held or picker == null:
		return
	var pick: Dictionary = picker.free_pick()
	if not pick.has("cell") or pick.get("sky", false):
		return
	add(pick["cell"])


## A cell joins the pending samples: its column once, the latest cell kept, at most
## `max_samples` (the oldest dropped).
func add(cell) -> void:
	var c := [int(cell.x), int(cell.y), int(cell.z)] if cell is Vector3i else [int(cell[0]), int(cell[1]), int(cell[2])]
	var key := Vector2i(c[0], c[2])
	if _columns.has(key):
		samples.erase(_columns[key])
	_columns[key] = c
	samples.append(c)
	while samples.size() > maxi(1, max_samples):
		var old: Array = samples.pop_front()
		_columns.erase(Vector2i(old[0], old[2]))


## The button came up: the last samples go with `end: true` once nothing is in flight.
func release() -> void:
	if not held:
		return
	sample()
	held = false
	_ending = true
	poll(0.0)


## Drop the stroke in progress; a step already sent stays in flight until its reply.
func cancel() -> void:
	held = false
	_ending = false
	samples = []
	_columns = {}


func in_flight() -> bool:
	return ticket >= 0


## Whether the stroke holds map work that has not landed yet: a step in flight, or cells
## gathered and still waiting to be sent (the first frame of a stroke, or a released
## stroke's last step behind one in flight).
func working() -> bool:
	return ticket >= 0 or not samples.is_empty()


## Each frame: take the step's reply if it has landed, then send the next step when none is
## in flight. `delta` is seconds since the last poll.
func poll(delta: float) -> void:
	_since += delta
	if session == null:
		return
	if ticket >= 0:
		var r = session.take_reply(ticket)
		var answer: Dictionary = r if r is Dictionary and r.has("state") else {"state": "lost", "why": "unknown"}
		if answer["state"] == "pending":
			return
		ticket = -1
		if answer["state"] == "lost":
			_outcomes.append({"key": "lost", "cmd": last_cmd, "why": str(answer.get("why", "unknown"))})
		else:
			var reply = answer.get("reply", {})
			if not reply is Dictionary or reply.has("error") or not reply.get("ok", false):
				_outcomes.append({"key": "refused", "cmd": last_cmd, "reply": reply})
				# A refused step ends the stroke: nothing more is sent until the next press.
				cancel()
				return
			_outcomes.append({"key": "landed", "cmd": last_cmd, "reply": reply})
	if held and not samples.is_empty():
		_send(false)
	elif _ending:
		_ending = false
		if not samples.is_empty():
			_send(true)
		elif steps > 0:
			_send_end()


## What happened since the last take, oldest first.
func take_outcomes() -> Array:
	var out := _outcomes
	_outcomes = []
	return out


## The step's command as `_send` would build it now.
func step_cmd(end: bool) -> Dictionary:
	var cmd := spec.duplicate(true)
	cmd["stroke"] = stroke
	cmd["samples"] = samples.duplicate(true)
	cmd["radius"] = radius
	cmd["dt_s"] = minf(_since, max_dt_s)
	if end:
		cmd["end"] = true
	return cmd


func _send(end: bool) -> void:
	last_cmd = step_cmd(end)
	_since = 0.0
	samples = []
	_columns = {}
	steps += 1
	ticket = int(session.map_edit(last_cmd))


func _send_end() -> void:
	last_cmd = {"op": "stroke_end", "stroke": stroke}
	ticket = int(session.map_edit(last_cmd))
