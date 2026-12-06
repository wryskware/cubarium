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
	quit(1 if failures > 0 else 0)
