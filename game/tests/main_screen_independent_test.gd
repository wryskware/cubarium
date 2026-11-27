extends SceneTree
## Run with Godot headless: --path game --script res://tests/main_screen_independent_test.gd

const MAIN := preload("res://main.tscn")
const Saves := preload("res://ui/saves.gd")

const OLDER := "Alder Crossing"
const RECENT := "Birch Lookout"
const INCOMPATIBLE := "Cedar Hollow"
const SAVED_AT := 1731154620

var main
var scratch: String
var problems: Array[String] = []
var quits := 0


class SaveSession extends RefCounted:
	# Supply the session's newest-first catalog from disk so the shell's real rename
	# and delete operations affect the next listing. No simulation worker is needed.
	var load_requests: Array[String] = []
	var notices: Array = []
	var active_home := ""
	var generation := 0

	func query(kind: String, args):
		if kind != "saves":
			return {}
		var rows: Array = []
		for name in DirAccess.get_directories_at(args["dir"]):
			var fixture: String = args["dir"].path_join(name).path_join("fixture.json")
			var row: Dictionary = JSON.parse_string(FileAccess.get_file_as_string(fixture))
			row["name"] = name
			rows.append(row)
		rows.sort_custom(func(a, b): return a["meta"]["saved_unix_s"] > b["meta"]["saved_unix_s"])
		return rows

	func status() -> Dictionary:
		return {"running": active_home != "", "generation": generation}

	func pause() -> void:
		pass

	func resume() -> void:
		pass

	func home() -> String:
		return active_home

	func close() -> void:
		active_home = ""

	func query_send(_kind: String, _args) -> int:
		return -1

	func take_notices() -> Array:
		var queued := notices
		notices = []
		return queued

	func take_save_notices() -> Array:
		return []

	func load_with_home(path: String, _home: String) -> void:
		load_requests.append(path)

	func install_world() -> void:
		active_home = load_requests.back()
		generation += 1
		notices.append({"kind": "loaded"})


class ObservedShell extends "res://main.gd":
	var fixture_session: SaveSession
	var choices: Array[String] = []

	func _read_args() -> void:
		# The test sets both paths before startup. A command-line override could use real saves.
		pass

	func _build_ui() -> void:
		super._build_ui()
		if fixture_session != null:
			session = fixture_session

	func _on_menu(item: String) -> void:
		choices.append(item)
		super._on_menu(item)


func _initialize() -> void:
	_run.call_deferred()


func _run() -> void:
	var temp := OS.get_user_data_dir().path_join("main-screen-tests-%d-%d" % [OS.get_process_id(), Time.get_ticks_usec()])
	var cases := [_test_continue, _test_continue_opens_the_card, _test_recency_across_save_types, _test_no_loadable_save,
		_test_save_management, _test_actions, _test_keyboard, _test_pause_hub, _test_failed_load, _test_layout]
	var passed := 0
	for test: Callable in cases:
		scratch = temp.path_join(test.get_method())
		problems.clear()
		await test.call()
		main.free()
		if problems.is_empty():
			passed += 1
			print("PASS ", test.get_method())
		else:
			for problem in problems:
				print("FAIL ", test.get_method(), " — ", problem)
	Saves.remove_tree(temp)
	var failed := cases.size() - passed
	if DirAccess.dir_exists_absolute(temp):
		push_error("Could not clean up test saves at " + temp)
		quit(1)
		return
	print("Main screen independent: %d passed, %d failed" % [passed, failed])
	quit(0 if failed == 0 else 1)


