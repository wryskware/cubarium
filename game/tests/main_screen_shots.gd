extends SceneTree
## Pictures of the main screen (the title on the world, ui/main_screen.tscn) as the app opens
## it: main.tscn over a saves folder holding one copied save (the card shows it), then over
## an empty one (no card, Continue disabled). Needs a renderer, so it runs on a private
## display (never on Wrysk's screen), on the RTX 5090:
##   MESA_VK_DEVICE_SELECT='10de:2b85!' scripts/hidden.sh godot --path game \
##       --resolution 1920x1080 --script res://tests/main_screen_shots.gd -- --out DIR [--save SLOT_DIR]
## Writes DIR/main-screen-save.png (only with --save) and DIR/main-screen-nosave.png, then
## `python3 game/tests/main_screen_sheet.py DIR MOCKUP.png` puts each beside the mockup.

const Saves := preload("res://ui/saves.gd")

var out := ""
var save := ""


func _initialize() -> void:
	var args := OS.get_cmdline_user_args()
	for i in args.size() - 1:
		match args[i]:
			"--out": out = args[i + 1]
			"--save": save = args[i + 1]
	if out == "":
		out = OS.get_user_data_dir().path_join("main-screen-shots")
	DirAccess.make_dir_recursive_absolute(out)
	run()


func run() -> void:
	if save != "":
		var saves := out.path_join("saves-one")
		Saves.remove_tree(saves)
		_copy(save, saves.path_join(save.rstrip("/").get_file()))
		await _shot(saves, "main-screen-save")
		Saves.remove_tree(saves)
		Saves.remove_tree(saves + ".staging")
	var empty := out.path_join("saves-none")
	Saves.remove_tree(empty)
	await _shot(empty, "main-screen-nosave")
	Saves.remove_tree(empty)
	Saves.remove_tree(empty + ".staging")
	quit(0)


func _shot(saves: String, name: String) -> void:
	var main = load("res://main.tscn").instantiate()
	main.saves_root = saves
	main.settings_path = saves + ".cfg"
	main.quit_hook = func(): pass
	root.add_child(main)
	for i in 20:
		await process_frame
	await RenderingServer.frame_post_draw
	var path := out.path_join(name + ".png")
	root.get_texture().get_image().save_png(path)
	var ms = main.menu.main_screen
	print("SHOT ", path, " card=", ms.get_node("Center/Page/Card").visible, " continue_disabled=",
		ms.buttons["resume"].disabled, " focus=", root.gui_get_focus_owner().name if root.gui_get_focus_owner() else "none")
	for n in ["Center/Page/Title", "Center/Page/Menu", "Center/Page/Card", "Center/Page/Card/Margin/Stack/Thumb"]:
		var c: Control = ms.get_node(n)
		print("  RECT ", n, " ", c.get_global_rect())
	main.queue_free()
	for i in 3:
		await process_frame
	DirAccess.remove_absolute(saves + ".cfg")


func _copy(from: String, to: String) -> void:
	DirAccess.make_dir_recursive_absolute(to)
	var d := DirAccess.open(from)
	for f in d.get_files():
		DirAccess.copy_absolute(from.path_join(f), to.path_join(f))
