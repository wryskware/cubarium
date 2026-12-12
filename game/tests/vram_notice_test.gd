extends SceneTree
## COVER-FAULTS: the `--print-world-fps` line says OUT OF VRAM only while the card is short:
## a free frame faulted within the line's span, or the fit stands below full settings. A
## fault the fit recovered from at full settings leaves the line plain.
## `godot --headless --path game --script res://tests/vram_notice_test.gd`

const View := preload("res://world/world_view.gd")
var failures := 0


func check(ok: bool, message: String) -> void:
	print(("PASS " if ok else "FAIL ") + message)
	if not ok:
		failures += 1


func stats(frames: int, faults: int, step: int) -> Dictionary:
	return {"free_frames": frames, "adoptions": 0, "vram_mib": 4000.0, "vram_peak_mib": 5000.0,
		"free_faults": faults, "free_fit_step": step}


func _initialize() -> void:
	var said := func(s0: Dictionary, s1: Dictionary) -> bool:
		return View.world_fps_line(s0, s1, 1.0, 60.0).contains("OUT OF VRAM")
	check(not said.call(stats(0, 0, 0), stats(60, 0, 0)), "no fault: no notice")
	check(said.call(stats(0, 0, 0), stats(60, 1, 0)), "a fault within the second: the notice")
	check(said.call(stats(0, 1, 2), stats(60, 1, 2)), "no new fault but the fit below full settings: the notice")
	check(not said.call(stats(0, 1, 0), stats(60, 1, 0)), "an old fault recovered at full settings: no notice")

	var start := {"free_frames": 240, "frames_shown": 100, "adoptions": 10}
	var end := {"free_frames": 400, "frames_shown": 190, "adoptions": 17}
	var line := View.world_fps_line(start, end, 2.0, 60.0)
	check(line.begins_with("world fps: 80.0 camera pictures/s rendered, 45.0 pictures/s accepted by Godot")
			and line.contains("3.50 world versions/s") and line.contains("Godot loop 60 fps"),
			"the renderer can finish more pictures than the view accepts")
	end["frames_shown"] = start["frames_shown"]
	line = View.world_fps_line(start, end, 2.0, 60.0)
	check(line.begins_with("world fps: 80.0 camera pictures/s rendered, 0.0 pictures/s accepted by Godot"),
			"no fresh picture accepted")
	quit(1 if failures > 0 else 0)
