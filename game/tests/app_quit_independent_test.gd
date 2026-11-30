extends SceneTree
## APP-QUIT-TESTS: an independent check that no way out of the app drops map work silently.
##
##   godot --headless --path game --script res://tests/app_quit_independent_test.gd -- [--maps DIR]
##
## Expectations come from the requirement, not from the code: with unsaved map work, every
## quit request (the shell's request_quit, the window's close request as Godot delivers it)
## asks and never quits on its own; asking again while the question is open neither quits
## nor leaves a second question behind; Cancel keeps the edit; confirming quits exactly once;
## and work still in flight (a generate, a populate, a brush step, a stroke not yet sent, a
## pending edit) counts as unsaved even before the session marks the map dirty.
##
## Part A drives the real extension's map session on the smallest catalog size. Part B swaps
## the editor onto the scripted map session (tests/map_session_fake.gd), whose operations
## stay in flight until the test completes them, so "in flight" is controlled, not timed.

const Fake := preload("res://tests/map_session_fake.gd")

class ViewDouble extends RefCounted:
	var frame_generation := 0
	var lighting_ready := true
	var tool = null
	var pick := {}
	func set_free_camera(_on: bool) -> void:
		pass
	func reset_framing() -> void:
		frame_generation += 1
	func free_pick() -> Dictionary:
		return pick.duplicate()
	func capture(size: Vector2i) -> Image:
		var image := Image.create_empty(size.x, size.y, false, Image.FORMAT_RGBA8)
		image.fill(Color(0.2, 0.4, 0.6))
		return image

const QUESTION := "unsaved changes"

var failures := 0
var main
var editor
var view
var fake
var maps := ""
var quits := 0


func _initialize() -> void:
	var args := OS.get_cmdline_user_args()
	var at := args.find("--maps")
	maps = args[at + 1] if at >= 0 and at + 1 < args.size() else OS.get_cache_dir().path_join("app-quit-independent-test")
	run.call_deferred()


func check(ok: bool, what: String) -> void:
	print(("PASS " if ok else "FAIL ") + what)
	if not ok:
		failures += 1


func frames(n: int) -> void:
	for i in n:
		await process_frame


## Frames until `cond` holds, the editor refreshed each frame; false after `timeout_s`.
func until(cond: Callable, timeout_s := 60.0) -> bool:
	var end := Time.get_ticks_msec() + int(timeout_s * 1000.0)
	while not cond.call():
		if Time.get_ticks_msec() >= end:
			return false
		await process_frame
		editor.refresh()
	return true


func idle() -> bool:
	return await until(func(): return not editor._working() and editor.edit_tickets.is_empty())


func asking() -> bool:
	return main.dialog.is_open() and main.dialog._message.text.contains(QUESTION)


## The window's close request as Godot delivers it: propagated down the tree from the root.
func close_window() -> void:
	root.propagate_notification(Node.NOTIFICATION_WM_CLOSE_REQUEST)


func run() -> void:
	root.size = Vector2i(1920, 1080)
	main = load("res://main.tscn").instantiate()
	main.settings_path = maps.path_join("shell.cfg")
	main.saves_root = maps.path_join("world-saves")
	main.quit_hook = func(): quits += 1
	root.add_child(main)
	main.world_view.set_process(false)
	await frames(2)
	# Without this Godot ends the app right after the close notification, whatever the shell asks.
	check(not auto_accept_quit, "the shell takes the window's close request itself (auto_accept_quit off)")
	editor = main.map_editor
	view = ViewDouble.new()
	_clear(maps.path_join("maps"))
	editor.maps_root = maps.path_join("maps")
	editor.setup(main.session, view)
	if editor.using_fake:
		check(false, "the real extension's map session is present")
	else:
		await part_a()
	await part_b()
	print("APP QUIT INDEPENDENT %s (%d failures)" % ["OK" if failures == 0 else "FAILED", failures])
	main.queue_free()
	await process_frame
	quit(0 if failures == 0 else 1)


