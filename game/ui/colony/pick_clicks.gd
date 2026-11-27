extends RefCounted
## Clicks that wait for the renderer's pick at their own picture pixel (the UI review of
## 2026-11-26, finding 2). The renderer's pick is a frame behind the pointer, so a press or
## release just after a quick move would act on the cell the pointer was over before. A click
## added here waits (at most `WAIT_S`) for the pick whose `at` is its own picture pixel, with the
## view's pick held at that pixel meanwhile, and is then handed on once, oldest first:
## `on_click.call(pressed, pick, data)`, `pick` the view's `free_pick()` ({} off the picture).
## The owner calls `tick` each frame and `drop` when its tool, tab or world changes.
##
## Used by the plan view and the colony HUD (the brush and the dev box).

const WAIT_S := 1.0

## Anything with `free_pick() -> Dictionary`; one with `picture_at(p) -> Vector2` (and
## optionally `hold_pick(at)`) makes clicks wait for their pixel.
var view = null
var on_click: Callable
## Waiting clicks, oldest first: {"pressed", "pixel": Vector2i, "left": s, "data"}.
var _clicks: Array = []
## Whether this holds the view's pick (so letting go never frees another owner's hold).
var _holding := false


func _init(p_on_click: Callable) -> void:
	on_click = p_on_click


func waiting() -> bool:
	return not _clicks.is_empty()


## A press (`pressed`) or release at view point `p`; `data` comes back with it. `outside`: the
## pointer is off the world (it is handed on now with no pick). A view whose picks carry no pixel
## (a view without one, or a test's double) hands it on now with its current pick.
func add(pressed: bool, p: Vector2, data = null, outside := false) -> void:
	if view == null or outside:
		on_click.call(pressed, {}, data)
		return
	if not view.has_method("picture_at"):
		on_click.call(pressed, view.free_pick(), data)
		return
	var now: Dictionary = view.free_pick()
	if not now.is_empty() and not now.has("at"):
		on_click.call(pressed, now, data)
		return
	var px: Vector2 = view.picture_at(p)
	var pixel := Vector2i(px) if px.x >= 0.0 and px.y >= 0.0 else Vector2i(-1, -1)
	_clicks.append({"pressed": pressed, "pixel": pixel, "left": WAIT_S, "data": data})
	take()


## Once a frame: the oldest click gives up after `WAIT_S` (all that wait go with it); the ones
## whose pick has come are handed on.
func tick(delta: float) -> void:
	if _clicks.is_empty():
		return
	_clicks[0]["left"] = float(_clicks[0]["left"]) - delta
	if float(_clicks[0]["left"]) <= 0.0:
		drop()
	take()


## Hand on the waiting clicks, oldest first, each once the renderer's pick is the one at its
## own pixel; the view's pick is held at the oldest's pixel meanwhile.
func take() -> void:
	while not _clicks.is_empty():
		var c: Dictionary = _clicks[0]
		var p := {}
		var pixel: Vector2i = c["pixel"]
		if pixel.x >= 0:
			if view == null:
				drop()
				return
			if view.has_method("hold_pick"):
				view.hold_pick(Vector2(pixel))
				_holding = true
			p = view.free_pick()
			if p.get("at") != pixel:
				return
		_clicks.pop_front()
		on_click.call(bool(c["pressed"]), p, c["data"])
	_release()


## Forget the waiting clicks (the tool, the tab or the world changed, or they waited too long).
func drop() -> void:
	_clicks = []
	_release()


func _release() -> void:
	if _holding and view != null and view.has_method("hold_pick"):
		view.hold_pick(Vector2(-1, -1))
	_holding = false
