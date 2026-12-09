extends PanelContainer
## **The goal line** (GOAL-LINE; Wrysk, 2026-12-07/08: design/demo-loop-checklist-2026-12-07.md row
## 3; the look is the mock-up's, design/ui/round6-goal-line/, placement A, wording S, ending E1).
## An objective tracker: one dim bracket frame with the chrome label "Goal", round 4's checkbox and
## the current goal. When the sim says a goal is done the box ticks (0.25 s) and the words dim to
## the labels colour; the ticked goal holds (1.4 s from the tick), lifts 8 px and fades out
## (0.3 s); the next rises 8 px into place and fades in (0.35 s) while the frame's width follows
## it (0.4 s). After the last tick the whole frame fades out (0.6 s) and nothing replaces it. A
## goal that comes up already done ticks as soon as it has risen in. No count, no timer.
##
## The HUD hands it each colony reply's `goal` row (`show_goal`: `done`, `current`, `started`) and
## its frame time (`advance`). The first row it sees is shown as it stands, with no animation (a
## load). Before the colonists land (`started` false) and after the last goal it is hidden.

const Words := preload("res://ui/colony/colony_words.gd")
const Checkbox := preload("res://ui/neon/neon_checkbox.gd")

## The sim's goals in order (`cubarium_voxel_colony::goals::Goal::name`).
const ORDER := ["store_and_cistern", "grill", "spears", "stocked", "dry_season"]

## The mock-up README's timings, seconds, from the tick's start.
const TICK_S := 0.25
const DIM_S := 0.35
const HOLD_S := 1.4
const OUT_S := 0.3
const IN_S := 0.35
const WIDTH_S := 0.4
const FADE_S := 0.6
const LIFT_PX := 8.0
const ITEM_H := 40.0

## The goal's words (ink2) and, ticked, the labels colour (the theme's ListText and FactLabel).
const INK2 := Color("#DCD1F7")
const LABELS := Color(0.64705884, 0.58431375, 0.84705883, 1)

## Goals done as shown (−1: nothing seen yet), and as the sim last said.
var shown := -1
var target := 0
var started := false
## The HUD hides it while its frames are away (the plan view).
var held_back := false
## Seconds into the running tick-and-change (−1: none running).
var clock := -1.0

var stack: Control
## The goal shown (its checkbox) and, during a change, the next one coming in.
var item: BaseButton
var incoming: BaseButton
var _width_from := 0.0


func _ready() -> void:
	mouse_filter = Control.MOUSE_FILTER_IGNORE
	stack = $Margin/Row/Stack
	($Margin/Row/Title as Label).text = Words.GOALS["title"]
	visible = false


## The sim's goal row (`query("colony")`'s `goal`); none or not a Dictionary changes nothing.
func show_goal(row) -> void:
	if not (row is Dictionary):
		return
	started = bool(row.get("started", false))
	target = clampi(int(row.get("done", 0)), 0, ORDER.size())
	if not started:
		forget()
		return
	if shown < 0:
		# The first row seen since the landing or a load: as it stands, no animation.
		shown = target
		clock = -1.0
		_set_item(_make(shown) if shown < ORDER.size() else null)
		modulate.a = 1.0
	sync_visible()


## A new world: forget what was shown.
func forget() -> void:
	shown = -1
	target = 0
	started = false
	clock = -1.0
	modulate.a = 1.0
	_set_item(null)
	if incoming != null:
		incoming.queue_free()
		incoming = null
	visible = false


## Whether a tick or a change is running (tests and pictures).
func busy() -> bool:
	return clock >= 0.0


