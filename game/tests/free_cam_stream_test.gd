extends SceneTree
## RENDER-TESTS-B: the B key toggles the free camera's falling water between the soft sheet
## and RC-WATER's flat rule (APP-FRAME, Wrysk 2026-10-20: "put it under a toggle") and does
## nothing else to the look: against a renderer stub that records every call, headless.
##   godot --headless --path game --script res://tests/free_cam_stream_test.gd
## Rejects a toggle that also resets, re-frames or re-sends the rest of the look, one that
## acts with the free camera off or on a key repeat, and a stream choice lost when the free
## camera is turned off and on again.

const View := preload("res://world/world_view.gd")
var failures := 0


class RendererStub:
	extends RefCounted
	var calls: Array = []
	func set_camera(_zoom: float, _center: Vector2, _screen: Vector2i) -> void:
		pass
	func take_frame():
		return null
	func pick(_x: int, _y: int, _radius: float) -> int:
		return -1
	func detach() -> void:
		pass
	func set_free(on: bool) -> void:
		calls.append(["set_free", on])
	func free_set_size(s: Vector2i) -> void:
		calls.append(["free_set_size", s])
	func free_follow(id: int) -> void:
		calls.append(["free_follow", id])
	func free_set_stream(stream: String) -> String:
		calls.append(["free_set_stream", stream])
		return ""
	func free_set_pointer(_at: Vector2, _radius: float) -> void:
		pass
	func free_reset() -> void:
		calls.append(["free_reset"])


func check(ok: bool, message: String) -> void:
	print(("PASS " if ok else "FAIL ") + message)
	if not ok:
		failures += 1


func _initialize() -> void:
	run.call_deferred()


func press(view: Control, k: Key, echo := false, pressed := true) -> void:
	var e := InputEventKey.new()
	e.physical_keycode = k
	e.keycode = k
	e.pressed = pressed
	e.echo = echo
	view._unhandled_key_input(e)


func run() -> void:
	root.size = Vector2i(800, 600)
	var view: Control = View.new()
	view.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	root.add_child(view)
	await process_frame
	var r := RendererStub.new()
	view.renderer = r
	view.raster_size = Vector2i(800, 600)

	press(view, KEY_B)
	check(r.calls.is_empty(), "B with the free camera off does nothing (%s)" % [r.calls])

	view.set_free_camera(true)
	var streams := r.calls.filter(func(c): return c[0] == "free_set_stream")
	check(streams.is_empty(), "turning the free camera on keeps the default stream unsent (%s)" % [r.calls])

	r.calls.clear()
	press(view, KEY_B)
	check(r.calls == [["free_set_stream", "flat"]], "B sends the flat rule and nothing else (%s)" % [r.calls])
	r.calls.clear()
	press(view, KEY_B, true)
	press(view, KEY_B, false, false)
	check(r.calls.is_empty(), "a repeat or a release of B does nothing (%s)" % [r.calls])
	press(view, KEY_B)
	check(r.calls == [["free_set_stream", "sheet"]], "B again sends the sheet back and nothing else (%s)" % [r.calls])

	press(view, KEY_B)
	r.calls.clear()
	view.set_free_camera(false)
	view.set_free_camera(true)
	var on_at := r.calls.find(["set_free", true])
	var flat_at := r.calls.find(["free_set_stream", "flat"])
	check(on_at >= 0 and flat_at > on_at, "the flat rule chosen before V off and on is sent again after the camera is on (%s)" % [r.calls])

	print("RESULT ", "PASS" if failures == 0 else "FAIL %d" % failures)
	view.renderer = null
	view.queue_free()
	quit(1 if failures > 0 else 0)
