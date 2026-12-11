extends SceneTree
## Run with -- DIR and XDG_DATA_HOME under DIR. A second argument saves 1080p pictures
## when running through scripts/hidden.sh. The world, renderer and save path are real.
const AI := preload("res://ui/save_ai.gd")
const COLOURS := ["#42C5F8", "#6CF0B4", "#C8F25B", "#B48CFF"]
var main
var boot
var folder: String
var config: String
var pictures := ""
var failures := 0

func _initialize() -> void:
	Engine.max_fps = 60
	run.call_deferred()

func check(ok: bool, words: String) -> bool:
	print(("PASS " if ok else "FAIL ") + words)
	if not ok:
		failures += 1
	return ok

func until(condition: Callable, seconds := 30.0) -> bool:
	var end := Time.get_ticks_msec() + int(1000 * seconds)
	while not condition.call():
		if Time.get_ticks_msec() >= end:
			return false
		await process_frame
	return true

func key(code: Key, letter := 0) -> void:
	for down in [true, false]:
		var e := InputEventKey.new()
		e.keycode = code
		e.physical_keycode = code
		e.unicode = letter
		e.pressed = down
		root.push_input(e, true)

func type_name(value: String) -> void:
	for c in value:
		key(c.to_upper().unicode_at(0) as Key, c.unicode_at(0))

func click(control: Control) -> void:
	var at := control.get_global_rect().get_center()
	for down in [true, false]:
		var e := InputEventMouseButton.new()
		e.button_index = MOUSE_BUTTON_LEFT
		e.position = at
		e.global_position = at
		e.pressed = down
		root.push_input(e, true)

func shot(label: String) -> void:
	if pictures != "":
		await RenderingServer.frame_post_draw
		check(root.get_texture().get_image().save_png(pictures.path_join(label + ".png")) == OK, "capture " + label)

func idle() -> bool:
	return main.has_world() and main.busy() == "" and not main.overlay_open() and main.world_view.input_enabled

func candidate() -> bool:
	# Supply one small real terrain to the picker. Its card, Found button, install,
	# view and saves then follow the usual player path.
	main.picker.select("terrarium")
	if main.session.generate_candidates({"config": config, "seed": "5"}, 1) != "":
		return false
	main.picker._start_batch(1, "Drawing terrain…")
	return await until(func(): return main.picker._pickable(0), 50)

func open_saved(slot: String) -> bool:
	var before: int = main.session.status().generation
	main.load_slot(slot)
	var seen := [boot.visible]
	return await until(func():
		seen[0] = seen[0] or boot.visible
		return main.session.status().generation > before and idle(), 50) and not seen[0]

