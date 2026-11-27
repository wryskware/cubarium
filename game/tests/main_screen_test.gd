extends SceneTree
## The main screen (ui/main_screen.tscn, the title on the world) as the shell opens it, with
## a fake session's saves list and no world or renderer work:
##   LIBGL_ALWAYS_SOFTWARE=1 godot --headless --path game --script res://tests/main_screen_test.gd
## - start-up with no save: the main screen in the hub's place, no card, Continue disabled and
##   focus on Load;
## - a loadable save: the card shows its name, day, colonists, when it was saved and its
##   thumbnail, and Continue is enabled and focused; an unloadable one gives no card;
## - back from a screen, the card follows the saves list (a deleted save's card goes);
## - each button emits its item id; up and down walk the buttons in order;
## - a running world's menu is the hub with Resume, not the main screen;
## - the card's line: colonists left out at none, one colonist, the date before today.

const MAIN := preload("res://main.tscn")
const MainScreen := preload("res://ui/main_screen.tscn")
const MainScreenScript := preload("res://ui/main_screen.gd")

var failures := 0


class FakeSession extends RefCounted:
	var rows: Array = []
	func status() -> Dictionary:
		return {"running": false, "paused": true, "saving": false, "loading": false, "generation": 0}
	func pause() -> void:
		pass
	func resume() -> void:
		pass
	func query(kind: String, _args):
		return rows if kind == "saves" else {}
	func query_send(_kind: String, _args) -> int:
		return 1
	func take_reply(_ticket: int) -> Dictionary:
		return {"state": "lost", "why": "fake session"}
	func take_notices() -> Array:
		return []
	func take_save_notices() -> Array:
		return []


func _initialize() -> void:
	run.call_deferred()


func check(ok: bool, message: String) -> void:
	if ok:
		print("PASS ", message)
	else:
		failures += 1
		push_error("FAIL " + message)


func frames(n: int) -> void:
	for i in n:
		await process_frame


