extends SceneTree
## SUMMON-AGES pictures: the summon page by itself over its editor stand-in picture, with
## Young adults picked and focused (as it opens), with Mixed ages picked, and with the focus on
## Summon. Needs a renderer, so it runs on a private display (never on Wrysk's screen):
##   LIBGL_ALWAYS_SOFTWARE=1 scripts/hidden.sh godot --path game --display-driver x11 \
##       --rendering-method gl_compatibility --resolution 1920x1080 \
##       --script res://tests/summon_ages_shots.gd -- --out DIR
## Writes DIR/summon-ages-1-young.png, -2-mixed.png, -3-summon-focus.png; then
## `python3 game/tests/summon_ages_sheet.py DIR` makes DIR/summon-ages-sheet.png.

const PageScene := preload("res://ui/summon_page.tscn")

var out := ""


func _initialize() -> void:
	var args := OS.get_cmdline_user_args()
	for i in args.size() - 1:
		if args[i] == "--out":
			out = args[i + 1]
	if out == "":
		out = OS.get_user_data_dir().path_join("summon-ages-shots")
	DirAccess.make_dir_recursive_absolute(out)
	run()


func run() -> void:
	var page = PageScene.instantiate()
	root.add_child(page)
	await frames(3)
	page.open()
	await frames(4)
	await shot("summon-ages-1-young")
	page.choose("mixed")
	page.rows["mixed"].grab_focus()
	await frames(4)
	await shot("summon-ages-2-mixed")
	page.choose("young")
	page.summon_button.grab_focus()
	await frames(4)
	await shot("summon-ages-3-summon-focus")
	print("SUMMON AGES SHOTS done: ", out)
	page.queue_free()
	await frames(2)
	quit(0)


func shot(name: String) -> void:
	await RenderingServer.frame_post_draw
	var img := root.get_texture().get_image()
	img.save_png(out.path_join(name + ".png"))
	print("SHOT ", out.path_join(name + ".png"))


func frames(n: int) -> void:
	for i in n:
		await process_frame
