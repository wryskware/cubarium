extends RefCounted
## **How far a load has got, as one bar** (LOAD-PROGRESS, Wrysk 2026-10-25: "is there any way to
## accurately or semi-accurately show loading progress?"; he OK'd one bar plus a line naming
## the part under way). A load has up to four parts, in this order:
## - `save`: the running world saved first (no counter: elapsed time against the last save's);
## - `read`: the save's files read (the session's bytes read of their total);
## - `rebuild`: the world rebuilt (the session's step k of n);
## - `view`: the render core preparing the view, until the new world's first frame
##   (the renderer's `warm_progress()` when it has one, else elapsed time against the last
##   measured warm-up).
## Each part's share of the bar is how long it took the last time a world of this size
## loaded (kept per viewer in shell.cfg's `[load_s]`, by size), so the bar moves at a roughly
## even pace; a part with no history takes DEFAULT_S. The bar never moves backwards and
## reaches the end only through `finish()` (the first frame).

## A part's seconds when no load of this size has measured it (first load, interim).
const DEFAULT_S := {"save": 3.0, "read": 2.0, "rebuild": 4.0, "view": 12.0}
const PARTS := ["save", "read", "rebuild", "view"]
## A part followed by its elapsed time fills to this at its expected time, then creeps on
## toward TIME_CAP (it is never full until it is done).
const TIME_KNEE := 0.85
const TIME_CAP := 0.97
## A counted part (bytes, steps, warm-up work) stops just short of full until it is done.
const COUNT_CAP := 0.98

## The parts this load has, in order, and each one's share of the bar (they sum to 1).
var parts: Array = []
var shares := {}
## Seconds each part was expected to take (its weight).
var expected := {}
## The part under way ("" before the first, "done" after finish), and when it began.
var part := ""
var _part_ms := 0
## Seconds each finished part took.
var measured := {}
## Where the bar has got, 0 to 1: it only ever rises.
var value := 0.0


## Start a load with `these` parts; `history` is the last measured seconds per part for this
## world size (any may be missing).
func begin(these: Array, history: Dictionary, now_ms: int) -> void:
	parts = []
	for p in PARTS:
		if p in these:
			parts.append(p)
	expected = {}
	var sum := 0.0
	for p in parts:
		var s := float(history.get(p, 0.0))
		expected[p] = s if s > 0.0 else float(DEFAULT_S[p])
		sum += expected[p]
	shares = {}
	for p in parts:
		shares[p] = expected[p] / sum if sum > 0.0 else 1.0 / parts.size()
	measured = {}
	value = 0.0
	part = ""
	enter(parts[0] if not parts.is_empty() else "done", now_ms)


## The world's size became known only after the bar began (a founded world): the parts not
## yet finished take `history`'s times as their expected times. Their shares stay as they
## began, so nothing on the bar moves.
func expect(history: Dictionary) -> void:
	for p in parts:
		if not measured.has(p) and float(history.get(p, 0.0)) > 0.0:
			expected[p] = float(history[p])


## The part `p` is under way: the parts before it are finished (their time measured).
func enter(p: String, now_ms: int) -> void:
	if p == part or p not in parts and p != "done":
		return
	if part != "" and part != "done" and not measured.has(part):
		measured[part] = (now_ms - _part_ms) / 1000.0
	# Skipped parts (none before `p` should stay unfinished) count as done, unmeasured.
	part = p
	_part_ms = now_ms
	if p != "done":
		_rise(_start(p))


## The part under way is `inner` (0 to 1) done, as counted (bytes, steps, warm-up work).
func counted(inner: float) -> void:
	if part == "" or part == "done":
		return
	_rise(_start(part) + shares[part] * clampf(inner, 0.0, COUNT_CAP))


## The part under way follows its elapsed time against its expected time.
func timed(now_ms: int) -> void:
	if part == "" or part == "done":
		return
	_rise(_start(part) + shares[part] * time_fill(elapsed_s(now_ms), float(expected[part])))


## Seconds the part under way has run.
func elapsed_s(now_ms: int) -> float:
	return (now_ms - _part_ms) / 1000.0


## A part's fill after `t` of its expected `of` seconds: linear to TIME_KNEE, then easing
## toward TIME_CAP.
static func time_fill(t: float, of: float) -> float:
	if of <= 0.0:
		return TIME_CAP
	var x := t / of
	if x <= 1.0:
		return TIME_KNEE * x
	return TIME_CAP - (TIME_CAP - TIME_KNEE) * exp(-(x - 1.0) * 2.0)


## The part's measured time, from outside (the session's exact read and rebuild times).
func measure(p: String, seconds: float) -> void:
	if p in parts and seconds >= 0.0:
		measured[p] = seconds


## The first frame is drawn: every part is finished and the bar is full.
func finish(now_ms: int) -> void:
	enter("done", now_ms)
	value = 1.0


## Where `p` begins on the bar: the shares of the parts before it.
func _start(p: String) -> float:
	var at := 0.0
	for q in parts:
		if q == p:
			break
		at += shares[q]
	return at


func _rise(v: float) -> void:
	value = maxf(value, minf(v, 1.0 if part == "done" else 0.999))