## Part A: the real map session. A saved map, one edit, then every way of asking to quit.
func part_a() -> void:
	main.menu.buttons["map"].pressed.emit()
	await frames(2)
	check(main.editor_mode, "A: the map editor is open")
	var smallest := 0
	for i in editor.sizes.size():
		var a: Array = editor.sizes[i]["size"]
		var b: Array = editor.sizes[smallest]["size"]
		if a[0] * a[1] * a[2] < b[0] * b[1] * b[2]:
			smallest = i
	editor.size_choice.index = smallest
	editor.ground.text = ""
	editor.blank()
	check(await idle(), "A: Blank finishes")
	editor.show_tab("Map")
	editor.map_name.text = "Independent quit"
	editor.save_map(true)
	check(await idle() and not editor.unsaved(), "A: the blank map is saved and nothing is unsaved")
	var terrain: String = editor.maps_root.path_join("Independent quit").path_join("terrain.bin")
	var clean := FileAccess.get_file_as_bytes(terrain)

	editor.edit({"op": "paint", "material": "rock", "depth": 1, "radius": 1, "stroke": 1,
		"samples": [[2, 2, 1]], "dt_s": 0.1, "end": true})
	check(await idle() and editor.notices.is_empty() and editor.unsaved(), "A: one paint edit lands and leaves the map unsaved")

	# The close request asks; asking again (close again, then the shell's quit) while the
	# question is open quits nothing and leaves one question, which one Cancel closes.
	close_window()
	await frames(3)
	check(asking() and quits == 0, "A: closing the window with an unsaved edit asks and does not quit")
	close_window()
	await frames(2)
	main.request_quit()
	await frames(3)
	check(quits == 0 and not main.quit_after_save and asking(),
		"A: a second close and a quit while the question is open do not quit (quits %d)" % quits)
	main.dialog.cancel()
	await frames(10)
	check(not main.dialog.is_open() and quits == 0 and not main.quit_after_save,
		"A: one Cancel leaves no question behind and nothing quits afterwards")
	check(main.editor_mode and editor.visible and editor.unsaved(), "A: after Cancel the editor is open and still unsaved")

	# The edit survived Cancel: saving now writes a terrain that differs from the clean one,
	# and with it saved, quitting asks nothing.
	editor.save_map(true)
	check(await idle() and not editor.unsaved(), "A: saving after Cancel clears the unsaved state")
	var after := FileAccess.get_file_as_bytes(terrain)
	check(not clean.is_empty() and not after.is_empty() and after != clean,
		"A: the edit kept through Cancel is in the saved terrain")
	main.request_quit()
	await frames(5)
	check(quits == 1 and not main.dialog.is_open(), "A: with the edit saved, quit goes through with no question (quits %d)" % quits)
	main.quit_after_save = false
	quits = 0

	# Confirming quits, once.
	editor.edit({"op": "paint", "material": "soil", "depth": 1, "radius": 1, "stroke": 2,
		"samples": [[3, 3, 1]], "dt_s": 0.1, "end": true})
	check(await idle() and editor.unsaved(), "A: a second edit leaves the map unsaved")
	main.request_quit()
	await frames(3)
	check(asking() and quits == 0, "A: the shell's quit with an unsaved edit asks")
	main.dialog._confirm()
	await frames(10)
	check(quits == 1, "A: confirming Quit without saving quits exactly once (quits %d)" % quits)
	main.quit_after_save = false
	quits = 0


