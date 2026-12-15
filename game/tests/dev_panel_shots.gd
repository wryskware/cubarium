extends SceneTree
## DEV-PANEL: the running game with the dev panel open, and the same moment without it, from
## a copy of a save. Needs a renderer, so it runs on a private display (never on Wrysk's
## screen). Run as a labd job with gpu = true, which selects the device:
##   CUBARIUM_HIDDEN_SCREEN=2560x1440 scripts/hidden.sh \
##       godot --path game --resolution 2560x1440 \
##       --script res://tests/dev_panel_shots.gd -- --save SAVE_DIR --out DIR [--budget 200]
## Copies SAVE_DIR into DIR/saves, loads it, and writes DIR/dev-panel-open.png and
## DIR/dev-panel-closed.png from the root viewport, or prints why not within --budget seconds.
## With --unfold "Water and edges" it also takes DIR/dev-panel-unfolded.png in the same world.

var main
var out := ""
var save := ""
var unfold := ""
var budget_s := 200.0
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
			"--unfold":
				unfold = args[i + 1]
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
	if not await until(func(): return main.has_world() and main.busy() == "" and main.world_view.frames_shown > 0, left.call() - 20.0):
		print("DEV-PANEL SHOTS: the world did not show in time (%s)" % main.world_view.problem())
		quit(1)
		return
	if main.menu.visible:
		main.close_menu()
	await seconds(minf(8.0, maxf(1.0, left.call() - 15.0)))
	await shot("dev-panel-closed")
	main.dev_panel.open()
	for i in 4:
		await seconds(1.0)
		print("DEV-PANEL readout: ", main.dev_panel._readout.text.replace("\n", " | "),
			"  (view frames shown %d)" % main.world_view.frames_shown)
	await shot("dev-panel-open")
	print("DEV-PANEL rect: ", main.dev_panel.get_global_rect(), " ui scale ", main.ui.scale)
	if unfold != "":
		main.dev_panel._groups[unfold].header.button_pressed = true
		for i in 3:
			await process_frame
		await shot("dev-panel-unfolded")
	print("DEV-PANEL SHOTS done in %d s: %s" % [(Time.get_ticks_msec() - started) / 1000, out])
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
	print("SHOT ", out.path_join(name + ".png"))
