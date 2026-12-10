extends "res://tests/boot_screen_test.gd"
## -- DIR [PICTURES], XDG_DATA_HOME under DIR. Capture through scripts/hidden.sh.
var waking
var screen
var view
var starts := 0

func new_game() -> bool:
	if main.has_world():
		main.open_menu()
		await process_frame
		main.menu.buttons.new.grab_focus()
		key(KEY_ENTER)
	else:
		click(main.menu.buttons.new)
	if not main.picker.visible or not await candidate() or not await until(func(): return main.busy() == ""):
		return false
	main.picker._cards[0].root.grab_focus()
	key(KEY_ENTER)
	if not boot.visible or not await until(func(): return boot.prompt.visible):
		return false
	type_name("juniper")
	click(boot.swatches[3])
	key(KEY_ENTER)
	return await until(func(): return waking.visible, 60)

func beat(seconds: float) -> bool:
	return await until(func():
		return waking.visible and waking.player.current_animation_position >= seconds, 20)

func plates() -> Array:
	return [screen.mark, screen.clock, screen.flight, screen.hints].map(
		func(plate): return plate.is_visible_in_tree())

func hold_fly(down: bool) -> void:
	var event := InputEventKey.new()
	event.keycode = KEY_W
	event.physical_keycode = KEY_W
	event.pressed = down
	Input.parse_input_event(event)
	Input.flush_buffered_events()

func run() -> void:
	var args := OS.get_cmdline_user_args()
	folder = args[0].simplify_path() if not args.is_empty() else ""
	if not folder.is_absolute_path() or not OS.get_user_data_dir().simplify_path().begins_with(folder + "/"):
		printerr("Use a fresh scratch DIR with XDG_DATA_HOME inside it.")
		quit(2)
		return
	if args.size() > 1:
		pictures = args[1]
	config = folder.path_join("world.toml")
	if pictures.is_empty():
		var file := FileAccess.open(config, FileAccess.WRITE)
		file.store_string(preload("res://tests/camera_pose_test.gd").WORLD)
		file.close()
	else:
		config = ProjectSettings.globalize_path("res://../config/desktop/terrarium.toml").simplify_path()
	root.size = Vector2i(1920, 1080)
	main = preload("res://main.tscn").instantiate()
	main.saves_root = folder.path_join("worlds")
	main.settings_path = folder.path_join("settings.cfg")
	main.quit_hook = func(): pass
	root.add_child(main)
	view = main.world_view
	view.config_path = config
	boot = main.boot
	waking = main.waking
	screen = main.drone_screen
	waking.visibility_changed.connect(func():
		if waking.visible:
			starts += 1)
	await process_frame
	if not check(await new_game(), "menu founding runs the terminal and cuts to the waking"):
		finish()
		return
	var camera: Dictionary = view.renderer.free_camera()
	check(view.drone and not boot.visible and not main.standard_hud.visible and not main.session.view_held(),
		"the live drone feed opens on the unheld new world")
	check(waking.tear == 1 and waking.mono == 1 and waking.blur == 0 and waking.effect.visible
		and waking.effect.material.get_shader_parameter("ink") == Color(COLOURS[3])
		and plates() == [false, false, false, false], "torn violet feed before any flight read-out")
	key(KEY_ESCAPE)
	check(waking.visible and not main.settings.get_value("shell", "waking_seen", false), "first Esc cannot skip")
	for code in [KEY_HOME, KEY_V, KEY_P, KEY_G, KEY_APOSTROPHE, KEY_TAB]:
		key(code)
	var pointer := [0]
	view.gui_input.connect(func(event):
		if event is InputEventMouseButton:
			pointer[0] += 1)
	click(view)
	hold_fly(true)
	await beat(0.28)
	hold_fly(false)
	check(view.drone and view.drone_velocity == Vector3.ZERO and camera.focus.is_equal_approx(view.renderer.free_camera().focus)
		and pointer[0] == 0 and not view.input_enabled and not main.player_paused and not main.menu.visible
		and not main.tabbed.visible and not main.dev_panel.visible and screen.selected == -1,
		"held flight, keys and a viewport click leave the camera and shell alone")
	await shot("torn-a")
	var jump: float = waking.effect.material.get_shader_parameter("jump")
	await beat(0.91)
	check(waking.effect.material.get_shader_parameter("jump") != jump, "the torn bands jump")
	await shot("torn-b")
	await beat(1.75)
	check(waking.tear == 0 and waking.mono == 1 and waking.blur == 0 and waking.feed_status == 2,
		"steady monochrome sync")
	await shot("synced")
	# --fixed-fps can run the whole clip between two ticks of the Rust simulation.
	# Hold this timeline key while observing the independent world clock.
	var start_tick: int = main.session.status().tick
	waking.player.pause()
	check(await until(func(): return main.session.status().tick > start_tick, 10) and waking.visible,
		"world ticks while the waking takes input")
	waking.player.play()
	await beat(2.33)
	check(waking.mono == 0 and waking.blur == 1 and waking.feed_status == 3, "full colour starts out of focus")
	await shot("out-of-focus")
	await beat(3.78)
	check(waking.blur == 0 and not waking.effect.visible and plates() == [false, false, false, false],
		"sharp world before the first read-out")
	await shot("sharp")
	await beat(4.42)
	check(plates() == [true, false, false, false] and screen.system_name.text == "JUNIPER", "system mark and name first")
	await beat(5.16)
	check(plates() == [true, true, false, false], "clock next, while the flight plate and hints are dark")
	check(angle_difference(deg_to_rad(camera.yaw), deg_to_rad(view.renderer.free_camera().yaw)) < deg_to_rad(-20)
		and view.renderer.free_camera().pitch < camera.pitch - 2, "drone turns left and tilts up")
	await shot("look-around")
	await beat(5.55)
	check(plates() == [true, true, true, false], "heading, height and speed come on together")
	await beat(7.35)
	check(angle_difference(deg_to_rad(camera.yaw), deg_to_rad(view.renderer.free_camera().yaw)) > deg_to_rad(20)
		and view.renderer.free_camera().pitch > camera.pitch + 2, "drone turns right and tilts down")
	await until(func(): return not waking.visible)
	check(view.input_enabled and view.drone and screen.hints_left > 7.9 and plates() == [true,true,true,true]
		and not waking.effect.visible, "handover in the clean drone view with eight fresh seconds of hints")
	var after: Dictionary = view.renderer.free_camera()
	check(absf(angle_difference(deg_to_rad(camera.yaw), deg_to_rad(after.yaw))) < 0.001
		and absf(camera.pitch - after.pitch) < 0.01 and camera.focus.distance_to(after.focus) < 0.01,
		"look returns to the starting heading, tilt and position")
	await shot("hand-over")
	var disk := ConfigFile.new()
	check(disk.load(main.settings_path) == OK and disk.get_value("shell", "waking_seen", false), "completion persists per player")
	if pictures == "":
		await check_other_entries()
	finish()