func _test_continue() -> void:
	_slot(OLDER, SAVED_AT - 300, 3, 2, Color.GOLD)
	var thumbnail := _slot(RECENT, SAVED_AT, 17, 6, Color.DARK_CYAN)
	_slot(INCOMPATIBLE, SAVED_AT + 300, 29, 12, Color.PURPLE, false)
	await _start()
	_expect(_showing_main() and _card_name() == RECENT, "startup card should show the newest loadable save, %s; got %s" % [RECENT, _card_name()])
	var details: Label = main.menu.main_screen._details
	var local_saved := Time.get_datetime_dict_from_unix_time(SAVED_AT + Time.get_time_zone_from_system()["bias"] * 60)
	var saved_time := "%02d:%02d" % [local_saved.hour, local_saved.minute]
	var day := RegEx.create_from_string(r"(?i)\bday\s+17\b")
	var colonists := RegEx.create_from_string(r"(?i)\b6\s+colonists\b")
	_expect(details.is_visible_in_tree() and day.search(details.text) != null and colonists.search(details.text) != null
		and details.text.contains(saved_time), "card should show Birch's day 17, 6 colonists and saved time %s; got %s" % [saved_time, details.text])
	var picture: TextureRect = main.menu.main_screen._picture
	var shown: Image = picture.texture.get_image() if picture.texture != null else null
	_expect(picture.is_visible_in_tree() and shown != null and shown.get_data() == thumbnail.get_data(),
		"card should show Birch's thumbnail pixels")
	var button: BaseButton = main.menu.buttons["resume"]
	_expect(button.is_visible_in_tree() and not button.disabled and button.has_focus(), "Continue should be enabled and focused")
	_key(KEY_ENTER)
	_expect_load(RECENT)


## REV-TABS 18: Continue opens the save the card shows, never another found when pressed; a
## save gone since the card was filled loads nothing and the card is filled again. A card
## shown again on an unchanged picture keeps its texture (not decoded again).
func _test_continue_opens_the_card() -> void:
	_slot(OLDER, SAVED_AT - 300, 3, 2, Color.GOLD)
	_slot(RECENT, SAVED_AT, 17, 6, Color.DARK_CYAN)
	await _start()
	_expect(_card_name() == RECENT, "the card shows %s; got %s" % [RECENT, _card_name()])
	var picture: TextureRect = main.menu.main_screen._picture
	var first: Texture2D = picture.texture
	main.open_menu()
	_expect(first != null and picture.texture == first, "the card shown again on the same picture keeps its texture")
	# A newer save written after the card was filled: Continue still opens the card's.
	_slot("Zed Hollow", SAVED_AT + 600, 40, 9, Color.PURPLE)
	_key(KEY_ENTER)
	_expect_load(RECENT)
	main.free()

	_slot(OLDER, SAVED_AT - 300, 3, 2, Color.GOLD)
	_slot(RECENT, SAVED_AT, 17, 6, Color.DARK_CYAN)
	Saves.remove_tree(scratch.path_join("saves").path_join("Zed Hollow"))
	await _start()
	_expect(_card_name() == RECENT, "the card shows %s again; got %s" % [RECENT, _card_name()])
	# The card's save goes away: Continue loads nothing and the card shows what Continue opens now.
	Saves.remove_tree(scratch.path_join("saves").path_join(RECENT))
	_key(KEY_ENTER)
	var requests: Array[String] = main.fixture_session.load_requests
	_expect(requests.is_empty(), "a save gone since the card was filled loads nothing; requested %s" % [requests.map(func(path): return path.get_file())])
	_expect(_showing_main() and _card_name() == OLDER, "the card is filled again with %s; got %s" % [OLDER, _card_name()])
	# A changed picture is decoded again.
	picture = main.menu.main_screen._picture
	var before: Texture2D = picture.texture
	var bigger := Image.create_empty(5, 4, false, Image.FORMAT_RGBA8)
	bigger.fill(Color.WHITE)
	bigger.save_png(scratch.path_join("saves").path_join(OLDER).path_join("thumb.png"))
	main.open_menu()
	_expect(picture.texture != before and picture.texture != null and picture.texture.get_image().get_data() == bigger.get_data(),
		"a changed picture is read again")
	_key(KEY_ENTER)
	_expect_load(OLDER)


