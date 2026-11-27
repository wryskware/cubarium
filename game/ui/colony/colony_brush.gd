extends RefCounted
## **The brush** (ORDERS-UI-SHELL; Wrysk 2026-10-22: the brush takes the job from what you
## paint, "id prefer A"). The stroke's logic, with no nodes: the HUD feeds it presses,
## motion, releases, and a sample and a `poll()` each frame; it reads a picker (anything with
## `free_pick() -> Dictionary`, the WorldView or a test's fake) and a session (`query_send`,
## `edit_send`, `take_reply`), and builds the frozen `paint` edit.
##
## A press asks `jobs_at` about the pick. No job: no stroke, a hint. One job: it paints with
## it at once. Several: the ring opens round the press point; moving out through a segment
## picks that job (and the stroke paints from there until the release); releasing inside the
## ring cancels. One ring per stroke: its choice holds to the release (my call, his to veto).
##
## Nothing here waits on the sim (HUD-NONBLOCK): `jobs_at` and the `paint` edit are sent and
## their replies taken on later frames. Until `jobs_at` answers the brush is ASKING (picks
## still join the stroke; a release then waits for the answer: one job paints, a ring
## cancels). A released stroke stays in `in_flight` until its reply lands. Only a reply that
## says refused (`ok: false`) gives a refusal hint; a reply that never comes is a "lost"
## outcome for the HUD's log, never a refusal. Outcomes go to `take_outcomes()`.

const Bindings := preload("res://ui/colony/colony_bindings.gd")
const Look := preload("res://ui/colony/colony_look.gd")
const Words := preload("res://ui/colony/colony_words.gd")

enum State { IDLE, ASKING, RING, PAINTING }

var picker = null
var session = null
var armed := false
var radius := Bindings.RADIUS_START
## Dev only: the paint edit opens its orders at once (no drone flight), as on `designate`.
var instant := false
var state := State.IDLE
## The job the stroke paints with ("" before one is chosen).
var kind := ""
## The ring: its jobs, its centre (HUD pixels) and the segment under the pointer (−1 none).
var ring_jobs: Array = []
var ring_at := Vector2.ZERO
var ring_hot := -1
## The stroke: picked cells in stroke order without repeats, and animals under the cursor.
var cells: Array = []
var animals: Array = []
## PICK-STAND: the plant stands under the cursor (the pick's `stand`), so a stroke on a crown
## reaches its tree; sent as `paint`'s `stands` when there are any.
var stands: Array = []
## What `jobs_at` said at the press (target, species).
var target := {}
## The last stroke's outcome: the payload sent ({} when none), the reply, a hint ("" none).
var last_payload := {}
var last_reply = null
## ORDERS-UI-LIVE-5: the last stroke's ticket (−1 none) and what its take said: "pending" until
## it is taken, then "ready" or "lost: <why>" ("" before any stroke).
var last_ticket := -1
var last_state := ""
var hint := ""
## Strokes sent and not yet answered: {"ticket", "payload", "cells", "radius"}. The HUD draws
## their footprints as the stroke's pending intent until each reply lands.
var in_flight: Array = []
var _seen := {}
var _animals_seen := {}
var _stands_seen := {}
## The press's `jobs_at` ticket while ASKING (−1 none), and whether the button is already up.
var _ask := -1
var _released := false
## For the HUD: {"key": "hint", "text"}, {"key": "landed", "payload", "reply"},
## {"key": "refused", "payload", "reply"}, {"key": "lost", "what": "stroke" | "ask", "why",
## "kind"}.
var _outcomes: Array = []


func arm() -> void:
	armed = true


func disarm() -> void:
	cancel()
	armed = false


func resize(steps: int) -> void:
	radius = clampi(radius + steps, Bindings.RADIUS_MIN, Bindings.RADIUS_MAX)


## Drop the stroke in progress (nothing is sent). Strokes already sent stay in flight.
func cancel() -> void:
	state = State.IDLE
	_ask = -1
	_released = false
	kind = ""
	ring_jobs = []
	ring_hot = -1
	cells = []
	animals = []
	stands = []
	_seen = {}
	_animals_seen = {}
	_stands_seen = {}


