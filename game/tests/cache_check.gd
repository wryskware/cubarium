extends SceneTree
## APP-CACHE: the app starts, shows its first preview picture, and quits through the menu;
## the renderer's pipeline cache is saved on the way (as frames compile, and at the
## renderer's drop). Needs the real renderer, and caches of its own, never the app's:
##   XDG_DATA_HOME=DIR/data XDG_CACHE_HOME=DIR/cache CUBARIUM_RENDER_TIMING=1 \
##       godot --headless --path game --script res://tests/cache_check.gd -- [--size terrarium] [--seed 5]
## The wrapper reads the `pipeline cache save` timing lines and the files under the user data
## dir's pipeline-cache/, and checks the exit code (0: every thread joined before unload).
## Prints `CACHE` lines.

const WorldViews := preload("res://ui/world_views.gd")

var main
var size := "terrarium"
var seed := "5"
var saves_dir := ""


func _initialize() -> void:
	saves_dir = OS.get_user_data_dir().path_join("cache-check-saves")
	var args := OS.get_cmdline_user_args()
	for i in args.size() - 1:
		match args[i]:
			"--size": size = args[i + 1]
			"--seed": seed = args[i + 1]
	print("CACHE user data dir ", OS.get_user_data_dir())
	run()


func run() -> void:
	preload("res://ui/saves.gd").remove_tree(saves_dir)
	main = load("res://main.tscn").instantiate()
	main.saves_root = saves_dir
	main.settings_path = saves_dir + ".cfg"
	main.autoload = false
	main.quit_hook = func(): pass
	root.add_child(main)
	main._on_menu("new")
	await process_frame
	main.picker.select(size)
	main.picker._seed.text = seed
	var refused: String = main.picker.generate()
	if refused != "":
		print("CACHE FAIL refused: ", refused)
		finish(1)
		return
	var deadline := Time.get_ticks_msec() + 240 * 1000
	while Time.get_ticks_msec() < deadline:
		var wv = card_view(0)
		if wv != null and wv.frames_shown > 0:
			print("CACHE first preview picture at %d ms" % Time.get_ticks_msec())
			finish(0)
			return
		await process_frame
	print("CACHE FAIL no preview picture in 240 s")
	finish(1)


func card_view(i: int):
	if main.picker._cards.size() <= i:
		return null
	var holder: Control = main.picker._cards[i]["holder"]
	for child in holder.get_children():
		if child is SubViewportContainer:
			return WorldViews.framed_view(child)
	return null


func finish(code: int) -> void:
	main.picker.leave()
	preload("res://ui/saves.gd").remove_tree(saves_dir)
	DirAccess.remove_absolute(saves_dir + ".cfg")
	print("CACHE quitting at %d ms" % Time.get_ticks_msec())
	quit(code)