func _test_recency_across_save_types() -> void:
	var attached := "Alder Camp (autosave)"
	var newer_auto := "Fern Camp (autosave)"
	_slot(attached, SAVED_AT - 900, 5, 3, Color.GOLD)
	_slot(newer_auto, SAVED_AT - 300, 11, 4, Color.GREEN)
	_slot(RECENT, SAVED_AT, 17, 6, Color.DARK_CYAN)
	_slot(INCOMPATIBLE + " (autosave)", SAVED_AT + 300, 29, 12, Color.PURPLE, false)
	await _start()
	_expect(_card_name() == newer_auto, "with no last-played world the card should show the first loadable autosave, %s; got %s" % [newer_auto, _card_name()])
	_key(KEY_ENTER)
	_expect_load(newer_auto)
	main.free()

	var saves := Saves.new(scratch.path_join("saves"))
	_expect(saves.write_home(saves.path_of(RECENT), attached) == "", "fixture should attach the manual snapshot to its autosave")
	var settings := ConfigFile.new()
	settings.set_value("shell", "last_slot", RECENT)
	_expect(settings.save(scratch.path_join("shell.cfg")) == OK, "fixture should remember the last-played world")
	await _start()
	_expect(_card_name() == attached, "the card should show the last-played world's attached autosave, %s; got %s" % [attached, _card_name()])
	_key(KEY_ENTER)
	_expect_load(attached)


func _test_no_loadable_save() -> void:
	await _start()
	_expect_no_continue("empty save folder")
	main.free()
	_slot(INCOMPATIBLE, SAVED_AT, 29, 12, Color.PURPLE, false)
	await _start()
	_expect_no_continue("incompatible save only")


func _test_save_management() -> void:
	_slot(OLDER, SAVED_AT - 300, 3, 2, Color.GOLD)
	_slot(RECENT, SAVED_AT, 17, 6, Color.DARK_CYAN)
	await _start()
	var renamed := "Fern Landing"
	await _open_load()
	if not _open_slot_dialog(RECENT, "rename"):
		return
	main.dialog._field.text = renamed
	_key(KEY_ENTER)
	_expect(main.saves.exists(renamed), "Load page should rename the save to " + renamed)
	_key(KEY_ESCAPE)
	_expect(_showing_main() and _card_name() == renamed, "return from Load should show renamed save %s; got %s" % [renamed, _card_name()])
	for name in [renamed, OLDER]:
		await _open_load()
		_delete_from_load(name)
		_key(KEY_ESCAPE)
		if name == renamed:
			_expect(_showing_main() and _card_name() == OLDER, "deleting the shown save should show %s; got %s" % [OLDER, _card_name()])
		else:
			_expect_no_continue("last save deleted")


func _test_actions() -> void:
	await _start(false)
	var pages := {"load": main.slots, "new": main.picker, "map": main.map_editor, "settings": main.settings_page}
	for action: String in pages:
		main.choices.clear()
		_click(main.menu.buttons[action])
		_expect(main.choices == [action] and pages[action].is_visible_in_tree(), "%s should open its page once; dispatched %s" % [action, main.choices])
		_key(KEY_ESCAPE)
		_expect(_showing_main() and not pages[action].is_visible_in_tree(), "Esc from %s should return to the main screen" % action)
	main.choices.clear()
	_click(main.menu.buttons["quit"])
	await process_frame
	await process_frame
	_expect(main.choices == ["quit"] and quits == 1, "Quit should request one exit; dispatched %s, exits %d" % [main.choices, quits])


func _test_keyboard() -> void:
	await _start()
	_key(KEY_ESCAPE)
	_expect(_showing_main() and main.menu.buttons["load"].has_focus(), "Esc at startup should keep the main screen up with Load focused")
	for action in ["new", "map", "settings", "quit"]:
		_key(KEY_DOWN)
		_expect(main.menu.buttons[action].has_focus(), "Down should move focus to " + action)
	for action in ["settings", "map", "new", "load"]:
		_key(KEY_UP)
		_expect(main.menu.buttons[action].has_focus(), "Up should move focus to " + action)
	_key(KEY_UP)
	var focused := root.gui_get_focus_owner()
	_expect(focused is BaseButton and focused in main.menu.main_screen.buttons.values() and not focused.disabled,
		"Up from Load should keep focus on an enabled button; focused %s" % str(focused.name if focused else "<none>"))
	# Exercise Accept on a button the navigation should select from the startup focus.
	_key(KEY_ESCAPE)
	_key(KEY_DOWN)
	_key(KEY_ENTER)
	_expect(main.choices == ["new"] and main.picker.is_visible_in_tree(), "Accept should open the focused New world page exactly once; dispatched %s" % [main.choices])