## Part B: the scripted session, where an operation stays in flight until completed.
func part_b() -> void:
	if not main.editor_mode:
		main.menu.buttons["map"].pressed.emit()
		await frames(2)
	fake = Fake.new()
	editor.setup(fake, view)
	check(not editor.using_fake and editor.session == fake, "B: the editor runs on the scripted session")
	editor.size_choice.index = 0
	editor.ground.text = ""
	editor.blank()
	fake.complete()
	editor.refresh()
	_mark_saved()
	check(not editor._current_map().is_empty() and not editor.unsaved(), "B: a blank map, saved, with nothing unsaved")

	# A generate in flight: the map is not dirty yet, but its result would be unsaved.
	editor.seed.text = "5"
	editor.generate()
	check(editor._working() and not fake.map_state().get("dirty", true), "B: a generate is in flight on a clean map")
	await _quit_while_in_flight("a generate", func(): fake.complete())
	_mark_saved()

	# A populate in flight on a wet, saved map.
	editor.add_water()
	fake.complete()
	editor.refresh()
	_mark_saved()
	editor.populate()
	check(editor._working() and editor.operation == "populate" and not fake.map_state().get("dirty", true),
		"B: a populate is in flight on a clean, wet map")
	await _quit_while_in_flight("a populate", func(): fake.complete())
	_mark_saved()

	# A pending edit (the scripted session holds paint replies until it advances).
	editor.edit({"op": "paint", "material": "rock", "depth": 1, "radius": 1, "stroke": 9,
		"samples": [[4, 4, 1]], "dt_s": 0.1, "end": true})
	check(not editor.edit_tickets.is_empty() and not fake.map_state().get("dirty", true), "B: a paint edit is in flight on a clean map")
	await _quit_while_in_flight("a paint edit", func(): fake.advance(0.0))
	_mark_saved()

	# A brush stroke whose step has been sent and not answered.
	editor.show_tab("Terrain")
	editor.refresh()
	editor.arm("Raise")
	view.pick = {"cell": Vector3i(10, 5, 20), "face": 1, "sky": false}
	editor.press_brush()
	editor.brush_tick(0.1)
	check(editor.brush.in_flight() and not fake.map_state().get("dirty", true), "B: a brush step is in flight on a clean map")
	await _quit_while_in_flight("a brush step", func():
		editor.brush.release()
		fake.advance(0.0))
	editor.disarm()
	await frames(2)
	_mark_saved()

	# A brush held down with its first cells not yet sent (the stroke is under way; the next
	# poll sends it). Quitting now must not drop the stroke the player is making.
	editor.arm("Raise")
	view.pick = {"cell": Vector3i(12, 6, 20), "face": 1, "sky": false}
	editor.press_brush()
	check(editor.brush.held and not editor.brush.samples.is_empty() and not editor.brush.in_flight()
		and not fake.map_state().get("dirty", true), "B: a brush is held with cells not yet sent, on a clean map")
	await _quit_while_in_flight("a held brush stroke not yet sent", func():
		editor.brush.release()
		fake.advance(0.0))
	editor.disarm()


## Ask to quit while work is in flight: nothing quits, before or after the work finishes,
## and the unsaved question is open once it has finished (asked at once, or after waiting).
func _quit_while_in_flight(what: String, finish: Callable) -> void:
	main.request_quit()
	await frames(3)
	var quits_in_flight := quits
	finish.call()
	# Held edits answer on the scripted session's next advance (a stroke's last step too).
	var settled := await until(func():
		fake.advance(0.0)
		return not editor._working() and editor.edit_tickets.is_empty() and not editor.brush.in_flight(), 10.0)
	check(settled, "B: %s finishes" % what)
	await frames(3)
	check(quits_in_flight == 0 and quits == 0 and not main.quit_after_save and asking(),
		"B: quitting with %s in flight asks and quits nothing (quits in flight %d, after %d, asking %s)"
			% [what, quits_in_flight, quits, asking()])
	main.dialog.cancel()
	main.quit_after_save = false
	quits = 0
	await frames(2)


## Make the scripted session's map clean, as a save that has landed would.
func _mark_saved() -> void:
	fake.map_save(maps.path_join("fake"), "fake", PackedByteArray())
	fake.complete()
	editor.refresh()


func _clear(dir: String) -> void:
	if not DirAccess.dir_exists_absolute(dir):
		return
	for sub in DirAccess.get_directories_at(dir):
		_clear(dir.path_join(sub))
	for file in DirAccess.get_files_at(dir):
		DirAccess.remove_absolute(dir.path_join(file))
	DirAccess.remove_absolute(dir)
