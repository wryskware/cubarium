extends SceneTree
## LOAD-PROGRESS pictures: the loading screen by itself (no world, no renderer) in each part of
## a load, its bar at a reading typical of that part, inside a canvas shrunk to the window as
## main.gd does. Needs a renderer, so it runs on a private display (never on Wrysk's screen):
##   LIBGL_ALWAYS_SOFTWARE=1 scripts/hidden.sh godot --path game --display-driver x11 \
##       --rendering-method gl_compatibility --resolution 1920x1080 \
##       --script res://tests/load_progress_shots.gd -- --out DIR
## Writes DIR/load-save.png, load-read.png, load-rebuild.png, load-view.png; then
## `python3 game/tests/load_progress_sheet.py DIR` makes DIR/load-progress-sheet.png.

const LoadingScreen := preload("res://ui/loading_screen.tscn")
const WindowFit := preload("res://ui/window_fit.gd")

const PARTS := [
	["save", "Saving this world, then opening \"World 2\"…", 0.06, "Saving this world…"],
	["read", "Opening \"World 2\"…", 0.22, "Reading the save…"],
	["rebuild", "Opening \"World 2\"…", 0.41, "Rebuilding the world… (3 of 6: animals)"],
	["view", "Opening \"World 2\"…", 0.78, "Preparing the view… (water)"],
]

var out := ""


func _initialize() -> void:
	var args := OS.get_cmdline_user_args()
	for i in args.size() - 1:
		if args[i] == "--out":
			out = args[i + 1]
	if out == "":
		out = OS.get_user_data_dir().path_join("load-progress-shots")
	DirAccess.make_dir_recursive_absolute(out)
	run()


func run() -> void:
	await frames(2)
	print("window ", root.size)
	for p in PARTS:
		var c := Control.new()
		root.add_child(c)
		var screen = LoadingScreen.instantiate()
		c.add_child(screen)
		await frames(2)
		WindowFit.apply(c, Vector2(root.size))
		screen.open(p[1], true)
		screen.show_progress(p[2], p[3])
		# The eased bar caught up with its reading.
		screen.shown = p[2]
		screen.progress.value = p[2]
		await frames(4)
		await shot("load-" + p[0])
		c.queue_free()
		await frames(2)
	print("LOAD PROGRESS SHOTS done: ", out)
	quit(0)


func shot(name: String) -> void:
	await RenderingServer.frame_post_draw
	var img := root.get_texture().get_image()
	img.save_png(out.path_join(name + ".png"))
	print("SHOT ", out.path_join(name + ".png"))


func frames(n: int) -> void:
	for i in n:
		await process_frame
