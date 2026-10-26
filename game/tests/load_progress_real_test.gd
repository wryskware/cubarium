extends SceneTree
## LOAD-PROGRESS against the real session: a terrarium (the smallest world, 256 x 128 x 48)
## is founded, saved as a snapshot, and loaded from the slots while it runs, so the load has
## all four parts (the running world saved, the save read, the world rebuilt, the view). The
## view is a stand-in whose first frame of the new world comes when this script says (the
## render core does not run headless):
##   godot --headless --path game --script res://tests/load_progress_real_test.gd
## Checks: the bar never moves back across the real load; it is below full while the world
## is installed but not drawn; the first frame fills it and clears the screen; shell.cfg's
## [load_s] keeps this size's part times, the read and rebuild as the session measured them.
##
## With `-- --frames DIR` (run with a renderer, on a private display) it also writes every
## frame of the loading screen to DIR/NNNNN.png and their times to DIR/times.txt, for an MP4;
## `--hold S` keeps the stand-in view from drawing for S seconds (default 4).

const MAIN := preload("res://main.tscn")
const Saves := preload("res://ui/saves.gd")
const TIMEOUT_S := 240.0

var failures := 0
var main
var frames_dir := ""
var hold_s := 4.0
var trace: Array = []
var _shot := 0
var _times: Array = []
var _t0 := 0


class FakeView extends Node:
	var frame_generation := 7
	var lighting_ready := false
	var input_enabled := true
	func reset_framing() -> void:
		pass
	func stop_follow() -> void:
		pass
	func set_highlight(_id: int) -> void:
		pass
	func follow(_id: int) -> void:
		pass
	func capture(_size: Vector2i) -> Image:
		return null


func _initialize() -> void:
	var args := OS.get_cmdline_user_args()
	for i in args.size() - 1:
		match args[i]:
			"--frames": frames_dir = args[i + 1]
			"--hold": hold_s = float(args[i + 1])
	run.call_deferred()


func check(ok: bool, what: String) -> void:
	print(("PASS " if ok else "FAIL ") + what)
	if not ok:
		failures += 1


func frame() -> void:
	await process_frame
	if main.loading.visible:
		trace.append([main.load_bar.part, main.loading.target, main.loading.shown, main.loading.part_says()])
		if frames_dir != "":
			await RenderingServer.frame_post_draw
			root.get_texture().get_image().save_png(frames_dir.path_join("%05d.png" % _shot))
			_times.append((Time.get_ticks_msec() - _t0) / 1000.0)
			_shot += 1


func frames(n: int) -> void:
	for i in n:
		await frame()


func until(cond: Callable, seconds: float) -> bool:
	var end := Time.get_ticks_msec() + int(seconds * 1000)
	while not cond.call():
		if Time.get_ticks_msec() > end:
			return false
		await frame()
	return true


func rising(col: int) -> bool:
	for i in range(1, trace.size()):
		if trace[i][col] < trace[i - 1][col] - 1e-9:
			return false
	return true


func run() -> void:
	if frames_dir != "":
		DirAccess.make_dir_recursive_absolute(frames_dir)
	var temp := "/tmp/cubarium-load-progress-real-%d" % Time.get_ticks_usec()
	main = MAIN.instantiate()
	main.saves_root = temp.path_join("saves")
	main.settings_path = temp.path_join("shell.cfg")
	main.quit_hook = func(): pass
	root.add_child(main)
	await frames(2)
	var view := FakeView.new()
	main.add_child(view)
	# The real view stays in the tree (as the shell's other tests leave it), hidden and
	# detached, so no renderer starts on the world (this test needs no GPU).
	if main.world_view.has_method("detach"):
		main.world_view.detach()
	if main.world_view is CanvasItem or main.world_view is Node3D:
		main.world_view.visible = false
	main.world_view = view
	main.close_all()
	var session = main.session
	var config := ProjectSettings.globalize_path("res://").path_join("../config/desktop/terrarium.toml").simplify_path()
	check(session.generate_candidates({"config": config, "seed": "5"}, 1) == "", "a terrarium candidate is drawn")
	check(await until(func(): return session.candidates().size() == 1 and session.candidates()[0]["state"] != "generating", TIMEOUT_S),
		"the candidate is ready")
	var home: String = main.saves.path_of(main.saves.new_home())
	check(session.promote_into(0, home) == "", "it is being founded")
	check(await until(func(): return session.status()["running"], TIMEOUT_S), "the world runs")
	check(main.save_slot("Snap") == "", "a snapshot is asked for")
	check(await until(func(): return main.pending_save.is_empty() and main.saves.exists("Snap"), 60.0), "the snapshot is saved")
	check(await until(func(): return main.busy() == "", 60.0), "nothing else is saving")

	# The load, from the running world: its autosave first.
	trace.clear()
	_t0 = Time.get_ticks_msec()
	var generation: int = session.status()["generation"]
	main.load_slot("Snap")
	await frame()
	check(main.loading.visible and main.load_bar.parts == ["save", "read", "rebuild", "view"],
		"the load has four parts: %s" % [main.load_bar.parts])
	check(await until(func(): return session.status()["generation"] > generation and main.load_bar.part == "view", 120.0),
		"the snapshot is installed and the view is being prepared")
	var installed_at := Time.get_ticks_msec()
	while Time.get_ticks_msec() - installed_at < int(hold_s * 1000):
		await frame()
	check(main.loading.visible and main.loading.target < 1.0 and main.loading.shown < 1.0,
		"installed, not drawn: the bar is not full (%.4f / %.4f)" % [main.loading.target, main.loading.shown])
	view.frame_generation += 1
	await frames(2)
	check(not main.loading.visible and main.load_bar.value == 1.0, "the first frame fills the bar and clears the screen")
	check(trace.size() > 2 and rising(1) and rising(2), "the bar never moved back across the real load (%d frames)" % trace.size())
	var seen: Array = []
	for row in trace:
		if seen.is_empty() or seen[-1] != row[0]:
			seen.append(row[0])
	check(seen.front() == "save" and seen.back() == "view", "its parts in order, from the save to the view: %s" % [seen])
	var l: Dictionary = session.status()["load"]
	var key := "%dx%dx%d" % [l["size"][0], l["size"][1], l["size"][2]]
	var kept: Dictionary = main.load_estimate_s(key)
	check(absf(kept.get("read", -1.0) - snappedf(l["read_s"], 0.001)) < 1e-6
		and absf(kept.get("rebuild", -1.0) - snappedf(l["rebuild_s"], 0.001)) < 1e-6,
		"[load_s] %s keeps the session's read and rebuild times: %s vs %s" % [key, kept, l])
	check(kept.get("save", 0.0) > 0.0 and kept.get("view", 0.0) >= hold_s * 0.9, "and the save's and the view's: %s" % [kept])
	print("LOAD TIMES ", key, " ", kept, " bytes ", l.get("bytes"))

	if frames_dir != "":
		var f := FileAccess.open(frames_dir.path_join("times.txt"), FileAccess.WRITE)
		for t in _times:
			f.store_line("%.4f" % t)
		f.close()
	main.queue_free()
	await process_frame
	await process_frame
	Saves.remove_tree(temp)
	Saves.remove_tree(temp.path_join("saves") + ".staging")
	print("LOAD PROGRESS REAL TEST: %d failures" % failures)
	quit(0 if failures == 0 else 1)
