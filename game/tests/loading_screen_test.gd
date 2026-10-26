extends SceneTree
## UI-LOAD: the loading screen, headless, against a fake session and a fake view (no terrain,
## no world ticks):
##   godot --headless --path game --script res://tests/loading_screen_test.gd
## Checks: a click on the title's Continue puts the loading screen up at once, naming the
## save; while the load is pending a click on a shell button does nothing, Esc and the arrow
## keys reach nothing behind it and the focus stays on it; it stays up after the world is
## installed until the view draws a frame of a new world, then clears; a failed load clears
## it, back to the slots screen it was asked from, with the reason in a notice; a failed save
## before a load clears it too; a founded new world shows it until drawn. Prints PASS/FAIL
## lines; exits 0 only if all passed.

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
	## What the next load does: "hold" (its notice waits for `finish_load`), "fail".
	var load_mode := "hold"
	var held_load := {}

	func status() -> Dictionary:
		return {"running": live, "paused": true, "saving": false, "loading": false, "generation": generation}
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
	func promote_into(_index: int, path: String) -> String:
		home_path = path
		live = true
		generation += 1
		return ""
	func autosave() -> String:
		if fail_autosave:
			save_notices.append({"kind": "autosave_failed", "text": "fixture disk full", "requested": true})
		else:
			DirAccess.make_dir_recursive_absolute(home_path)
			save_notices.append({"kind": "autosaved", "path": home_path, "requested": true})
		return ""
	func load_with_home(_path: String, attached: String) -> void:
		if load_mode == "fail":
			notices.append({"kind": "load_failed", "text": "fixture broken save"})
			return
		held_load = {"home": attached}
	## The held load installs its world.
	func finish_load() -> void:
		home_path = held_load["home"]
		held_load = {}
		live = true
		generation += 1
		notices.append({"kind": "loaded"})


## The view, as far as the shell asks it: which world its newest frame shows.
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


## Where `c`'s centre is on the window (the shell's canvas is scaled to fit).
func centre_of(c: Control) -> Vector2:
	return c.get_global_transform_with_canvas() * (c.size / 2.0)


func click(at: Vector2) -> void:
	for pressed in [true, false]:
		var e := InputEventMouseButton.new()
		e.button_index = MOUSE_BUTTON_LEFT
		e.pressed = pressed
		e.position = at
		e.global_position = at
		root.push_input(e)
		await process_frame


func key(k: Key) -> void:
	for pressed in [true, false]:
		var e := InputEventKey.new()
		e.keycode = k
		e.physical_keycode = k
		e.pressed = pressed
		root.push_input(e)
		await process_frame


func run() -> void:
	var temp := "/tmp/cubarium-loading-screen-%d" % Time.get_ticks_usec()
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
	var chosen: Array = []
	main.menu.chosen.connect(func(item): chosen.append(item))
	var cont: Control = main.menu.buttons["resume"]
	var load_button: Control = main.menu.buttons["load"]
	var load_at := centre_of(load_button)
	check(main.menu.visible and not cont.disabled, "the title offers Continue")
	check(not main.loading.visible, "no loading screen before a load")

	# Continue, clicked: the loading screen is up at once, naming the save.
	await click(centre_of(cont))
	await frames(1)
	check(chosen == ["resume"], "the click reached Continue: %s" % [chosen])
	check(main.loading.visible and main.loading_says().contains("World 1 autosave"),
		"Continue puts the loading screen up, naming the save: \"%s\"" % main.loading_says())
	check(not main.menu.visible, "the title menu is hidden under it")

	# While it is pending: nothing behind it can be clicked, reached by keys, or focused.
	main.menu.visible = true  # a screen left under it, to aim at
	await frames(1)
	chosen.clear()
	await click(load_at)
	await frames(1)
	check(chosen.is_empty() and not main.slots.visible, "a click on a shell button (Load) does nothing while loading: %s" % [chosen])
	await key(KEY_ESCAPE)
	await key(KEY_DOWN)
	await key(KEY_TAB)
	await key(KEY_ENTER)
	await frames(1)
	check(chosen.is_empty() and main.loading.visible, "Esc, arrows, Tab and Enter reach nothing behind it")
	check(root.gui_get_focus_owner() == main.loading, "the focus stays on the loading screen: %s" % [root.gui_get_focus_owner()])
	main.menu.visible = false

	# The world installed: still up until the view draws a frame of the new world.
	fake.finish_load()
	await frames(3)
	check(main.has_world() and main.loading.visible, "installed but not drawn yet: the screen stays")
	view.frame_generation += 1
	await frames(2)
	check(not main.loading.visible, "the new world's first frame clears it")
	check(not main.overlay_open(), "nothing covers the world after the load")

	# A failed load from the slots screen (the running world saved first): it clears, back to
	# the slots, saying why.
	fake.load_mode = "fail"
	main.open_menu()
	main._on_menu("load")
	await frames(1)
	check(main.slots.visible, "the menu's Load opens the slots")
	main.load_slot("World 2")
	check(main.loading.visible and main.loading_says().contains("World 2"), "a slot's Load puts the screen up at once: \"%s\"" % main.loading_says())
	check(not main.slots.visible, "the slots are hidden under it")
	await frames(4)
	check(not main.loading.visible, "a failed load clears it")
	check(main.slots.visible, "back to the slots it was asked from")
	check(main.notices.said.any(func(t): return t.begins_with("Couldn't load \"World 2\"") and t.contains("fixture broken save")),
		"the reason is said: %s" % [main.notices.said.slice(-2)])

	# The save before a load failing clears it too.
	fake.fail_autosave = true
	main.load_slot("World 2")
	await frames(4)
	check(not main.loading.visible and main.slots.visible, "a failed save before the load clears it, back to the slots")
	check(main.notices.said.any(func(t): return t.contains("fixture disk full")), "and says why")
	fake.fail_autosave = false
	main.close_all()

	# A founded new world: up until the view draws it.
	fake.live = false
	main.open_menu()
	check(main.found_candidate(0) == "", "a candidate is founded")
	main.on_founded({})
	await frames(2)
	var home: String = fake.home_path.get_file()
	check(main.loading.visible and main.loading_says().contains(home), "a new world shows the screen, naming it: \"%s\"" % main.loading_says())
	view.frame_generation += 1
	await frames(2)
	check(not main.loading.visible, "its first frame clears it")

	main.queue_free()
	await frames(2)
	Saves.remove_tree(temp)
	Saves.remove_tree(temp.path_join("saves") + ".staging")
	print("LOADING SCREEN TEST: %d failures" % failures)
	quit(0 if failures == 0 else 1)
