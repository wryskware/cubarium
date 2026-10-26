extends SceneTree
## LOAD-PROGRESS: the loading screen's bar, headless, against a fake session that reports a
## load's parts the way the real one does (`status().load`) and a fake view whose renderer
## may have the render thread's warm-up counter:
##   godot --headless --path game --script res://tests/load_progress_test.gd
## Checks: across a load from a running world (save, read, rebuild, view) the bar never moves
## back, each part's line is said in order, it follows the read's bytes and the rebuild's
## steps, it ignores a warm-up reading of the last world, follows the counter once it says
## "not ready", and is full only when the new world's first frame arrives; each part's time is
## kept in shell.cfg's [load_s] for the world's size; stored times set the shares of the next
## load, and a size with none uses the fixed defaults. Prints PASS/FAIL lines; exits 0 only if
## all passed.

const MAIN := preload("res://main.tscn")
const Saves := preload("res://ui/saves.gd")
const LoadBar := preload("res://ui/load_bar.gd")

var failures := 0


class FakeSession extends RefCounted:
	var live := true
	var home_path := ""
	var generation := 1
	var rows: Array = []
	var notices: Array = []
	var save_notices: Array = []
	## The autosave asked for waits for `release_save`.
	var held_save := false
	## The load under way, as `Status.load` reports it.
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
		held_save = true
		return ""
	func release_save() -> void:
		held_save = false
		DirAccess.make_dir_recursive_absolute(home_path)
		save_notices.append({"kind": "autosaved", "path": home_path, "requested": true})
	func load_with_home(_path: String, attached: String) -> void:
		held_load = {"home": attached}
		load["part"] = "read"
		load["done"] = 0
		load["total"] = 0
	func finish_load(read_s: float, rebuild_s: float, size: Array) -> void:
		home_path = held_load["home"]
		held_load = {}
		live = true
		generation += 1
		load = {"part": "", "done": 0, "total": 0, "step": "", "size": size, "loads": int(load["loads"]) + 1,
			"read_s": read_s, "rebuild_s": rebuild_s, "bytes": 100}
		notices.append({"kind": "loaded"})


## The render thread's renderer, as far as the shell reads it.
class FakeRenderer extends RefCounted:
	var warm := {"done": 0, "total": 0, "phase": "", "ready": false}
	func warm_progress() -> Dictionary:
		return warm.duplicate()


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
## Every frame's [bar part, target, shown, line] while the screen is up.
var trace: Array = []


func _initialize() -> void:
	run.call_deferred()


func check(ok: bool, what: String) -> void:
	print(("PASS " if ok else "FAIL ") + what)
	if not ok:
		failures += 1


func frames(n: int) -> void:
	for i in n:
		await process_frame
		if main.loading.visible:
			trace.append([main.load_bar.part, main.loading.target, main.loading.shown, main.loading.part_says()])


func rising(rows: Array, col: int) -> bool:
	for i in range(1, rows.size()):
		if rows[i][col] < rows[i - 1][col] - 1e-9:
			return false
	return true


## The lines said, each once, in the order first said.
func lines_said() -> Array:
	var out: Array = []
	for row in trace:
		var kind: String = row[3].get_slice("…", 0)
		if kind != "" and (out.is_empty() or out[-1] != kind):
			out.append(kind)
	return out


func write_meta(slot: String, size: Array) -> void:
	var dir: String = main.saves.path_of(slot)
	DirAccess.make_dir_recursive_absolute(dir)
	var f := FileAccess.open(dir.path_join("meta.json"), FileAccess.WRITE)
	f.store_string(JSON.stringify({"size": size}))
	f.close()


