extends SceneTree
## LOAD-FAIL: when the world's graphics could not be prepared (the renderer's render core
## build failed), the player is told so in plain words with the renderer's reason and where
## the log is: on the loading screen's line while it is up, then held in the notices (as a
## warning) once the loading screen has given up; and a slow build says how long it has taken.
## Headless, against a fake session and a fake view whose renderer reports `graphics_state()`
## the way the extension does ({state, waited_s, reason}):
##   godot --headless --path game --script res://tests/load_fail_test.gd
## Prints PASS/FAIL lines; exits 0 only if all passed.

const MAIN := preload("res://main.tscn")
const Saves := preload("res://ui/saves.gd")

const REASON := "GPU validation during core primary: Validation Error"

var failures := 0


class FakeSession extends RefCounted:
	var live := false
	var home_path := ""
	var generation := 1
	var rows: Array = []
	var notices: Array = []
	var save_notices: Array = []
	var load := {"part": "", "done": 0, "total": 0, "step": "", "size": [0, 0, 0], "loads": 0,
		"read_s": 0.0, "rebuild_s": 0.0, "bytes": 0}
	var held_load := {}

	func status() -> Dictionary:
		return {"running": live, "paused": true, "saving": false, "loading": not held_load.is_empty(),
			"generation": generation, "load": load.duplicate()}
	func founding() -> Dictionary:
		return {"state": "done"}
	func home() -> String:
		return home_path if live else ""
	func attach_home(path: String) -> void:
		home_path = path
	func pause() -> void:
		pass
	func resume() -> void:
		pass
	func cancel() -> void:
		pass
	func close() -> void:
		live = false
	func query(kind: String, _args):
		return rows if kind == "saves" else {}
	func query_send(_kind: String, _args) -> int:
		return -1
	func take_reply(_ticket: int):
		return null
	func take_notices() -> Array:
		var result := notices
		notices = []
		return result
	func take_save_notices() -> Array:
		var result := save_notices
		save_notices = []
		return result
	func autosave() -> String:
		return ""
	func release_save() -> void:
		pass
	func load_with_home(_path: String, attached: String) -> void:
		held_load = {"home": attached}
		load["part"] = "read"
	func finish_load(size: Array) -> void:
		home_path = held_load["home"]
		held_load = {}
		live = true
		generation += 1
		load = {"part": "", "done": 0, "total": 0, "step": "", "size": size, "loads": int(load["loads"]) + 1,
			"read_s": 0.1, "rebuild_s": 0.1, "bytes": 100}
		notices.append({"kind": "loaded"})


## The render thread's renderer as the shell reads it: the warm-up counter and the graphics.
class FakeRenderer extends RefCounted:
	var warm := {"done": 0, "total": 0, "phase": "", "ready": false}
	var graphics := {"state": "", "waited_s": 0.0, "reason": ""}
	func warm_progress() -> Dictionary:
		return warm.duplicate()
	func graphics_state() -> Dictionary:
		return graphics.duplicate()


class FakeView extends Node:
	var frame_generation := 7
	var lighting_ready := false
	var input_enabled := true
	var renderer = null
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


var main
var fake: FakeSession


func _initialize() -> void:
	run.call_deferred()


func check(ok: bool, what: String) -> void:
	print(("PASS " if ok else "FAIL ") + what)
	if not ok:
		failures += 1


func frames(n: int) -> void:
	for i in n:
		await process_frame


## The text of the notice held under "graphics", or "".
func held_text() -> String:
	if not main.notices.holding("graphics"):
		return ""
	var panel: Control = main.notices._held["graphics"]
	return panel.get_node("Margin/Text").text


func held_warns() -> bool:
	var panel: Control = main.notices._held["graphics"]
	return panel.get_node("Margin/Text").theme_type_variation == &"WarningText"