## A press at `at` (HUD pixels) while armed: ask what can be done with what is picked:
## `pick` (the picker's `free_pick()` at the press's own pixel; null: the picker's newest).
## Returns the state it leaves the brush in.
func press(at: Vector2, pick = null) -> State:
	cancel()
	hint = ""
	last_payload = {}
	last_reply = null
	if session == null:
		_say(Words.hint("no_session"))
		return state
	if pick == null:
		pick = picker.free_pick() if picker != null else {}
	var animal := int(pick.get("animal", -1))
	var cell = pick.get("cell")
	if cell == null and animal < 0:
		_say(Words.hint("no_pick"))
		return state
	# PICK-STAND: the stand drawn under the cursor and the face hit (a vine's wall face).
	var args := {"cell": _cell(cell) if cell != null else [-1, -1, -1], "animal": animal,
		"stand": int(pick.get("stand", -1)), "face": int(pick.get("face", -1)) if cell != null else -1}
	_ask = session.query_send("jobs_at", args)
	state = State.ASKING
	ring_at = at
	# The press's own pick starts the stroke once a job is known.
	_add(pick)
	poll()
	return state


## Once a frame: take what the sim has answered (the press's `jobs_at`, sent strokes'
## replies). Never waits.
func poll() -> void:
	if session == null:
		return
	if state == State.ASKING and _ask >= 0:
		var r := take(session, _ask)
		match r["state"]:
			"ready":
				_ask = -1
				_jobs(r["reply"])
			"lost":
				_ask = -1
				_outcomes.append({"key": "lost", "what": "ask", "why": str(r.get("why", "unknown")), "kind": ""})
				cancel()
	var keep: Array = []
	for f in in_flight:
		var r := take(session, int(f["ticket"]))
		match r["state"]:
			"pending":
				keep.append(f)
			"ready":
				var reply = r["reply"]
				last_reply = reply
				if int(f["ticket"]) == last_ticket:
					last_state = "ready"
				if reply is Dictionary and reply.has("ok") and not bool(reply["ok"]):
					_say(Words.hint("refused", {"why": str(reply.get("error", "?"))}))
					_outcomes.append({"key": "refused", "payload": f["payload"], "reply": reply})
				else:
					_outcomes.append({"key": "landed", "payload": f["payload"], "reply": reply})
			_:
				if int(f["ticket"]) == last_ticket:
					last_state = "lost: %s" % str(r.get("why", "unknown"))
				_outcomes.append({"key": "lost", "what": "stroke", "why": str(r.get("why", "unknown")),
					"kind": str(f["payload"]["colony"].get("kind", ""))})
	in_flight = keep


## What happened since the last take (see `_outcomes`), oldest first.
func take_outcomes() -> Array:
	var out := _outcomes
	_outcomes = []
	return out


## Forget everything in flight (a new world: its answers belong to the old one).
func forget() -> void:
	cancel()
	if last_state == "pending":
		last_state = "forgotten"
	in_flight = []
	_outcomes = []


## `jobs_at` answered the press.
func _jobs(reply) -> void:
	if not (reply is Dictionary) or reply.has("error"):
		_say(Words.hint("refused", {"why": str(reply.get("error", "?")) if reply is Dictionary else "?"}))
		cancel()
		return
	target = reply
	var jobs: Array = reply.get("jobs", [])
	if jobs.is_empty():
		_say(Words.hint("nothing_here", {"target": Words.TARGETS.get(str(reply.get("target", "none")), "that")}))
		cancel()
		return
	var released := _released
	if jobs.size() == 1:
		_begin(str(jobs[0]), true)
		if released:
			_commit()
	elif released:
		# Up before the ring could open: as a release inside the ring, nothing is sent.
		cancel()
	else:
		state = State.RING
		ring_jobs = jobs.duplicate()
		ring_hot = -1


## The pointer moved to `at` (HUD pixels) during a stroke.
func motion(at: Vector2) -> void:
	if state != State.RING:
		return
	ring_hot = ring_segment(at - ring_at, ring_jobs.size())
	if (at - ring_at).length() >= Look.RING_PICK_PX and ring_hot >= 0:
		_begin(str(ring_jobs[ring_hot]), true)


