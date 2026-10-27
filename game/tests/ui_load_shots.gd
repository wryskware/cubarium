extends SceneTree
## UI-LOAD pictures: the Settings tab scrolled to the top and to its end, and the loading
## screen, each by itself (no world, no renderer) inside a canvas shrunk to the window as
## main.gd does. Needs a renderer, so it runs on a private display (never on Wrysk's screen):
##   LIBGL_ALWAYS_SOFTWARE=1 scripts/hidden.sh godot --path game --display-driver x11 \
##       --rendering-method gl_compatibility --resolution 1920x1080 \
##       --script res://tests/ui_load_shots.gd -- --out DIR --tag 1080p [--settings] [--loading]
## Writes DIR/settings-TAG-top.png and DIR/settings-TAG-bottom.png (the last control focused,
## scrolled into view) with --settings, DIR/loading-TAG.png with --loading; then
## `python3 game/tests/ui_load_sheet.py DIR` makes DIR/ui-load-sheet.png.

const TabbedPage := preload("res://ui/tabbed_page/tabbed_page.tscn")
const LoadingScreen := preload("res://ui/loading_screen.tscn")
const WindowFit := preload("res://ui/window_fit.gd")

var out := ""
var tag := "shot"
var want_settings := false
var want_loading := false


func _initialize() -> void:
	var args := OS.get_cmdline_user_args()
	for i in args.size():
		match args[i]:
			"--out": out = args[i + 1]
			"--tag": tag = args[i + 1]
			"--settings": want_settings = true
			"--loading": want_loading = true
	if out == "":
		out = OS.get_user_data_dir().path_join("ui-load-shots")
	DirAccess.make_dir_recursive_absolute(out)
	run()


func canvas() -> Control:
	var c := Control.new()
	root.add_child(c)
	return c


func run() -> void:
	await frames(2)
	print("window ", root.size)
	if want_settings:
		var c := canvas()
		var page = TabbedPage.instantiate()
		c.add_child(page)
		await frames(2)
		WindowFit.apply(c, Vector2(root.size))
		page.show_tab("settings")
		await frames(6)
		await shot("settings-%s-top" % tag)
		var settings: Control = page.settings
		settings.get_node("%FineDraw").grab_focus()
		await frames(6)
		await shot("settings-%s-bottom" % tag)
		c.queue_free()
		await frames(2)
	if want_loading:
		var c := canvas()
		var screen = LoadingScreen.instantiate()
		c.add_child(screen)
		await frames(2)
		WindowFit.apply(c, Vector2(root.size))
		screen.open("Opening \"World 1 autosave\"…", true)
		await frames(20)
		await shot("loading-%s" % tag)
		c.queue_free()
		await frames(2)
	print("UI LOAD SHOTS done: ", out)
	quit(0)


func shot(name: String) -> void:
	await RenderingServer.frame_post_draw
	var img := root.get_texture().get_image()
	img.save_png(out.path_join(name + ".png"))
	print("SHOT ", out.path_join(name + ".png"))


func frames(n: int) -> void:
	for i in n:
		await process_frame