func run() -> void:
	var temp := OS.get_user_data_dir().path_join("main-screen-test-%d" % Time.get_ticks_usec())
	var main = MAIN.instantiate()
	main.saves_root = temp.path_join("saves")
	main.settings_path = temp.path_join("shell.cfg")
	main.quit_hook = func(): pass
	root.add_child(main)
	await frames(2)
	var menu = main.menu
	var ms = menu.main_screen
	var card: Control = ms.get_node("Center/Page/Card")
	var hub: Control = menu.get_node("Center")

	# Start-up with no save.
	check(menu.visible and menu.startup and ms.visible and not hub.visible, "start-up shows the main screen in the hub's place")
	check(not card.visible, "no save: no card")
	check(ms.buttons["resume"].disabled and menu.buttons["resume"] == ms.buttons["resume"], "no save: Continue (the main screen's) is disabled")
	check(root.gui_get_focus_owner() == ms.buttons["load"], "no save: focus starts on Load")
	for id in ["load", "new", "map", "settings", "quit"]:
		check(menu.buttons[id] == ms.buttons[id] and ms.buttons[id].visible and not ms.buttons[id].disabled,
			"the main screen offers " + id)

	# A loadable save.
	var fake := FakeSession.new()
	main.session = fake
	var now := int(Time.get_unix_time_from_system())
	var meta := {"day": 11, "time_of_day": "22:15", "animals": [["frondgrazer", 9], ["colonist", 6]], "saved_unix_s": now}
	fake.rows = [{"name": "Riverbank (autosave)", "loadable": true, "meta": meta},
		{"name": "Old", "loadable": false, "meta": meta}]
	var slot_dir: String = main.saves.path_of("Riverbank (autosave)")
	DirAccess.make_dir_recursive_absolute(slot_dir)
	var img := Image.create_empty(320, 160, false, Image.FORMAT_RGBA8)
	img.fill(Color(0.2, 0.8, 0.9))
	img.save_png(slot_dir.path_join("thumb.png"))
	main.open_menu()
	await frames(2)
	var name_label: Label = ms.get_node("Center/Page/Card/Margin/Stack/Head/Name")
	var details: Label = ms.get_node("Center/Page/Card/Margin/Stack/Details")
	var picture: TextureRect = ms.get_node("Center/Page/Card/Margin/Stack/Thumb/Picture")
	check(card.visible and name_label.text == "Riverbank (autosave)", "a save: the card names the save Continue opens")
	check(details.text.begins_with("Day 11, 22:15") and "6 colonists" in details.text and "saved " in details.text,
		"the card has the day, the colonists and when it was saved: " + details.text)
	check(picture.texture != null and picture.texture.get_size() == Vector2(320, 160), "the card shows the save's thumbnail")
	check(not ms.buttons["resume"].disabled and root.gui_get_focus_owner() == ms.buttons["resume"], "a save: Continue is enabled and focused")

	# Only an unloadable save: nothing for Continue to open.
	fake.rows = [{"name": "Old", "loadable": false, "meta": meta}]
	main.open_menu()
	await frames(1)
	check(not card.visible and ms.buttons["resume"].disabled, "an unloadable save gives no card and no Continue")

	# Back from a screen the card follows the saves list.
	fake.rows = [{"name": "Riverbank (autosave)", "loadable": true, "meta": meta}]
	main.open_menu()
	main.slots.open("load")
	await frames(1)
	fake.rows = []
	main.close_screen(main.slots)
	await frames(1)
	check(not card.visible and ms.buttons["resume"].disabled and menu.visible, "back from Load after the save went: no card")

	# Up and down walk the buttons in order.
	fake.rows = [{"name": "Riverbank (autosave)", "loadable": true, "meta": meta}]
	main.open_menu()
	await frames(1)
	var order := ["resume", "load", "new", "map", "settings", "quit"]
	var walk_ok := true
	for i in order.size() - 1:
		var from: Control = ms.buttons[order[i]]
		var next := from.find_valid_focus_neighbor(SIDE_BOTTOM)
		if next != ms.buttons[order[i + 1]]:
			walk_ok = false
			print("  down from ", order[i], " went to ", next)
	check(walk_ok, "down walks Continue, Load, New world, Map editor, Settings, Quit")

	# A running world's menu is the hub.
	menu.open(true)
	await frames(1)
	check(not ms.visible and hub.visible and not menu.startup, "a running world's menu is the pause hub")
	check(menu.buttons["resume"] != ms.buttons["resume"] and menu.buttons["resume"].visible
		and menu.buttons["resume"].get_node("Content/Label").text == " Resume ", "the hub keeps Resume")
	check(root.gui_get_focus_owner() == menu.buttons["resume"], "the hub focuses Resume")
	menu.visible = false
	main.queue_free()
	await frames(2)

	# Each button emits its item id.
	var alone = MainScreen.instantiate()
	root.add_child(alone)
	await frames(1)
	var got := []
	alone.chosen.connect(func(id): got.append(id))
	for id in order:
		alone.buttons[id].pressed.emit()
	check(got == order, "each button emits its item id: %s" % [got])
	alone.show_save({})
	check(not alone.get_node("Center/Page/Card").visible, "show_save({}) hides the card")
	alone.queue_free()

	# The card's line.
	var day := 86400
	var at := now - 3 * day
	check(MainScreenScript.details({"day": 2, "time_of_day": "06:00", "animals": [["colonist", 0]], "saved_unix_s": now}, now).find("colonist") < 0,
		"no colonists: left out")
	check("1 colonist ·" in MainScreenScript.details({"day": 2, "time_of_day": "06:00", "animals": [["colonist", 1]], "saved_unix_s": now}, now),
		"one colonist reads singular")
	var earlier := MainScreenScript.saved_at(at, now)
	check(earlier.length() == 16 and earlier.substr(4, 1) == "-", "a save before today shows its date: " + earlier)
	check(MainScreenScript.saved_at(now, now).length() == 5, "a save today shows the time alone")

	DirAccess.remove_absolute(slot_dir.path_join("thumb.png"))
	DirAccess.remove_absolute(slot_dir)
	print("MAIN SCREEN TEST: %d failures" % failures)
	quit(1 if failures > 0 else 0)
