extends SceneTree
## SAVE-BACKDROP: pictures of the title (Continue's card on its save) and the loading screen,
## each over a save with a backdrop made from a real frame and over an old save (thumbnail
## only), plus the backdrop's bytes and times. Needs a renderer, so it runs on a private
## display (never on Wrysk's screen):
##   scripts/hidden.sh godot --path game --resolution 3840x2160 \
##       --script res://tests/save_backdrop_shots.gd -- --frame FRAME.png --out DIR [--tag 4k]
## The backdrop is made as a save makes it (save_files.gd `backdrop_bytes`, the free camera's
## whole frame) at main.gd's default width and quality. Writes DIR/<screen>-<save>-<tag>.png.

const SaveFiles := preload("res://ui/save_files.gd")
const MainGd := preload("res://main.gd")

var out := ""
var frame_path := ""
var tag := ""


func _initialize() -> void:
	var args := OS.get_cmdline_user_args()
	for i in args.size() - 1:
		match args[i]:
			"--out": out = args[i + 1]
			"--frame": frame_path = args[i + 1]
			"--tag": tag = args[i + 1]
	DirAccess.make_dir_recursive_absolute(out)
	run.call_deferred()


func run() -> void:
	var frame := Image.load_from_file(frame_path)
	frame.convert(Image.FORMAT_RGBA8)
	var work := out.path_join(".saves-" + tag)
	var fresh := work.path_join("World 5 (autosave)")
	var old := work.path_join("World 4 (autosave)")
	DirAccess.make_dir_recursive_absolute(fresh)
	DirAccess.make_dir_recursive_absolute(old)
	var thumb := _thumb(frame)
	thumb.save_png(fresh.path_join(SaveFiles.THUMB))
	thumb.save_png(old.path_join(SaveFiles.THUMB))
	var makings := {"frame": frame, "aspect": float(frame.get_width()) / frame.get_height(),
		"width": MainGd.BACKDROP_WIDTH, "quality": MainGd.BACKDROP_QUALITY}
	var t0 := Time.get_ticks_usec()
	var webp := SaveFiles.backdrop_bytes(makings)
	var made_ms := (Time.get_ticks_usec() - t0) / 1000.0
	SaveFiles.write_bytes(fresh.path_join(SaveFiles.BACKDROP), webp)
	t0 = Time.get_ticks_usec()
	var decoded := Image.load_from_file(fresh.path_join(SaveFiles.BACKDROP))
	var decode_ms := (Time.get_ticks_usec() - t0) / 1000.0
	print("BACKDROP frame %dx%d -> %dx%d webp q%.2f: %d bytes; made in %.1f ms (save files' thread), decoded in %.1f ms" % [
		frame.get_width(), frame.get_height(), decoded.get_width(), decoded.get_height(), MainGd.BACKDROP_QUALITY,
		webp.size(), made_ms, decode_ms])
	var slot_meta := {"day": 11, "time_of_day": "22:15", "animals": [["colonist", 6]], "saved_unix_s": int(Time.get_unix_time_from_system())}
	for save in [["backdrop", fresh], ["thumb-only", old]]:
		var dir: String = save[1]
		var slot := {"name": dir.get_file(), "meta": slot_meta, "thumb": dir.path_join(SaveFiles.THUMB),
			"backdrop": dir.path_join(SaveFiles.BACKDROP) if FileAccess.file_exists(dir.path_join(SaveFiles.BACKDROP)) else ""}
		var title = load("res://ui/main_screen.tscn").instantiate()
		root.add_child(title)
		print("STEP title ", save[0])
		title.show_save(slot)
		await _settle(title.backdrop)
		await _shot("title-continue-%s-%s" % [save[0], tag], title.backdrop.shown_path)
		title.queue_free()
		var loading = load("res://ui/loading_screen.tscn").instantiate()
		root.add_child(loading)
		loading.close()  # Without a shell it opens showing its sample; the app's opens hidden.
		loading.open("Opening \"%s\"…" % dir.get_file(), true, dir)
		await _settle(loading.picture)
		await _shot("loading-%s-%s" % [save[0], tag], loading.picture.shown_path)
		loading.queue_free()
	SaveFiles.remove_tree(work)
	quit(0)


## The thumbnail a save of this frame gets: fitted into 320x160 with black bars (main.gd THUMB,
## world_view.gd `capture`).
func _thumb(frame: Image) -> Image:
	var fit := Vector2i(320, int(320.0 * frame.get_height() / frame.get_width()))
	if fit.y > 160:
		fit = Vector2i(int(160.0 * frame.get_width() / frame.get_height()), 160)
	var small := frame.duplicate()
	small.resize(fit.x, fit.y, Image.INTERPOLATE_LANCZOS)
	var out_image := Image.create_empty(320, 160, false, Image.FORMAT_RGBA8)
	out_image.fill(Color.BLACK)
	out_image.blit_rect(small, Rect2i(Vector2i.ZERO, fit), (Vector2i(320, 160) - fit) / 2)
	return out_image


func _settle(picture) -> void:
	for i in 120:
		if not picture.waiting() and i > 10:
			break
		await process_frame
	await RenderingServer.frame_post_draw


func _shot(name: String, shown: String) -> void:
	var path := out.path_join(name + ".png")
	root.get_texture().get_image().save_png(path)
	print("SHOT ", path, " ", root.get_texture().get_size(), " showing ", shown if shown != "" else "the stand-in")