func _test_pause_hub() -> void:
	var slot := "Alder Camp (autosave)"
	_slot(slot, SAVED_AT, 17, 6, Color.DARK_CYAN)
	await _start()
	_key(KEY_ENTER)
	if main.fixture_session.load_requests.is_empty():
		_expect(false, "Continue must request a load to enter the world")
		return
	main.fixture_session.install_world()
	# Acknowledge the first frame of the loaded world without running the renderer.
	main.world_view.frame_generation += 1
	await process_frame
	await process_frame
	_expect(main.has_world() and not main.menu.is_visible_in_tree() and not main.loading.visible, "a successful Continue should enter the running world")
	_key(KEY_ESCAPE)
	var resume: BaseButton = main.menu.buttons["resume"]
	var label: Label = resume.get_node("Content/Label")
	_expect(resume.is_visible_in_tree() and label.text.strip_edges().nocasecmp_to("Resume") == 0 and resume.has_focus(),
		"Esc in a running world should show the pause hub with Resume focused")
	var screen: Control = main.menu.main_screen
	_expect(not screen.get_node("Center/Page/Title").is_visible_in_tree() and not screen._card.is_visible_in_tree()
		and not screen.buttons["map"].is_visible_in_tree(), "running pause hub should hide the startup title, card and Map editor")
	# Deleting the active autosave through Load is the shell's exit-to-menu path.
	await _open_load()
	_delete_from_load(slot)
	await process_frame
	await process_frame
	_expect(not main.has_world() and not main.slots.visible, "leaving the world should close Load and the active world")
	_expect_no_continue("returned from a running world")


func _test_failed_load() -> void:
	_slot(RECENT, SAVED_AT, 17, 6, Color.DARK_CYAN)
	await _start()
	_key(KEY_ENTER)
	_expect_load(RECENT)
	_expect(main.loading.is_visible_in_tree(), "Continue should begin loading before the failure reply")
	main.fixture_session.notices.append({"kind": "load_failed", "text": "fixture: snapshot read failed"})
	await process_frame
	await process_frame
	_expect(_showing_main() and not main.loading.visible and not main.has_world(), "failed Continue should return to the startup screen")
	_key(KEY_DOWN)
	_key(KEY_ENTER)
	_expect(main.choices == ["resume", "load"] and main.slots.is_visible_in_tree(), "keyboard should still open Load after failed Continue; dispatched %s" % [main.choices])


func _test_layout() -> void:
	_slot(RECENT, SAVED_AT, 17, 6, Color.DARK_CYAN)
	await _start()
	var page: Control = main.menu.main_screen.get_node("Center/Page")
	for size in [Vector2i(1920, 1080), Vector2i(1280, 720)]:
		root.size = size
		await process_frame
		await process_frame
		var viewport := root.get_visible_rect()
		_expect(viewport.size == Vector2(size), "layout should be measured at the requested viewport %s; got %s" % [size, viewport.size])
		var bounds: Dictionary = {}
		for name in ["Title", "Menu", "Card"]:
			var control: Control = page.get_node(name)
			var rect := control.get_global_transform_with_canvas() * Rect2(Vector2.ZERO, control.size)
			_expect(control.is_visible_in_tree() and rect.has_area() and viewport.encloses(rect), "%s should fit at %s; bounds %s" % [name, size, rect])
			for other in bounds:
				_expect(not rect.intersects(bounds[other]), "%s and %s should stay clear at %s" % [name, other, size])
			bounds[name] = rect


