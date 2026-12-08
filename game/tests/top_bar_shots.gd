extends SceneTree
## TOP-BAR: pictures of the top bar in the running game, from a copy of a save, at the app's
## default settings (a fresh settings file): the bar with colony mode off, in colony mode (the
## dev toggle), with the dev panel's Full weather on, and with the dev panel open. Each picture
## is written whole and as a crop of the top right. Needs a renderer, so it runs on a private
## display (never on Wrysk's screen):
##   CUBARIUM_HIDDEN_SCREEN=3840x2160 scripts/hidden.sh godot --path game --resolution 3840x2160 \
##       --script res://tests/top_bar_shots.gd -- --save SAVE_DIR --out DIR [--budget 240]
## Prints the frames' rectangles and whether any two of the bar, the rail, the dev panel and
## the notices overlap.

var main
var out := ""
var save := ""
var budget_s := 240.0
var started := 0


func _initialize() -> void:
	started = Time.get_ticks_msec()
	var args := OS.get_cmdline_user_args()
	for i in args.size() - 1:
		match args[i]:
			"--out":
				out = args[i + 1]
			"--save":
				save = args[i + 1]
			"--budget":
				budget_s = float(args[i + 1])
	if out == "" or save == "":
		printerr("Give --save SAVE_DIR and --out DIR")
		quit(1)
		return
	run.call_deferred()


func run() -> void:
	var saves := out.path_join("saves")
	preload("res://ui/saves.gd").remove_tree(saves)
	var slot := saves.path_join("World (autosave)")
	DirAccess.make_dir_recursive_absolute(slot)
	var d := DirAccess.open(save)
	for f in d.get_files():
		DirAccess.copy_absolute(save.path_join(f), slot.path_join(f))
	main = load("res://main.tscn").instantiate()
	main.saves_root = saves
	main.settings_path = out.path_join("settings.cfg")
	main.quit_hook = func(): pass
	root.add_child(main)
	await process_frame
	main.load_slot("World (autosave)")
	var left := func() -> float: return budget_s - (Time.get_ticks_msec() - started) / 1000.0
	if not await until(func(): return main.has_world() and main.busy() == "" and main.world_view.frames_shown > 0, left.call() - 40.0):
		print("TOP-BAR SHOTS: the world did not show in time (%s)" % main.world_view.problem())
		quit(1)
		return
	if main.menu.visible:
		main.close_menu()
	await seconds(minf(6.0, maxf(1.0, left.call() - 40.0)))
	print("TOP-BAR SHOTS: colonists in the save: %s" % main._has_colonists())
	main.colony_forced = false
	main._sync_colony_mode()
	await seconds(1.0)
	await shot("top-bar-no-colony-mode")
	main.colony_forced = true
	main._sync_colony_mode()
	await seconds(2.0)
	await shot("top-bar-colony-mode")
	main.colony_forced = false
	main._sync_colony_mode()
	main.top_bar.set_full_weather(true)
	await seconds(1.0)
	print("TOP-BAR full weather: ", main.top_bar.weather_text)
	await shot("top-bar-full-weather")
	main.dev_panel.open()
	for i in 3:
		await seconds(1.0)
		print("TOP-BAR sim readout: ", main.dev_panel.sim_text().replace("\n", " | "))
	await shot("top-bar-dev-panel")
	print("TOP-BAR SHOTS done in %d s: %s" % [(Time.get_ticks_msec() - started) / 1000, out])
	main.world_view.detach()
	quit(0)


func until(ok: Callable, limit_s: float) -> bool:
	var end := Time.get_ticks_msec() + int(limit_s * 1000.0)
	while Time.get_ticks_msec() < end:
		if ok.call():
			return true
		await process_frame
	return ok.call()


func seconds(s: float) -> void:
	await create_timer(s).timeout


func shot(name: String) -> void:
	await RenderingServer.frame_post_draw
	var img := root.get_texture().get_image()
	img.save_png(out.path_join(name + ".png"))
	var w := img.get_width()
	var h := img.get_height()
	var crop := img.get_region(Rect2i(w / 2, 0, w - w / 2, h / 3))
	crop.save_png(out.path_join(name + "-crop.png"))
	print("SHOT ", out.path_join(name + ".png"))
	_overlaps(name)


## Every pair of the frames on screen that overlap (screen pixels), for the record.
func _overlaps(name: String) -> void:
	var frames := {"bar": main.top_bar, "rail": main.colony.rail, "tools": main.colony.tools,
		"log": main.colony.log_line, "dev panel": main.dev_panel, "notices": main.notices,
		"inspect": main.inspect}
	var rects := {}
	for k in frames:
		var c: Control = frames[k]
		if c != null and c.is_visible_in_tree():
			rects[k] = c.get_global_rect()
	var hits := []
	var keys := rects.keys()
	for i in keys.size():
		for j in range(i + 1, keys.size()):
			if rects[keys[i]].intersects(rects[keys[j]]):
				hits.append("%s/%s" % [keys[i], keys[j]])
	print("TOP-BAR %s: rects %s; overlaps %s" % [name, rects, hits if not hits.is_empty() else "none"])
