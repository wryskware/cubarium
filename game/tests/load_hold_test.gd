extends SceneTree
## LOAD-HOLD: the shell holds the world still (`session.set_view_hold`) while it waits for a
## world to be shown, headless, against a fake session and a fake view:
##   godot --headless --path game --script res://tests/load_hold_test.gd
## Checks: Continue holds before the load is sent and while the installed world is not drawn,
## and the new world's first frame lets it go; the hold never pauses, resumes or shows the
## paused badge; a failed load, a failed save before a load and a load whose view never draws
## (the loading screen's own give-up wait) each let it go; a founding holds from the pick,
## through the founding, until its first frame, and a founding cancelled lets it go. Prints
## PASS/FAIL lines; exits 0 only if all passed.

const MAIN := preload("res://main.tscn")
const Saves := preload("res://ui/saves.gd")

var failures := 0


class FakeSession extends RefCounted:
	var live := false
	var home_path := ""
	var generation := 0
	var rows: Array = []
	var notices: Array = []
	var save_notices: Array = []
	var fail_autosave := false
	var load_mode := "hold"
	var held_load := {}
	## LOAD-HOLD: the hold as the shell last set it, whether it was on when the load was
	## sent, and the player's pause calls (the hold must make none).
	var held := false
	var held_at_load_send := false
	var pause_calls := 0
	## What `founding()` says: the picker follows it ("founding", "done", "cancelled").
	var founding_state := "done"

	func set_view_hold(on: bool) -> void:
		held = on
	func view_held() -> bool:
		return held
	func status() -> Dictionary:
		return {"running": live, "paused": false, "saving": false, "loading": false, "generation": generation}
	func founding() -> Dictionary:
		return {"state": founding_state}
	func home() -> String:
		return home_path if live else ""
	func attach_home(path: String) -> void:
		home_path = path
	func pause() -> void:
		pause_calls += 1
	func resume() -> void:
		pause_calls += 1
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
	func promote_into(_index: int, path: String) -> String:
		home_path = path
		founding_state = "founding"
		return ""
	## The founding worker finishes and the session installs the world.
	func finish_founding() -> void:
		live = true
		generation += 1
		founding_state = "done"
	func autosave() -> String:
		if fail_autosave:
			save_notices.append({"kind": "autosave_failed", "text": "fixture disk full", "requested": true})
		else:
			DirAccess.make_dir_recursive_absolute(home_path)
			save_notices.append({"kind": "autosaved", "path": home_path, "requested": true})
		return ""
	func load_with_home(_path: String, attached: String) -> void:
		held_at_load_send = held
		if load_mode == "fail":
			notices.append({"kind": "load_failed", "text": "fixture broken save"})
			return
		held_load = {"home": attached}
	func finish_load() -> void:
		home_path = held_load["home"]
		held_load = {}
		live = true
		generation += 1
		notices.append({"kind": "loaded"})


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
	run.call_deferred()


func check(ok: bool, what: String) -> void:
	print(("PASS " if ok else "FAIL ") + what)
	if not ok:
		failures += 1


func frames(n: int) -> void:
	for i in n:
		await process_frame


func run() -> void:
	var temp := "/tmp/cubarium-load-hold-%d" % Time.get_ticks_usec()
	var main = MAIN.instantiate()
	main.saves_root = temp.path_join("saves")
	main.settings_path = temp.path_join("shell.cfg")
	main.quit_hook = func(): pass
	root.add_child(main)
	await frames(2)
	var fake := FakeSession.new()
	main.session = fake
	var view := FakeView.new()
	main.add_child(view)
	main.world_view = view
	for slot in ["World 1 autosave", "World 2"]:
		DirAccess.make_dir_recursive_absolute(main.saves.path_of(slot))
	fake.rows = [{"name": "World 1 autosave", "loadable": true}, {"name": "World 2", "loadable": true}]
	main.open_menu()
	await frames(2)
	check(not fake.held, "nothing is held before a load")

	# Continue: held before the load is sent, through the install, until the first frame.
	main._on_menu("resume")
	check(fake.held_at_load_send, "the hold is on when the load is sent")
	await frames(2)
	check(fake.held and main.loading.visible, "held while the save loads")
	fake.finish_load()
	await frames(3)
	var pauses := fake.pause_calls
	check(main.has_world() and fake.held, "installed but not drawn: still held")
	check(not main.player_paused and not main.paused_label.visible, "the hold is not the player's pause: no paused badge")
	await frames(3)
	check(fake.pause_calls == pauses, "holding makes no pause or resume call")
	view.frame_generation += 1
	await frames(2)
	check(not main.loading.visible and not fake.held, "the new world's first frame lets it go")

	# A failed load lets it go, back to the slots.
	fake.load_mode = "fail"
	main.open_menu()
	main._on_menu("load")
	await frames(1)
	main.load_slot("World 2")
	check(fake.held, "a slot's Load holds at once (the running world saved first)")
	await frames(4)
	check(not main.loading.visible and not fake.held, "a failed load lets it go")

	# A failed save before the load lets it go.
	fake.fail_autosave = true
	main.load_slot("World 2")
	check(fake.held, "held while the world saves before the load")
	await frames(4)
	check(not main.loading.visible and not fake.held, "a failed save before the load lets it go")
	fake.fail_autosave = false
	fake.load_mode = "hold"
	main.close_all()

	# A load whose view never draws (a lost device, a renderer that draws nothing): the loading
	# screen's own give-up wait ends it, and the hold with it.
	main.load_slot("World 2")
	await frames(4)
	fake.finish_load()
	await frames(3)
	check(fake.held and main.loading.visible, "installed, never drawn: held")
	main.loading_draw_wait_s = 0.0
	await frames(2)
	check(not main.loading.visible and not fake.held, "the screen's give-up wait lets it go")
	main.loading_draw_wait_s = main.LOADING_DRAW_WAIT_S
	main.close_all()

	# A founding: held from the pick, while the picker follows it, until its first frame. The
	# picker is set following it as its own pick does (`_pick`), then left to itself.
	main.open_menu()
	main.picker.set("_found_generation", fake.generation)
	check(main.found_candidate(0) == "", "a candidate is founded")
	main.picker.set("_founding", true)
	check(fake.held, "held from the pick, before the founded world installs")
	await frames(3)
	check(fake.held and not main.loading.visible, "held while the picker founds")
	fake.finish_founding()
	await frames(3)
	check(fake.held and main.loading.visible, "founded and installed: the loading screen holds it on")
	view.frame_generation += 1
	await frames(2)
	check(not main.loading.visible and not fake.held, "its first frame lets it go")

	# A founding cancelled lets it go.
	main.close_all()
	main.open_menu()
	main.picker.set("_found_generation", fake.generation)
	check(main.found_candidate(0) == "", "a second pick")
	main.picker.set("_founding", true)
	await frames(2)
	check(fake.held, "held while it founds")
	fake.founding_state = "cancelled"
	await frames(3)
	check(not main.picker.is_founding() and not fake.held, "a founding cancelled lets it go")

	main.queue_free()
	await frames(2)
	Saves.remove_tree(temp)
	Saves.remove_tree(temp.path_join("saves") + ".staging")
	print("LOAD HOLD TEST: %d failures" % failures)
	quit(0 if failures == 0 else 1)