## Once a frame while painting (or waiting on `jobs_at`): what is under the cursor now
## joins the stroke.
func sample() -> void:
	if state in [State.PAINTING, State.ASKING] and picker != null:
		_add(picker.free_pick())


## The release at `at`: commit the stroke (send `paint`), or cancel inside the ring. `pick`
## (the picker's at the release's own pixel; null: the picker's newest) joins the stroke first.
## While `jobs_at` has not answered, the stroke waits for it (see the header). Returns the
## payload sent, or {} when nothing was (yet).
func release(_at: Vector2, pick = null) -> Dictionary:
	if state == State.ASKING:
		_release_pick(pick)
		_released = true
		return {}
	var sent := {}
	if state == State.PAINTING:
		_release_pick(pick)
		sent = _commit()
	cancel()
	poll()
	return sent


func _release_pick(pick) -> void:
	if pick == null:
		sample()
	else:
		_add(pick)


## Send the stroke as it stands; it stays in flight until its reply lands.
func _commit() -> Dictionary:
	var sent := payload()
	last_payload = sent
	last_reply = null
	last_ticket = session.edit_send(sent)
	last_state = "pending"
	in_flight.append({"ticket": last_ticket, "payload": sent, "cells": cells.duplicate(true), "radius": radius})
	cancel()
	return sent


## A session's reply for `ticket`, as `take_reply` gives it: {"state": "pending" | "ready" |
## "lost", "reply", "why"}.
static func take(s, ticket: int) -> Dictionary:
	var r = s.take_reply(ticket)
	return r if r is Dictionary and r.has("state") else {"state": "lost", "why": "unknown"}


## The frozen `paint` edit for the stroke so far.
func payload() -> Dictionary:
	var op := {"op": "paint", "kind": kind, "at": cells.duplicate(true), "radius": radius, "animals": animals.duplicate()}
	if not stands.is_empty():
		op["stands"] = stands.duplicate()
	if instant:
		op["instant"] = true
	return {"colony": op}


## Which of `n` ring segments the offset `d` points through: segment 0 is to the left and
## they go round clockwise on screen; −1 when `d` is (nearly) zero.
static func ring_segment(d: Vector2, n: int) -> int:
	if n <= 0 or d.length() < 1.0:
		return -1
	var best := -1
	var best_dot := -2.0
	for i in n:
		var dot := d.normalized().dot(ring_direction(i, n))
		if dot > best_dot:
			best_dot = dot
			best = i
	return best


## The direction of ring segment `i` of `n` (screen, y down): the first to the left.
static func ring_direction(i: int, n: int) -> Vector2:
	var a := PI + TAU * float(i) / float(maxi(n, 1))
	return Vector2(cos(a), sin(a))


## Paint with `job` from here; `keep`: the picks so far stay in the stroke.
func _begin(job: String, keep := false) -> void:
	state = State.PAINTING
	kind = job
	ring_jobs = []
	ring_hot = -1
	_ask = -1
	_released = false
	if not keep:
		cells = []
		animals = []
		stands = []
		_seen = {}
		_animals_seen = {}
		_stands_seen = {}


func _say(text: String) -> void:
	hint = text
	_outcomes.append({"key": "hint", "text": text})


## A pick joins the stroke: an animal by its id (its body's cell is the animal, not ground, so
## it is left out of `at`, as ORDERS-BRUSH's click fixture has it); anything else by its cell,
## and a plant's drawn cell by its stand too (PICK-STAND).
func _add(pick: Dictionary) -> void:
	var cell = pick.get("cell")
	if cell != null and int(pick.get("animal", -1)) < 0:
		var c := _cell(cell)
		if not _seen.has(c):
			_seen[c] = true
			cells.append(c)
	var animal := int(pick.get("animal", -1))
	if animal >= 0 and not _animals_seen.has(animal):
		_animals_seen[animal] = true
		animals.append(animal)
	var stand := int(pick.get("stand", -1))
	if animal < 0 and stand >= 0 and not _stands_seen.has(stand):
		_stands_seen[stand] = true
		stands.append(stand)


static func _cell(v) -> Array:
	if v is Vector3i:
		return [v.x, v.y, v.z]
	return [int(v[0]), int(v[1]), int(v[2])]