## Run the tick-and-change `delta` seconds on. Starts the next tick when the sim is ahead.
func advance(delta: float) -> void:
	if clock < 0.0:
		if not started or shown < 0 or shown >= target or shown >= ORDER.size():
			return
		clock = 0.0
		delta = 0.0
	clock += delta
	var last := shown == ORDER.size() - 1
	var t := clock
	_paint_tick(clampf(t / TICK_S, 0.0, 1.0), clampf(t / DIM_S, 0.0, 1.0))
	if t < HOLD_S:
		return
	if last:
		# E1: the whole frame fades out; nothing replaces it.
		modulate.a = 1.0 - clampf((t - HOLD_S) / FADE_S, 0.0, 1.0)
		if t >= HOLD_S + FADE_S:
			_finish()
		return
	if incoming == null:
		incoming = _make(shown + 1)
		incoming.modulate.a = 0.0
		_width_from = stack.custom_minimum_size.x
	var out := clampf((t - HOLD_S) / OUT_S, 0.0, 1.0)
	item.position.y = -LIFT_PX * _ease(out)
	item.modulate.a = 1.0 - _ease(out)
	var t_in := t - HOLD_S - OUT_S
	if t_in >= 0.0:
		var k := _ease(clampf(t_in / IN_S, 0.0, 1.0))
		incoming.position.y = LIFT_PX * (1.0 - k)
		incoming.modulate.a = k
		var w := _ease(clampf(t_in / WIDTH_S, 0.0, 1.0))
		_set_width(lerpf(_width_from, incoming.get_combined_minimum_size().x, w))
	if t_in >= WIDTH_S:
		_finish()


## Every running change finished at once and every pending one run through (pictures, tests).
func settle() -> void:
	var guard := 0
	while (busy() or (started and shown >= 0 and shown < target and shown < ORDER.size())) and guard < 64:
		advance(HOLD_S + OUT_S + WIDTH_S + FADE_S)
		guard += 1


## The goal now shown, by the sim's name ("" none).
func shown_goal() -> String:
	return ORDER[shown] if shown >= 0 and shown < ORDER.size() and visible else ""


## The words shown ("" none).
func shown_text() -> String:
	return String(item.get("text")) if item != null and visible else ""


func _finish() -> void:
	clock = -1.0
	shown += 1
	if shown >= ORDER.size():
		_set_item(null)
		modulate.a = 1.0
	else:
		_set_item(incoming)
		incoming = null
		item.position.y = 0.0
		item.modulate.a = 1.0
	sync_visible()


## Shown while there is a goal to show (or the last one's fade runs), unless held back.
func sync_visible() -> void:
	visible = not held_back and started and shown >= 0 and (shown < ORDER.size() or busy())


## A goal's checkbox, unticked, in the stack.
func _make(i: int) -> BaseButton:
	var c := BaseButton.new()
	c.set_script(Checkbox)
	c.set("text", Words.GOALS[ORDER[i]])
	c.set("height", int(ITEM_H))
	c.set("pad_left", 0)
	c.set("pad_right", 0)
	c.set("gap", 14)
	c.set("text_color", INK2)
	c.focus_mode = Control.FOCUS_NONE
	c.mouse_filter = Control.MOUSE_FILTER_IGNORE
	c.button_pressed = false
	stack.add_child(c)
	c.position = Vector2.ZERO
	c.size = c.get_combined_minimum_size()
	return c


func _set_item(c: BaseButton) -> void:
	if item != null and item != c:
		item.queue_free()
	item = c
	if item != null:
		_set_width(item.get_combined_minimum_size().x)


## The tick at `k_tick` (0 off to 1 on) and the words' dimming at `k_dim`.
func _paint_tick(k_tick: float, k_dim: float) -> void:
	if item == null:
		return
	item.button_pressed = k_tick > 0.0
	var off_ring: Color = item.get("off_ring_color")
	item.set("on_ring_color", off_ring.lerp(Color("#F25BDB"), k_tick))
	item.set("on_dot_color", Color(242 / 255.0, 91 / 255.0, 219 / 255.0, 0.65 * k_tick))
	item.set("tick_color", Color(1, 1, 1, k_tick))
	item.set("text_color", INK2.lerp(LABELS, k_dim))


func _set_width(w: float) -> void:
	stack.custom_minimum_size = Vector2(ceilf(w), ITEM_H)
	reset_size()


static func _ease(x: float) -> float:
	# CSS `ease`, near enough: a smoothstep.
	return x * x * (3.0 - 2.0 * x)
