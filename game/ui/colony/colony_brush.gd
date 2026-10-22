extends RefCounted
## **The brush** (ORDERS-UI-SHELL; Wrysk 2026-10-22: the brush takes the job from what you
## paint, "id prefer A"). The stroke's logic, with no nodes: the HUD feeds it presses,
## motion, releases and a sample each frame; it reads a picker (anything with
## `free_pick() -> Dictionary`, the WorldView or a test's fake) and a session (`query`,
## `edit`), and builds the frozen `paint` edit.
##
## A press asks `jobs_at` about the pick. No job: no stroke, a hint. One job: it paints with
## it at once. Several: the ring opens round the press point; moving out through a segment
## picks that job (and the stroke paints from there until the release); releasing inside the
## ring cancels. One ring per stroke: its choice holds to the release (my call, his to veto).

const Bindings := preload("res://ui/colony/colony_bindings.gd")
const Look := preload("res://ui/colony/colony_look.gd")
const Words := preload("res://ui/colony/colony_words.gd")

enum State { IDLE, RING, PAINTING }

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
## What `jobs_at` said at the press (target, species).
var target := {}
## The last stroke's outcome: the payload sent ({} when none), the reply, a hint ("" none).
var last_payload := {}
var last_reply = null
var hint := ""
var _seen := {}
var _animals_seen := {}


func arm() -> void:
	armed = true


func disarm() -> void:
	cancel()
	armed = false


func resize(steps: int) -> void:
	radius = clampi(radius + steps, Bindings.RADIUS_MIN, Bindings.RADIUS_MAX)


## Drop the stroke in progress (nothing is sent).
func cancel() -> void:
	state = State.IDLE
	kind = ""
	ring_jobs = []
	ring_hot = -1
	cells = []
	animals = []
	_seen = {}
	_animals_seen = {}


## A press at `at` (HUD pixels) while armed: ask what can be done with what is picked.
## Returns the state it leaves the brush in.
func press(at: Vector2) -> State:
	cancel()
	hint = ""
	last_payload = {}
	last_reply = null
	if session == null:
		hint = Words.hint("no_session")
		return state
	var pick: Dictionary = picker.free_pick() if picker != null else {}
	var animal := int(pick.get("animal", -1))
	var cell = pick.get("cell")
	if cell == null and animal < 0:
		hint = Words.hint("no_pick")
		return state
	var args := {"cell": _cell(cell) if cell != null else [-1, -1, -1], "animal": animal}
	var reply = session.query("jobs_at", args)
	if not (reply is Dictionary) or reply.has("error"):
		hint = Words.hint("refused", {"why": str(reply.get("error", "?")) if reply is Dictionary else "?"})
		return state
	target = reply
	var jobs: Array = reply.get("jobs", [])
	if jobs.is_empty():
		hint = Words.hint("nothing_here", {"target": Words.TARGETS.get(str(reply.get("target", "none")), "that")})
		return state
	if jobs.size() == 1:
		_begin(str(jobs[0]))
		_add(pick)
	else:
		state = State.RING
		ring_jobs = jobs.duplicate()
		ring_at = at
		ring_hot = -1
		# The press's own pick starts the stroke once a job is chosen.
		_add(pick)
	return state


## The pointer moved to `at` (HUD pixels) during a stroke.
func motion(at: Vector2) -> void:
	if state != State.RING:
		return
	ring_hot = ring_segment(at - ring_at, ring_jobs.size())
	if (at - ring_at).length() >= Look.RING_PICK_PX and ring_hot >= 0:
		var chosen := str(ring_jobs[ring_hot])
		var keep := cells.duplicate()
		var keep_animals := animals.duplicate()
		_begin(chosen)
		for c in keep:
			_add({"cell": Vector3i(c[0], c[1], c[2])})
		for a in keep_animals:
			_add({"animal": a})


## Once a frame while painting: what is under the cursor now joins the stroke.
func sample() -> void:
	if state == State.PAINTING and picker != null:
		_add(picker.free_pick())


## The release at `at`: commit the stroke (send `paint`), or cancel inside the ring. Returns
## the payload sent, or {} when nothing was.
func release(_at: Vector2) -> Dictionary:
	var sent := {}
	if state == State.PAINTING:
		sample()
		sent = payload()
		last_payload = sent
		last_reply = session.edit(sent)
		if last_reply is Dictionary and not bool(last_reply.get("ok", false)):
			hint = Words.hint("refused", {"why": str(last_reply.get("error", "?"))})
	cancel()
	return sent


## The frozen `paint` edit for the stroke so far.
func payload() -> Dictionary:
	var op := {"op": "paint", "kind": kind, "at": cells.duplicate(true), "radius": radius, "animals": animals.duplicate()}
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


func _begin(job: String) -> void:
	state = State.PAINTING
	kind = job
	ring_jobs = []
	ring_hot = -1
	cells = []
	animals = []
	_seen = {}
	_animals_seen = {}


## A pick joins the stroke: an animal by its id (its body's cell is the animal, not ground, so
## it is left out of `at`, as ORDERS-BRUSH's click fixture has it); anything else by its cell.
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


static func _cell(v) -> Array:
	if v is Vector3i:
		return [v.x, v.y, v.z]
	return [int(v[0]), int(v[1]), int(v[2])]