func run() -> void:
	var temp := "/tmp/cubarium-load-fail-%d" % Time.get_ticks_usec()
	main = MAIN.instantiate()
	main.saves_root = temp.path_join("saves")
	main.settings_path = temp.path_join("shell.cfg")
	main.quit_hook = func(): pass
	root.add_child(main)
	await frames(2)
	fake = FakeSession.new()
	main.session = fake
	var view := FakeView.new()
	var renderer := FakeRenderer.new()
	view.renderer = renderer
	main.add_child(view)
	main.world_view = view
	var dir: String = main.saves.path_of("World 2")
	DirAccess.make_dir_recursive_absolute(dir)
	var f := FileAccess.open(dir.path_join("meta.json"), FileAccess.WRITE)
	f.store_string(JSON.stringify({"size": [64, 32, 16]}))
	f.close()
	fake.rows = [{"name": "World 2", "loadable": true}]
	main.close_all()
	await frames(2)
	var log_path: String = main.log_file_path()
	check(log_path.is_absolute_path() and log_path.ends_with(".log"), "the log path is a full path to a file: %s" % log_path)

	# --- Words, from the state alone. -------------------------------------------------------
	check(main.graphics_text({}, log_path) == "", "a renderer without the getter: nothing said")
	check(main.graphics_text({"state": "", "waited_s": 99.0, "reason": ""}, log_path) == "", "idle: nothing said")
	check(main.graphics_text({"state": "building", "waited_s": 3.0, "reason": ""}, log_path) == "",
		"a short build (a warm start): nothing said")
	var none_given: String = main.graphics_text({"state": "failed", "waited_s": 0.0, "reason": ""}, log_path)
	check(none_given.contains("could not be prepared") and none_given.contains("no reason given"),
		"a failure without a reason still says so: \"%s\"" % none_given)

	# --- On the loading screen. -------------------------------------------------------------
	main.load_slot("World 2")
	await frames(2)
	check(main.loading.visible, "the load opens the loading screen")
	fake.finish_load([64, 32, 16])
	renderer.graphics = {"state": "building", "waited_s": 3.0, "reason": ""}
	await frames(4)
	check(main.load_bar.part == "view", "installed: the view's part (%s)" % main.load_bar.part)
	check(main.loading.part_says().begins_with("Preparing the view"),
		"a build of 3 s: the view's usual line: \"%s\"" % main.loading.part_says())
	renderer.graphics = {"state": "building", "waited_s": 42.6, "reason": ""}
	await frames(2)
	check(main.loading.part_says() == "Still preparing the graphics… (42 s so far)",
		"a slow build says so, with how long: \"%s\"" % main.loading.part_says())
	renderer.graphics = {"state": "failed", "waited_s": 50.0, "reason": REASON}
	await frames(2)
	var line: String = main.loading.part_says()
	check(line.contains("The graphics could not be prepared"), "a failed build is said in plain words: \"%s\"" % line)
	check(line.contains(REASON), "with the renderer's reason")
	check(line.contains(log_path), "and where the log is")
	check(main.loading.visible, "the loading screen stays up while it says so")
	check(not main.notices.holding("graphics"), "no notice under the loading screen")

	# --- The loading screen gives up: the notice holds it. ----------------------------------
	main.loading_draw_wait_s = 0.0
	await frames(3)
	check(not main.loading.visible, "the loading screen gives up (no frame came)")
	var held := held_text()
	check(held.contains("The graphics could not be prepared") and held.contains(REASON) and held.contains(log_path),
		"the notice says the failure, the reason and the log: \"%s\"" % held)
	check(main.notices.holding("graphics") and held_warns(), "held, as a warning")
	await create_timer(main.notices.SHOWN_S * 2.0 + main.notices.FADE_S + 0.5).timeout
	check(main.notices.holding("graphics"), "it stays (held, not a passing notice)")

	# A slow build once the screen is gone: a plain notice with the time; then drawn: released.
	renderer.graphics = {"state": "building", "waited_s": 200.0, "reason": ""}
	await frames(2)
	check(held_text() == "Still preparing the graphics… (200 s so far)" and not held_warns(),
		"a slow build without the screen: a plain notice with the time: \"%s\"" % held_text())
	renderer.graphics = {"state": "", "waited_s": 0.0, "reason": ""}
	view.frame_generation += 1
	await frames(2)
	check(not main.notices.holding("graphics"), "drawn: the notice is let go")

	main.queue_free()
	await frames(2)
	Saves.remove_tree(temp)
	Saves.remove_tree(temp.path_join("saves") + ".staging")
	print("LOAD FAIL TEST: %d failures" % failures)
	quit(0 if failures == 0 else 1)
