extends SceneTree
## HANDOFF-LAND: the view's own GPU handoff objects on a real RenderingDevice (Vulkan, a GPU):
## `_handoff_objects` makes the 4-byte "frame finished" buffer and the 1x1 arming texture, a
## slot-sized texture can be cleared and copied into the arming texture (how a slot is armed),
## and the buffer's download calls back (how the view learns a frame finished). 82cf7ef3 found
## the arming texture's line deleted, which turned every run's handoff off; this fails on that.
## Needs a GPU, never headless: scripts/hidden.sh scripts/run-game.sh --script res://tests/world_view_handoff_gpu_test.gd

const View := preload("res://world/world_view.gd")
var failures := 0
var called_back := false


func check(ok: bool, message: String) -> void:
	print(("PASS " if ok else "FAIL ") + message)
	if not ok:
		failures += 1


func _initialize() -> void:
	run.call_deferred()


func _done(_data: PackedByteArray) -> void:
	called_back = true


func run() -> void:
	var rd := RenderingServer.get_rendering_device()
	check(rd != null, "a RenderingDevice (driver %s)" % RenderingServer.get_current_rendering_driver_name())
	if rd == null:
		quit(1)
		return
	var view: Control = View.new()
	view._rd = rd
	var why: String = view._handoff_objects()
	check(why == "", "the handoff's objects are made (%s)" % why)
	check(view._tick.is_valid(), "the frame-finished buffer is valid")
	check(view._scratch.is_valid(), "the arming texture is valid")

	var fmt := RDTextureFormat.new()
	fmt.format = RenderingDevice.DATA_FORMAT_R8G8B8A8_UNORM
	fmt.width = 8
	fmt.height = 8
	fmt.usage_bits = (RenderingDevice.TEXTURE_USAGE_SAMPLING_BIT | RenderingDevice.TEXTURE_USAGE_CAN_COPY_FROM_BIT
		| RenderingDevice.TEXTURE_USAGE_CAN_COPY_TO_BIT)
	var slot := rd.texture_create(fmt, RDTextureView.new(), [])
	check(slot.is_valid(), "a slot-like texture")
	if slot.is_valid() and view._scratch.is_valid():
		check(rd.texture_clear(slot, Color(0, 0, 0, 0), 0, 1, 0, 1) == OK, "the slot is cleared")
		check(rd.texture_copy(slot, view._scratch, Vector3.ZERO, Vector3.ZERO, Vector3(1, 1, 1), 0, 0, 0, 0) == OK,
			"the slot is copied into the arming texture")
	if view._tick.is_valid():
		check(rd.buffer_get_data_async(view._tick, _done, 0, 4) == OK, "the frame-finished download is asked")
		for i in 60:
			if called_back:
				break
			await process_frame
		check(called_back, "the frame-finished download called back within 60 frames")

	for rid in [slot, view._tick, view._scratch]:
		if rid.is_valid():
			rd.free_rid(rid)
	view._tick = RID()
	view._scratch = RID()
	view.free()
	print("world_view_handoff_gpu_test: %d failure(s)" % failures)
	quit(1 if failures > 0 else 0)