func check_other_entries() -> void:
	key(KEY_V)
	await process_frame
	check(not view.drone and main.standard_hud.visible, "V returns control to orbit")
	key(KEY_V)
	await process_frame
	check(view.drone and plates() == [true,true,true,true] and screen.hints_left > 7.9 and starts == 1, "ordinary V entry has the same HUD and no waking")
	key(KEY_HOME)
	await process_frame
	check(not view.drone, "Home leaves the drone")
	await until(idle)
	var slot: String = main.running_autosave()
	check(await open_saved(slot) and starts == 1, "load bypasses the waking")
	main.open_picker()
	if check(await candidate() and await until(func(): return main.busy() == ""), "scripted founding has a terrain"):
		main.picker._pick(0)
		check(await until(idle, 60) and starts == 1 and not view.drone, "scripted founding bypasses the waking")
	main._on_fixed_camera_changed(true)
	if check(await new_game(), "a later player founding opens the feed even with Fixed Camera"):
		await beat(5.15)
		key(KEY_ESCAPE)
		check(not waking.visible and view.drone and view.input_enabled and screen.hints_left > 7.9
			and not waking.effect.visible, "seen Esc hands over mid-turn")
		key(KEY_HOME)
		check(not view.drone and view.locked_view(), "leaving the opening drone restores the player's fixed orbit view")

func finish() -> void:
	main.world_view.detach()
	main.session.close()
	print("WAKING TEST ", "PASSED" if failures == 0 else "FAILED")
	quit(0 if failures == 0 else 1)
