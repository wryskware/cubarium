extends SceneTree
## Run each phase in a fresh process with the same scratch directory.
## After -- pass DIR and one of old, four, half, full, override, restored.
## In that order: each phase reads the file the one before saved. AA-SETTINGS: Antialiasing
## offers Off, Smooth and 4 samples, and Render scale is never disabled (it applies under every
## choice; until 2026-12-13 it was disabled under 4 samples). `upgrade` (alone, its own DIR)
## writes a file from before the change holding 4 samples beside 67 % and checks it loads as
## 4 samples at 100 % and is saved so, once; `upgraded` (after it, same DIR) then chooses 67 %
## and checks that choice is kept on the next load. `override` takes the launch
## flags it checks after the phase name: `-- DIR override --antialiasing four_samples
## --render-scale 100`. `picture` (a PNG path after it) and `renderer` read the 67 % choice
## `full` saved and need a renderer (a GPU), so not `--headless`.

func _initialize() -> void:
	run.call_deferred()


func run() -> void:
	var args := OS.get_cmdline_user_args()
	var shell = load("res://main.tscn").instantiate()
	shell.process_mode = Node.PROCESS_MODE_DISABLED
	shell.settings_path = args[0].path_join("sampling.cfg")
	shell.saves_root = args[0].path_join("saves")
	var expected := ["smooth", 100]
	var choose_scale := -1
	var choose_mode := -1
	match args[1]:
		"old":
			var old := ConfigFile.new()
			old.set_value("view", "sun_shadows", "map")
			if old.save(shell.settings_path) != OK:
				quit(1)
				return
			choose_scale = 2
			choose_mode = 2
		"four":
			expected = ["four_samples", 50]
			choose_mode = 1
		"half":
			expected = ["smooth", 50]
			choose_scale = 0
		"full":
			expected = ["smooth", 100]
			choose_scale = 1
		"override":
			expected = ["four_samples", 100]
		"restored", "picture", "renderer":
			expected = ["smooth", 67]
		"upgrade":
			var before := ConfigFile.new()
			before.set_value("view", "antialiasing", "four_samples")
			before.set_value("view", "render_scale", 67)
			if before.save(shell.settings_path) != OK:
				quit(1)
				return
			expected = ["four_samples", 100]
			choose_scale = 1
		"upgraded":
			expected = ["four_samples", 67]
		_:
			quit(1)
			return
	root.add_child(shell)
	shell.open_settings()
	var page = shell.settings_page
	var aa = page.get_node("%Antialiasing")
	var scale = page.get_node("%RenderScale")
	var ok: bool = shell.current_antialiasing() == expected[0] and shell.current_render_scale() == expected[1]
	ok = ok and aa.index == page.ANTIALIASING.find(expected[0]) and scale.index == page.RENDER_SCALES.find(expected[1])
	ok = ok and not scale.disabled
	if args[1] == "upgrade":
		var stored := ConfigFile.new()
		ok = ok and stored.load(shell.settings_path) == OK and stored.get_value("view", "render_scale") == 100
		ok = ok and stored.get_value("view", "antialiasing") == "four_samples"
	if choose_scale >= 0:
		scale.choose(choose_scale)
		ok = ok and shell.current_render_scale() == page.RENDER_SCALES[choose_scale]
	if choose_mode >= 0:
		aa.choose(choose_mode)
		ok = ok and shell.current_antialiasing() == page.ANTIALIASING[choose_mode] and not scale.disabled
	if args[1] == "renderer":
		var renderer := WorldRenderer.new()
		var repo := ProjectSettings.globalize_path("res://..").simplify_path()
		var error := renderer.start(repo.path_join("config/desktop/terrarium.toml"), repo, Vector2i(96, 64), 60.0)
		if error != "":
			printerr(error)
			ok = false
		else:
			shell.world_view.renderer = renderer
			for i in [0, 2, 1]:
				scale.choose(i)
				ok = ok and renderer.render_scale() == page.RENDER_SCALES[i]
			for i in [2, 0, 1]:
				aa.choose(i)
				ok = ok and renderer.antialiasing() == page.ANTIALIASING[i]
	if args[1] == "picture":
		# Let the opening focus and container layout finish before positioning the picture.
		for i in 4:
			await process_frame
		page.scroll.scroll_vertical = int(page.scroll.get_v_scroll_bar().max_value)
		for i in 3:
			await process_frame
		var visible_rows: Rect2 = page.scroll.get_global_rect()
		ok = ok and visible_rows.encloses(aa.get_global_rect()) and visible_rows.encloses(scale.get_global_rect())
		await RenderingServer.frame_post_draw
		ok = ok and root.get_texture().get_image().save_png(args[2]) == OK
	shell.free()
	print("SAMPLING PREFERENCE ", args[1], " ", "PASS" if ok else "FAIL")
	quit(0 if ok else 1)
