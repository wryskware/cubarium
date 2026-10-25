extends SceneTree
## Frame logging stays opt-in and records the delivery path beside bridge timers.

const View := preload("res://world/world_view.gd")
var failures := 0


func check(ok: bool, message: String) -> void:
	print(("PASS " if ok else "FAIL ") + message)
	if not ok:
		failures += 1


func _initialize() -> void:
	run.call_deferred()


func run() -> void:
	var old_path := OS.get_environment("CUBARIUM_FRAME_LOG")
	var view := View.new()
	view.size = Vector2(8, 8)
	root.add_child(view)
	view.set_process(false)
	var renderer := WorldRenderer.new()
	view.renderer = renderer
	OS.set_environment("CUBARIUM_FRAME_LOG", "")
	view._open_frame_log()
	check(view._frame_log == null, "empty frame-log switch opens no file")
	var path := "user://frame-log-test-%d.jsonl" % view.get_instance_id()
	OS.set_environment("CUBARIUM_FRAME_LOG", path)
	view._open_frame_log()
	check(view._frame_log != null, "frame-log switch opens its destination")
	var bytes := PackedByteArray([20, 40, 60, 255])
	renderer.stage_test_frame(1, 1, bytes, 1, 0)
	view._take_frame()
	check(view.take_ms == view._last_take_ms, "one frame counts its take once")
	check(view.upload_ms == view._last_upload_ms, "one frame counts its upload once")
	check(view._image.get_data() == bytes, "logging preserves the CPU frame bytes")
	view._write_frame_log(0.016)
	# Serialize a handoff observation without making a GPU object in this headless test.
	view.last_frame_path = "gpu"
	view._last_frame_path = "gpu"
	view.frame_path = "verify"
	view._last_handoff_service_ms = 2.0
	view._last_handoff_upload_ms = 3.0
	view._last_cpu_upload_ms = 0.0
	view._last_take_ms = 4.0
	view._last_upload_ms = 3.0
	view._write_frame_log(0.016)
	view._take_frame()
	view._write_frame_log(0.016)
	view._close_frame_log()
	var log := FileAccess.open(path, FileAccess.READ)
	var cpu: Dictionary = JSON.parse_string(log.get_line())
	var gpu: Dictionary = JSON.parse_string(log.get_line())
	var idle: Dictionary = JSON.parse_string(log.get_line())
	log.close()
	check(cpu["took"] and cpu["frame_path"] == "cpu", "CPU delivery is named in JSONL")
	check(gpu["took"] and gpu["frame_path"] == "gpu" and gpu["handoff_mode"] == "verify",
		"GPU delivery and requested verify mode are distinct")
	check(gpu["handoff_service_ms"] == 2.0 and gpu["handoff_upload_ms"] == 3.0
		and gpu["cpu_upload_ms"] == 0.0 and gpu["bridge_ms"] == 9.0,
		"handoff timers and total survive serialization")
	check(not idle["took"] and idle["frame_path"] == "" and idle["take_ms"] == 0.0
		and idle["upload_ms"] == 0.0 and idle["handoff_upload_ms"] == 0.0,
		"an empty take carries no stale delivery or upload timers")
	DirAccess.remove_absolute(path)
	OS.set_environment("CUBARIUM_FRAME_LOG", old_path)
	view.queue_free()
	await process_frame
	print("FRAME LOG TEST: %d failures" % failures)
	quit(0 if failures == 0 else 1)
