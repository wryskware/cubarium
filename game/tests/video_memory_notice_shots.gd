extends SceneTree
## VRAM-FIT pictures: the video-memory notice in each state, in the notices' place (lower
## left, main.gd's 40 px margin) over a still world picture (`--backdrop PNG`, stretched; a
## dark fill without one). Needs a renderer, so it runs on a private display, never a screen:
##   godot-slot.sh --picture --path game --resolution 1920x1080 \
##       --script res://tests/video_memory_notice_shots.gd -- --out DIR [--backdrop PNG]
## (or LIBGL_ALWAYS_SOFTWARE=1 scripts/hidden.sh godot --display-driver x11
##  --rendering-method gl_compatibility ... with the same arguments).
## Writes DIR/notice-full.png (no notice), notice-lower-quality.png,
## notice-lower-resolution.png and notice-nothing.png.

const Main := preload("res://main.gd")
const Notices := preload("res://ui/notices.tscn")
const WindowFit := preload("res://ui/window_fit.gd")

const STATES := [["full", 0], ["lower-quality", 1], ["lower-resolution", 2], ["nothing", 3]]

var out := ""
var backdrop := ""


func _initialize() -> void:
	var args := OS.get_cmdline_user_args()
	for i in args.size() - 1:
		if args[i] == "--out":
			out = args[i + 1]
		elif args[i] == "--backdrop":
			backdrop = args[i + 1]
	if out == "":
		out = OS.get_user_data_dir().path_join("video-memory-notice-shots")
	DirAccess.make_dir_recursive_absolute(out)
	run()


func run() -> void:
	await frames(2)
	print("window ", root.size)
	var back: Control
	if backdrop != "" and FileAccess.file_exists(backdrop):
		var t := TextureRect.new()
		t.texture = ImageTexture.create_from_image(Image.load_from_file(backdrop))
		t.expand_mode = TextureRect.EXPAND_IGNORE_SIZE
		t.stretch_mode = TextureRect.STRETCH_KEEP_ASPECT_COVERED
		back = t
	else:
		var r := ColorRect.new()
		r.color = Color(0.03, 0.02, 0.08)
		back = r
	root.add_child(back)
	back.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	back.size = Vector2(root.size)
	for s in STATES:
		var ui := Control.new()
		root.add_child(ui)
		WindowFit.apply(ui, Vector2(root.size))
		var notices = Notices.instantiate()
		notices.shell = ui  # not null: the scene's samples go
		ui.add_child(notices)
		notices.offset_left = 40.0
		notices.offset_right = 760.0
		notices.offset_top = -40.0
		notices.offset_bottom = -40.0
		await frames(2)
		var text: String = Main.video_memory_notice(s[1])
		if text != "":
			notices.hold("video memory", text, Main.video_memory_warns(s[1]))
		await create_timer(0.5).timeout
		await shot("notice-" + s[0])
		ui.queue_free()
		await frames(2)
	print("VIDEO MEMORY NOTICE SHOTS done: ", out)
	quit(0)


func shot(name: String) -> void:
	await RenderingServer.frame_post_draw
	var img := root.get_texture().get_image()
	img.save_png(out.path_join(name + ".png"))
	print("SHOT ", out.path_join(name + ".png"))


func frames(n: int) -> void:
	for i in n:
		await process_frame