func run() -> void:
	var args := OS.get_cmdline_user_args()
	folder = args[0].simplify_path() if not args.is_empty() else ""
	if not folder.is_absolute_path() or not OS.get_user_data_dir().simplify_path().begins_with(folder + "/"):
		printerr("Use a scratch DIR and set XDG_DATA_HOME inside it.")
		quit(2)
		return
	if args.size() > 1:
		pictures = args[1]
	DirAccess.make_dir_recursive_absolute(folder)
	config = folder.path_join("world.toml")
	var writer := FileAccess.open(config, FileAccess.WRITE)
	writer.store_string(preload("res://tests/camera_pose_test.gd").WORLD)
	writer.close()
	root.size = Vector2i(1920, 1080)
	main = load("res://main.tscn").instantiate()
	main.saves_root = folder.path_join("worlds")
	main.settings_path = folder.path_join("settings.cfg")
	main.quit_hook = func(): pass
	root.add_child(main)
	main.world_view.config_path = config
	boot = main.boot
	await process_frame
	click(main.menu.buttons.new)
	if not check(main.picker.visible, "New world opens the picker through the title button"):
		finish()
		return
	if not check(await candidate(), "the test terrain is ready"):
		finish()
		return
	# Delay the first drawn frame, so even a warm renderer exercises confirming before ready.
	main.world_view.set_process(false)
	main.picker._cards[0].root.grab_focus()
	key(KEY_ENTER)
	if not check(boot.visible, "confirming the player's terrain opens the terminal immediately"):
		finish()
		return
	check(boot.get_global_rect().encloses(root.get_visible_rect()) and boot.modulate.a == 1.0
		and boot.color.a == 1.0 and boot.get_index() == main.ui.get_child_count() - 1, "opaque boot covers the world and every HUD layer")
	key(KEY_ESCAPE)
	check(not boot.prompt.visible and boot.visible, "first Esc cannot skip the stream")
	check(await until(func(): return boot.checks[4].text.begins_with("DRIVERS")), "the checks stream in order")
	await shot("stream")
	check(await until(func(): return boot.prompt.visible, 9), "the stream reaches the prompt")
	check(boot.checks[-2].text == "COLONISTS ... 3, AWAKE" and boot.checks[-1].text == "SELF-CHECK ... UNEXPECTED RESULT", "the two final checks stay in order")
	check(main.session.view_held() and boot.modulate.a == 1.0, "the simulation stays held beneath the opaque prompt")
	var message: Label = boot.prompt.get_child(0)
	check(message.get_line_count() == 3 and message.size.x == 900, "the sentience line wraps inside the mock-up's 900 px column")
	check(boot.field.has_focus() and boot.words.modulate == Color("#E6EAF5"), "factory white with the caret in the name field")
	var settings := ConfigFile.new()
	check(settings.load(main.settings_path) == OK and settings.get_value("shell", "boot_stream_seen", false), "seeing the stream is recorded on disk")
	key(KEY_ESCAPE)
	check(boot.visible and boot.prompt.visible and not main.loading.visible, "Esc at the prompt keeps the world covered")
	type_name("juniper")
	key(KEY_ENTER)
	check(not boot.accepted and boot.field.text == "JUNIPER", "typing uppercases the name and Enter needs a colour")
	await shot("prompt")
	click(boot.swatches[0])
	for i in 7:
		key(KEY_BACKSPACE)
	key(KEY_ENTER)
	check(boot.field.text == "" and not boot.accepted, "an empty name cannot begin")
	type_name("juniperextended")
	await process_frame
	check(boot.field.text == "JUNIPEREXTEN", "name stops at twelve characters")
	for i in 5:
		key(KEY_BACKSPACE)
	type_name("🐙")
	await process_frame
	check(boot.field.text == "JUNIPER", "unsupported glyphs cannot enter the name")
	for i in 4:
		if i == 1:
			key(KEY_RIGHT)
		elif i == 2:
			click(boot.swatches[i])
		else:
			click(boot.swatches[i])
		check(boot.words.modulate == Color(COLOURS[i]) and boot.selected == i, "live ink " + COLOURS[i])
		await shot(["cyan", "mint", "lime", "violet"][i])
	key(KEY_LEFT)
	check(boot.selected == 2, "left goes back one swatch")
	click(boot.swatches[3])
	click(boot.begin)
	check(boot.accepted and boot.visible and boot.modulate.a == 1.0, "Begin keeps the world covered until its first frame")
	check(await until(func(): return not boot.loading_line.text.is_empty()), "one terminal line follows load progress")
	await shot("loading")
	main.world_view.set_process(true)
	check(await until(func(): return main.waking.visible and not boot.visible, 60), "first frame cuts to the waking")
	check(not main.world_view.input_enabled and not main.session.view_held(), "input stays held while the waking world runs")
	if not check(await until(idle), "the drone takes input after the waking"):
		finish()
		return
	check(await until(func(): return main.drone_screen.visible and main.drone_screen.system_name.text == "JUNIPER", 5) and main.drone_screen.modulate == Color(COLOURS[3]), "the drone shows JUNIPER in violet")
	await shot("drone")
	if pictures != "":
		finish()
		return
	key(KEY_HOME)
	var identity := {"name": "JUNIPER", "colour": COLOURS[3]}
	check(AI.read(main.session.home()) == identity, "the initial autosave keeps the identity")
	check(main.save_slot("Named") == "" and await until(idle), "named save completes")
	var saved: String = main.saves.path_of("Named")
	check(AI.read(saved) == identity, "named save keeps both choices")
	check(main.save_slot("Legacy") == "" and await until(idle), "second snapshot for a legacy save")
	DirAccess.remove_absolute(main.saves.path_of("Legacy").path_join(AI.FILE))
	check(await open_saved("Legacy") and main.drone_screen.ai_name == "" and main.drone_screen.ink == Color(COLOURS[0]), "legacy save loads directly with just its cyan CUBEOS mark")
	check(await open_saved("Named") and main.drone_screen.ai_name == "JUNIPER" and main.drone_screen.ink == Color(COLOURS[3]), "named save restores both choices without a boot screen")
	# Same picker, launched directly by a script. Its signal and the regular founding
	# both complete without the terminal, including resetting the previous world's identity.
	main.open_picker()
	if check(await candidate() and await until(func(): return main.busy() == ""), "a scripted candidate is ready"):
		main.picker._pick(0)
		check(not boot.visible and await until(idle, 60) and main.drone_screen.ai_name == "", "a scripted founding runs directly with factory identity")
	main.open_menu()
	await process_frame
	main.menu.buttons.new.grab_focus()
	key(KEY_ENTER)
	if not check(main.picker.visible, "the running world's New world button opens its picker"):
		finish()
		return
	if check(await candidate() and await until(func(): return main.busy() == ""), "another player founding is ready"):
		main.picker._cards[0].root.grab_focus()
		key(KEY_ENTER)
		key(KEY_ESCAPE)
		check(boot.visible and boot.prompt.visible and boot.field.has_focus(), "Esc skips the previously seen stream directly to the field")
		check(await until(func(): return boot.world_ready, 60) and boot.visible and main.session.view_held(), "a ready world waits under the prompt until confirmed")
		type_name("echo")
		click(boot.swatches[1])
		key(KEY_ENTER)
		check(await until(idle, 60) and main.drone_screen.ai_name == "ECHO", "Enter reveals the already drawn world with its new identity")
		var quit_slot: String = main.session.home()
		DirAccess.remove_absolute(quit_slot.path_join(AI.FILE))
		main.request_quit()
		check(await until(func(): return main.quit_called) and AI.read(quit_slot) == {"name": "ECHO", "colour": COLOURS[1]}, "the quit save writes the active identity before exit")
	finish()

func finish() -> void:
	main.world_view.detach()
	main.session.close()
	print("BOOT SCREEN TEST ", "PASSED" if failures == 0 else "FAILED")
	quit(0 if failures == 0 else 1)
