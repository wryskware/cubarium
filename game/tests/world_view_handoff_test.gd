extends SceneTree
## HANDOFF-FIX: the view's side of the GPU frame handoff when something fails, headless (no
## RenderingDevice: only the decisions that touch none). A frame in a slot the view cannot
## draw turns the handoff off and comes from its bytes, or keeps the last picture; pending
## comparisons are keyed by (generation, serial); the fault-injection switch parses.
## Run headless: godot --headless --path game --script res://tests/world_view_handoff_test.gd

const View := preload("res://world/world_view.gd")
var failures := 0


class RendererStub:
	extends RefCounted
	var disabled: Array = []
	var released: Array = []
	func handoff_disable(why: String) -> void:
		disabled.append(why)
	func handoff_state() -> String:
		return "off: " + str(disabled[0]) if not disabled.is_empty() else "on"
	func handoff_release(gen: int, slot: int, serial: int) -> bool:
		released.append([gen, slot, serial])
		return true
	func handoff_checked(_same: bool) -> void:
		pass
	func detach() -> void:
		pass


func check(ok: bool, message: String) -> void:
	print(("PASS " if ok else "FAIL ") + message)
	if not ok:
		failures += 1


func _initialize() -> void:
	run.call_deferred()


func run() -> void:
	# Comparisons of two generations whose serials coincide never take each other's bytes.
	var view: Control = View.new()
	view._verify_bytes[Vector2i(1, 5)] = PackedByteArray([1, 1])
	view._verify_bytes[Vector2i(2, 5)] = PackedByteArray([2, 2])
	view._verified(PackedByteArray([2, 2]), 2, 5)
	view._verified(PackedByteArray([1, 1]), 1, 5)
	check(view.verify_same == 2 and view.verify_differ == 0, "serial 5 of generations 1 and 2 each compared with its own bytes")
	check(view._verify_bytes.is_empty(), "both comparisons settled")
	view._verified(PackedByteArray([9]), 1, 5)
	check(view.verify_same == 2 and view.verify_differ == 0, "a late or repeated callback compares nothing")

	# A slot frame the view has no texture for: the handoff goes off. The slot is not given
	# back on the spot (its acquire is on Godot's queue): only the GPU-done callback gives it
	# back, and here that registration fails too (the fault switch), so it stays Godot's.
	var stub := RendererStub.new()
	view.renderer = stub
	view._fault_at = 1
	var drawn: bool = view._handoff_upload({"slot": 0, "slot_gen": 3, "slot_serial": 1}, 4, 4)
	check(drawn, "no bytes: nothing to draw from, the last picture stays")
	check(not stub.disabled.is_empty(), "the handoff is off (%s)" % [stub.disabled])
	check(stub.released.is_empty(), "the slot is not given back without Godot's GPU-done callback")
	check(view.handoff_state.begins_with("off"), "the view reports it off")
	check(view.last_frame_path != "gpu" and view.handoff_frames == 0, "not counted as a GPU frame")
	view._fault_at = 2
	drawn = view._handoff_upload({"slot": 0, "slot_gen": 3, "slot_serial": 2, "rgba": PackedByteArray([0, 0, 0, 0])}, 1, 1)
	check(not drawn, "a frame with bytes is drawn from them (the CPU path)")

	# The fault-injection switch.
	check(View.fault_frame("download:30") == 30, "download:30 fails the 30th slot frame's download")
	for bad in ["", "download", "download:0", "download:x", "upload:3"]:
		check(View.fault_frame(bad) == -1, "'%s' injects nothing" % bad)

	view.renderer = null
	view.free()
	print("WORLD VIEW HANDOFF TEST: %d failures" % failures)
	quit(0 if failures == 0 else 1)