func _start(use_fixtures := true) -> void:
	main = MAIN.instantiate()
	main.set_script(ObservedShell)
	main.saves_root = scratch.path_join("saves")
	main.settings_path = scratch.path_join("shell.cfg")
	main.quit_hook = func(): quits += 1
	if use_fixtures:
		main.fixture_session = SaveSession.new()
	root.add_child(main)
	main.map_editor.maps_root = scratch.path_join("maps")
	main.picker.maps_root = main.map_editor.maps_root
	await process_frame
	await process_frame


func _slot(name: String, saved_at: int, day: int, colonists: int, color: Color, loadable := true) -> Image:
	var dir := scratch.path_join("saves").path_join(name)
	DirAccess.make_dir_recursive_absolute(dir)
	var file := FileAccess.open(dir.path_join("fixture.json"), FileAccess.WRITE)
	file.store_string(JSON.stringify({"loadable": loadable, "problem": "incompatible fixture",
		"meta": {"saved_unix_s": saved_at, "day": day, "time_of_day": "08:51",
			"animals": [["frondgrazer", 41], ["colonist", colonists]]}}))
	file.close()
	var thumbnail := Image.create_empty(3, 2, false, Image.FORMAT_RGBA8)
	thumbnail.fill(color)
	thumbnail.save_png(dir.path_join("thumb.png"))
	return thumbnail


func _showing_main() -> bool:
	return main.menu.main_screen.is_visible_in_tree()


func _card_name() -> String:
	var screen: Control = main.menu.main_screen
	return screen._name.text if screen._card.is_visible_in_tree() else "<no card>"


func _expect_no_continue(context: String) -> void:
	_expect(_showing_main() and _card_name() == "<no card>", context + " should show the main screen without a card")
	_expect(main.menu.buttons["resume"].disabled, context + " should disable Continue")
	var focused := root.gui_get_focus_owner()
	_expect(main.menu.buttons["load"].has_focus(), "%s should focus Load; focused %s" % [context, focused.name if focused else "<none>"])


func _expect_load(name: String) -> void:
	var requests: Array[String] = main.fixture_session.load_requests
	var expected := scratch.path_join("saves").path_join(name)
	_expect(requests == [expected], "Continue should load %s once; requested %s" % [name, requests.map(func(path): return path.get_file())])


func _open_load() -> void:
	main.menu.buttons["load"].grab_focus()
	_key(KEY_ENTER)
	_expect(main.slots.is_visible_in_tree(), "Load should open the save slots page")
	# The page creates its rows as it opens. Let the containers place them before clicking.
	await process_frame
	await process_frame


func _open_slot_dialog(name: String, action: String) -> bool:
	var row: Dictionary = main.slots._rows.get(name, {})
	var button: BaseButton = row.get(action)
	if button == null or not button.is_visible_in_tree() or button.disabled:
		_expect(false, "Load should offer %s for %s" % [action, name])
		return false
	_click(button)
	_expect(main.dialog.is_open(), "%s should open a dialog for %s" % [action, name])
	return main.dialog.is_open()


func _delete_from_load(name: String) -> void:
	if _open_slot_dialog(name, "delete"):
		# The dialog focuses Cancel for deletion. Confirm using its actual button.
		main.dialog._ok.grab_focus()
		_key(KEY_ENTER)
	_expect(not main.saves.exists(name), "Load page should delete " + name)


func _click(button: BaseButton) -> void:
	var position := button.get_global_transform_with_canvas() * (button.size * 0.5)
	var motion := InputEventMouseMotion.new()
	motion.position = position
	root.push_input(motion, true)
	for down in [true, false]:
		var event := InputEventMouseButton.new()
		event.position = position
		event.button_index = MOUSE_BUTTON_LEFT
		event.button_mask = MOUSE_BUTTON_MASK_LEFT if down else 0
		event.pressed = down
		root.push_input(event, true)


func _key(code: Key) -> void:
	for down in [true, false]:
		var event := InputEventKey.new()
		event.keycode = code
		event.physical_keycode = code
		event.pressed = down
		root.push_input(event, true)


func _expect(ok: bool, message: String) -> void:
	if not ok:
		problems.append(message)