func run() -> void:
	var temp := "/tmp/cubarium-load-progress-%d" % Time.get_ticks_usec()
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
	fake.home_path = main.saves.path_of("World 1 autosave")
	write_meta("World 1 autosave", [64, 32, 16])
	write_meta("World 2", [64, 32, 16])
	write_meta("World 3", [96, 48, 16])
	fake.rows = [{"name": "World 1 autosave", "loadable": true}, {"name": "World 2", "loadable": true},
		{"name": "World 3", "loadable": true}]
	main.close_all()
	await frames(2)

	# --- A load from a running world: save, read, rebuild, view. ---------------------------
	main.load_slot("World 2")
	await frames(3)
	check(main.loading.visible and main.load_bar.parts == ["save", "read", "rebuild", "view"],
		"a load from a running world has four parts: %s" % [main.load_bar.parts])
	var d: Dictionary = LoadBar.DEFAULT_S
	var dsum: float = d["save"] + d["read"] + d["rebuild"] + d["view"]
	check(absf(main.load_bar.shares["view"] - d["view"] / dsum) < 1e-6,
		"with no history the shares are the fixed defaults: %s" % [main.load_bar.shares])
	check(main.loading.part_says().begins_with("Saving this world"), "the save's line: \"%s\"" % main.loading.part_says())
	await frames(5)
	await create_timer(0.3).timeout
	await frames(5)
	var during_save: float = main.loading.target
	check(during_save > 0.0 and during_save < main.load_bar.shares["save"], "the save's time fills within its share: %.3f" % during_save)
	fake.release_save()
	await frames(3)
	check(main.load_bar.part == "read" and main.load_bar.measured.has("save"), "the save done, the read is under way")
	check(main.loading.part_says().begins_with("Reading the save"), "the read's line: \"%s\"" % main.loading.part_says())
	var read_at: float = main.load_bar.shares["save"]
	for done in [0, 25, 50]:
		fake.load["done"] = done
		fake.load["total"] = 100
		await frames(2)
	var want: float = read_at + main.load_bar.shares["read"] * 0.5
	check(absf(main.loading.target - want) < 1e-4, "half the bytes read: half the read's share (%.4f, want %.4f)" % [main.loading.target, want])
	fake.load["done"] = 100
	await frames(2)
	for step in 6:
		fake.load["part"] = "rebuild"
		fake.load["done"] = step
		fake.load["total"] = 6
		fake.load["step"] = ["terrain", "plants", "animals", "living world", "simulation", "first view"][step]
		await frames(2)
		if step == 1:
			check(main.loading.part_says() == "Rebuilding the world… (2 of 6: plants)", "the rebuild's line names its step: \"%s\"" % main.loading.part_says())
	check(main.load_bar.part == "rebuild", "the rebuild is under way")
	var rebuild_at: float = read_at + main.load_bar.shares["read"]
	want = rebuild_at + main.load_bar.shares["rebuild"] * 5.0 / 6.0
	check(absf(main.loading.target - want) < 1e-4, "five of six steps done: five sixths of its share (%.4f, want %.4f)" % [main.loading.target, want])

	# Installed: the last world's warm-up (ready) is not this one's.
	renderer.warm = {"done": 10, "total": 10, "phase": "terrain", "ready": true}
	fake.finish_load(0.5, 1.5, [64, 32, 16])
	await frames(6)
	var view_at: float = rebuild_at + main.load_bar.shares["rebuild"]
	check(main.load_bar.part == "view" and main.loading.part_says() == "Preparing the view…", "the view's line: \"%s\"" % main.loading.part_says())
	check(main.loading.target < view_at + main.load_bar.shares["view"] * 0.5,
		"a ready reading before any \"not ready\" one is ignored (the last world's): %.3f" % main.loading.target)
	renderer.warm = {"done": 6, "total": 10, "phase": "water", "ready": false}
	await frames(3)
	want = view_at + main.load_bar.shares["view"] * 0.6
	check(absf(main.loading.target - want) < 1e-4, "the warm-up counter drives the view's share (%.4f, want %.4f)" % [main.loading.target, want])
	check(main.loading.part_says() == "Preparing the view… (water)", "its phase as a detail: \"%s\"" % main.loading.part_says())
	renderer.warm = {"done": 10, "total": 10, "phase": "", "ready": true}
	await frames(30)
	check(main.loading.visible and main.loading.target < 1.0 and main.loading.shown < 1.0,
		"warmed but no frame yet: not full (%.4f / %.4f)" % [main.loading.target, main.loading.shown])
	check(rising(trace, 1) and rising(trace, 2), "the reading and the drawn bar never move back over the whole load")
	check(lines_said() == ["Saving this world", "Reading the save", "Rebuilding the world", "Preparing the view"],
		"each part's line in order: %s" % [lines_said()])
	view.frame_generation += 1
	await frames(2)
	check(not main.loading.visible and main.load_bar.value == 1.0, "the first frame fills the bar and clears the screen")
	var kept: Dictionary = main.load_estimate_s("64x32x16")
	check(kept.get("read", -1.0) == 0.5 and kept.get("rebuild", -1.0) == 1.5, "the session's read and rebuild times kept: %s" % [kept])
	check(kept.get("save", 0.0) > 0.0 and kept.get("view", 0.0) > 0.0, "the save's and the view's measured times kept: %s" % [kept])
	var cfg := ConfigFile.new()
	check(cfg.load(main.settings_path) == OK and cfg.get_value("load_s", "64x32x16", {}) is Dictionary,
		"shell.cfg has a [load_s] entry for the size")

	# A loaded world whose home is not on disk yet asks for its own autosave ("attach"); the
	# shell is busy until it lands, so let it land before the next load.
	check(fake.held_save, "the loaded world asks for its own autosave")
	fake.release_save()
	await frames(2)
	check(main.busy() == "", "its autosave landed: the shell is free (%s)" % main.busy())

	# --- Stored times set the next load's shares. -------------------------------------------
	main.record_load_s("64x32x16", {"read": 1.0, "rebuild": 1.0, "view": 98.0})
	fake.live = false  # no running world: no save first
	main.load_slot("World 2")
	await frames(2)
	check(not fake.held_load.is_empty(), "with no running world, the load goes straight to the session")
	check(main.load_bar.parts == ["read", "rebuild", "view"], "with no running world, three parts: %s" % [main.load_bar.parts])
	check(absf(main.load_bar.shares["view"] - 0.98) < 1e-6 and absf(main.load_bar.shares["read"] - 0.01) < 1e-6,
		"stored times set the shares: %s" % [main.load_bar.shares])
	fake.finish_load(0.1, 0.1, [64, 32, 16])
	await frames(2)
	view.frame_generation += 1
	await frames(2)
	check(not main.loading.visible, "the second load clears")
	# World 2's autosave dir now exists, so no attach save; release one if the shell asked.
	if fake.held_save:
		fake.release_save()
		await frames(2)

	# A size with no history: the defaults.
	trace.clear()
	fake.live = false  # again no running world (finish_load made one): three parts
	main.load_slot("World 3")
	await frames(2)
	var dsum3: float = d["read"] + d["rebuild"] + d["view"]
	check(not fake.held_load.is_empty(), "the third load goes to the session")
	check(absf(main.load_bar.shares["view"] - d["view"] / dsum3) < 1e-6, "another size's load uses the defaults: %s" % [main.load_bar.shares])
	fake.finish_load(0.1, 0.1, [96, 48, 16])
	await frames(2)
	view.frame_generation += 1
	await frames(2)

	main.queue_free()
	await frames(2)
	Saves.remove_tree(temp)
	Saves.remove_tree(temp.path_join("saves") + ".staging")
	print("LOAD PROGRESS TEST: %d failures" % failures)
	quit(0 if failures == 0 else 1)
