extends SceneTree
## DOT-FONT: the neon UI's own scenes with another font file in Gridlite's place, for judging a
## dot font of our own beside Gridlite (design/ui/dot-font/build_font.py builds one with Gridlite's
## lattice, metrics and axes, so nothing but the file changes). It changes only this run's
## in-memory font resources; the game's defaults stay as they are. No world and no card: it draws
## with software GL on a private display, never on Wrysk's screen:
##   LIBGL_ALWAYS_SOFTWARE=1 scripts/hidden.sh godot --path game --rendering-method gl_compatibility \
##       --resolution 1920x1080 --script res://tests/dot_font_shots.gd -- \
##       --out DIR [--font FILE.ttf] --scenes res://ui/pause_menu.tscn,res://ui/save_slots.tscn
## Without --font the pictures are today's Gridlite. Writes DIR/<scene name>.png, one per scene,
## at the window's size. One size per run: an X11 window resized in place keeps its old
## framebuffer (the gallery wants --resolution 1920x2136).

## The theme's Gridlite roles (ui/neon/fonts/*.tres).
const ROLES := ["title", "chrome", "chrome_keycap", "chrome_negative", "chrome_pressed", "chrome_secondary"]

var out := ""
var font := ""
var scenes := PackedStringArray()
## Held so the swapped resources stay the cached ones every later load returns.
var _held := []


func _initialize() -> void:
	var args := OS.get_cmdline_user_args()
	for i in args.size() - 1:
		match args[i]:
			"--out": out = args[i + 1]
			"--font": font = args[i + 1]
			"--scenes": scenes = args[i + 1].split(",", false)
	if out == "" or scenes.is_empty():
		printerr("dot_font_shots: give --out DIR and --scenes A,B")
		quit(1)
		return
	run()


func run() -> void:
	DirAccess.make_dir_recursive_absolute(out)
	if font != "":
		var ff := FontFile.new()
		var err := ff.load_dynamic_font(font)
		if err != OK:
			printerr("dot_font_shots: can't load %s (%s)" % [font, error_string(err)])
			quit(1)
			return
		# Gridlite's import settings (fonts/gridlite-pe-vf-all.ttf.import)
		ff.antialiasing = TextServer.FONT_ANTIALIASING_GRAY
		ff.hinting = TextServer.HINTING_LIGHT
		ff.subpixel_positioning = TextServer.SUBPIXEL_POSITIONING_DISABLED
		ff.generate_mipmaps = false
		ff.multichannel_signed_distance_field = false
		ff.disable_embedded_bitmaps = true
		ff.keep_rounding_remainders = true
		ff.allow_system_fallback = true
		for r in ROLES:
			var fv: FontVariation = load("res://ui/neon/fonts/%s.tres" % r)
			fv.base_font = ff
			_held.append(fv)
		print("dot_font_shots: ", font.get_file(), " in place of Gridlite for ", ROLES.size(), " roles")
	var failed := false
	for s in scenes:
		var packed: PackedScene = load(s)
		if packed == null:
			printerr("dot_font_shots: can't load %s" % s)
			failed = true
			continue
		var node := packed.instantiate()
		root.add_child(node)
		for i in 12:
			await process_frame
		await RenderingServer.frame_post_draw
		var img := root.get_texture().get_image()
		var path := out.path_join(s.get_file().get_basename() + ".png")
		var err := img.save_png(path)
		print("SHOT %s %dx%d (%s)" % [path, img.get_width(), img.get_height(), error_string(err)])
		failed = failed or err != OK
		root.remove_child(node)
		node.queue_free()
		for i in 3:
			await process_frame
	quit(1 if failed else 0)
