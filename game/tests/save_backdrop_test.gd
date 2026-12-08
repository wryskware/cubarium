extends SceneTree
## SAVE-BACKDROP: each save keeps a larger picture (backdrop.webp) beside its thumbnail, and the
## title and the loading screen show the save's backdrop, else its thumbnail, else the stand-in.
##   godot --headless --path game --script res://tests/save_backdrop_test.gd
## (a) The backdrop is made from the frame: scaled down to the width asked (never up), to the
##     view's shape, as WebP; nothing without a frame.
## (b) A manual save's commit and the autosave's picture write put it in the slot beside the
##     thumbnail, off the app's thread; a write called off writes neither.
## (c) The screens pick backdrop > thumbnail > stand-in, decoding off the app's thread.
## (The extension's autosave keeping both is world_save.rs's
## `automatic_saves_preserve_player_files_and_keep_the_right_thumbnail`.)

const MAIN := preload("res://main.tscn")
const SaveFiles := preload("res://ui/save_files.gd")
const SavePicture := preload("res://ui/save_picture.gd")
const View := preload("res://world/world_view.gd")

var failures := 0


class FakeSession extends RefCounted:
	var live := true
	var home_path := ""
	var generation := 1
	var notices: Array = []
	func status() -> Dictionary:
		return {"running": live, "paused": true, "saving": false, "loading": false, "generation": generation}
	func founding() -> Dictionary:
		return {"state": "done"}
	func home() -> String:
		return home_path
	func attach_home(path: String) -> void:
		home_path = path
	func pause() -> void:
		pass
	func resume() -> void:
		pass
	func cancel() -> void:
		pass
	func close() -> void:
		live = false
	func query(_kind: String, _args):
		return {}
	func query_send(_kind: String, _args) -> int:
		return 1
	func take_reply(_ticket: int) -> Dictionary:
		return {"state": "lost", "why": "fake session"}
	func take_notices() -> Array:
		var result := notices
		notices = []
		return result
	func take_save_notices() -> Array:
		return []
	func autosave() -> String:
		return ""
	func save(path: String) -> void:
		DirAccess.make_dir_recursive_absolute(path)
		var file := FileAccess.open(path.path_join("world-7.voxel"), FileAccess.WRITE)
		file.store_string("the new world")
		file.close()
		notices.append({"kind": "saved", "path": path})


func _initialize() -> void:
	run.call_deferred()


func check(ok: bool, message: String) -> void:
	print(("PASS " if ok else "FAIL ") + message)
	if not ok:
		failures += 1


func until(ready: Callable, limit: int) -> bool:
	for i in limit:
		if ready.call():
			return true
		await process_frame
	return ready.call()


func run() -> void:
	test_making()
	await test_view()
	await test_saves()
	await test_screens()
	print("SAVE BACKDROP TEST: %d failures" % failures)
	quit(1 if failures > 0 else 0)


## A frame of two halves, red over blue, so its shape survives the scaling.
func frame(w: int, h: int) -> Image:
	var img := Image.create_empty(w, h, false, Image.FORMAT_RGBA8)
	img.fill(Color.RED)
	img.fill_rect(Rect2i(0, h / 2, w, h - h / 2), Color.BLUE)
	return img


func makings(w: int, h: int, width: int) -> Dictionary:
	return {"frame": frame(w, h), "aspect": float(w) / h, "width": width, "quality": 0.8}


func decode(bytes: PackedByteArray) -> Image:
	var img := Image.new()
	return img if img.load_webp_from_buffer(bytes) == OK else null


# --- (a) making it --------------------------------------------------------------------------

func test_making() -> void:
	var small := decode(SaveFiles.backdrop_bytes(makings(400, 200, 100)))
	check(small != null and small.get_size() == Vector2i(100, 50), "making: scaled down to the width asked, the frame's shape kept (%s)" % [small.get_size() if small else null])
	if small != null:
		var top := small.get_pixel(50, 10)
		var bottom := small.get_pixel(50, 40)
		check(top.r > 0.8 and top.b < 0.2 and bottom.b > 0.8 and bottom.r < 0.2, "making: the picture is the frame's (red over blue)")
	var wide := makings(400, 200, 100)
	wide["aspect"] = 4.0
	var stretched := decode(SaveFiles.backdrop_bytes(wide))
	check(stretched != null and stretched.get_size() == Vector2i(100, 25), "making: drawn to the view's shape, as the free camera stretches its frame")
	var big := decode(SaveFiles.backdrop_bytes(makings(64, 32, 1280)))
	check(big != null and big.get_size() == Vector2i(64, 32), "making: never scaled up past the frame")
	var planned := makings(40, 20, 20)
	planned.erase("aspect")
	var cols := PackedInt32Array()
	for x in 40:
		cols.append(x)
	var rows := PackedInt32Array()
	for y in 20:
		rows.append(y)
	planned["plan"] = {"size": Vector2i(40, 20), "origin": Vector2i.ZERO, "cols": cols, "rows": rows}
	var copied := decode(SaveFiles.backdrop_bytes(planned))
	check(copied != null and copied.get_size() == Vector2i(20, 10), "making: a framed view is copied by its plan, then scaled")
	check(SaveFiles.backdrop_bytes({}).is_empty() and SaveFiles.backdrop_bytes({"aspect": 2.0, "width": 10}).is_empty(),
		"making: no frame, no backdrop")


## The view's paired capture: the same thumbnail as `capture_async`, and the backdrop's makings
## from the same frame (the free camera's whole frame; any other framing by a plan at the view's
## shape, at most the width asked and never wider than the frame); none with no frame.
func test_view() -> void:
	var view := View.new()
	view.size = Vector2(1920, 1080)
	root.add_child(view)
	view.set_process(false)
	view.renderer = RendererStub.new()
	view.baseline_size = Vector2i(256, 128)
	view.raster_size = Vector2i(256, 128)
	view.reset_framing()
	view._image = frame(256, 128)
	var got := []
	var t0 := Time.get_ticks_usec()
	view.capture_pair_async(Vector2i(320, 160), func(thumb_image, backdrop): got.append([thumb_image, backdrop]))
	var pair_ms := (Time.get_ticks_usec() - t0) / 1000.0
	var single := []
	view.capture_async(Vector2i(320, 160), func(image): single.append(image))
	check(got.size() == 1 and got[0][0].get_data() == single[0].get_data(), "view: the pair's thumbnail is capture_async's")
	var src: Dictionary = got[0][1]
	# The width asked (1280) is a ceiling: the 256 px frame is never scaled up to it.
	check(src.get("frame") == view._image and src.has("plan") and src["plan"]["size"] == Vector2i(256, 144),
		"view (framed): the backdrop is the frame copied by a plan at the view's shape, no wider than the frame")
	var made := decode(SaveFiles.backdrop_bytes(main_makings(src)))
	check(made != null and made.get_size() == Vector2i(256, 144), "view (framed): its backdrop is the view's shape at the frame's width")
	print("  the pair capture's work on the app's thread at 1920x1080 (plan included): %.1f ms" % pair_ms)
	view.frame_free = true
	view.raster_size = Vector2i(640, 360)
	view._image = frame(640, 360)
	got.clear()
	view.capture_pair_async(Vector2i(320, 160), func(thumb_image, backdrop): got.append([thumb_image, backdrop]))
	src = got[0][1]
	check(src.get("frame") == view._image and not src.has("plan") and is_equal_approx(float(src["aspect"]), 1920.0 / 1080.0),
		"view (free camera): the backdrop is the whole frame, at the view's shape")
	view._image = null
	view._texture = null
	got.clear()
	view.capture_pair_async(Vector2i(32, 16), func(thumb_image, backdrop): got.append([thumb_image, backdrop]))
	check(got.size() == 1 and got[0][0] == null and got[0][1].is_empty(), "view: no frame, no thumbnail and no backdrop")
	view.queue_free()
	await process_frame


func main_makings(src: Dictionary) -> Dictionary:
	var m := src.duplicate()
	m["width"] = 1280
	m["quality"] = 0.8
	return m


class RendererStub:
	extends RefCounted
	func set_camera(_zoom: float, _center: Vector2, _screen: Vector2i) -> void:
		pass
	func take_frame():
		return null
	func detach() -> void:
		pass
	func free_reset() -> void:
		pass


# --- (b) the saves ----------------------------------------------------------------------------

func start_main(dir: String):
	var main = MAIN.instantiate()
	main.saves_root = dir.path_join("saves")
	main.settings_path = dir.path_join("shell.cfg")
	main.autoload = false
	main.quit_hook = func(): pass
	root.add_child(main)
	await process_frame
	return main


func thumb() -> Image:
	var img := Image.create_empty(8, 4, false, Image.FORMAT_RGBA8)
	img.fill(Color.DARK_CYAN)
	return img


func test_saves() -> void:
	var temp := "/tmp/cubarium-save-backdrop-%d" % Time.get_ticks_usec()
	var main = await start_main(temp)
	var fake := FakeSession.new()
	fake.home_path = main.saves.path_of("World 1 (autosave)")
	main.session = fake
	var files: SaveFiles = main.saves.files
	var here_before := files.ran_on_app_thread

	# Width and quality come from shell.cfg.
	main.settings.set_value("saves", "backdrop_width", 60)
	var made: Dictionary = main._backdrop_makings({"frame": frame(200, 100), "aspect": 2.0})
	check(made["width"] == 60 and made["frame"] is Image, "config: the width comes from shell.cfg's [saves]")
	check(main._backdrop_makings({}).is_empty(), "config: no makings, none")

	# A manual save: its backdrop comes with its thumbnail and is committed with it.
	check(main.save_slot("Beta") == "", "manual save: asked")
	var serial: int = main.pending_save["serial"]
	main.pending_save["thumb_wait"] = true
	main._on_save_thumbnail(serial, thumb(), made)
	var slot: String = main.saves.path_of("Beta")
	check(await until(func(): return main.busy() == "" and FileAccess.file_exists(slot.path_join("thumb.png")), 240), "manual save: committed")
	var webp := Image.load_from_file(slot.path_join(SaveFiles.BACKDROP))
	check(webp != null and webp.get_size() == Vector2i(60, 30), "manual save: its backdrop beside its thumbnail, at the configured width")
	check(files.ran_on_app_thread == here_before, "manual save: made and written off the app's thread")
	var listed: Array = main.saves.list(FakeListing.new(["Beta"]))
	check(listed.size() == 1 and listed[0]["backdrop"] == slot.path_join(SaveFiles.BACKDROP), "listing: the save's backdrop is listed")

	# A manual save whose capture brought no picture: no backdrop either.
	check(main.save_slot("Gamma") == "", "manual save without a picture: asked")
	serial = main.pending_save["serial"]
	main.pending_save["thumb_wait"] = true
	main._on_save_thumbnail(serial, null, made)
	var gamma: String = main.saves.path_of("Gamma")
	check(await until(func(): return main.busy() == "" and DirAccess.dir_exists_absolute(gamma), 240), "manual save without a picture: committed")
	check(not FileAccess.file_exists(gamma.path_join(SaveFiles.BACKDROP)) and not FileAccess.file_exists(gamma.path_join("thumb.png")),
		"manual save without a picture: neither picture")

	# The autosave's pictures, written after it into the running world's autosave, replacing both.
	DirAccess.make_dir_recursive_absolute(fake.home_path)
	SaveFiles.write_bytes(fake.home_path.path_join(SaveFiles.BACKDROP), PackedByteArray([1, 2, 3]))
	main.pending_thumbnail = {"path": fake.home_path, "generation": fake.generation}
	main._on_autosave_thumbnail(main.pending_thumbnail, thumb(), -1, made)
	check(await until(func(): return FileAccess.file_exists(fake.home_path.path_join("thumb.png")), 240), "autosave: thumbnail written")
	webp = Image.load_from_file(fake.home_path.path_join(SaveFiles.BACKDROP))
	check(webp != null and webp.get_size() == Vector2i(60, 30), "autosave: its backdrop replaced with the new one")
	check(files.ran_on_app_thread == here_before, "autosave: written off the app's thread")
	var d := DirAccess.open(main.saves.staging)
	var left := []
	if d != null:
		d.include_hidden = true
		left = Array(d.get_files()).filter(func(f): return f.begins_with(".thumb-"))
	check(left.is_empty(), "autosave: no temporary picture left in staging %s" % [left])

	# A write called off (its folder renamed meanwhile) writes neither picture.
	var job: Dictionary = main.saves.thumb_job(gamma, thumb(), made)
	var guard := SaveFiles.Guard.new()
	guard.off = true
	job["guard"] = guard
	SaveFiles.run(job)
	check(not FileAccess.file_exists(gamma.path_join(SaveFiles.BACKDROP)) and not FileAccess.file_exists(gamma.path_join("thumb.png")),
		"called off: neither picture written")
	main.queue_free()
	await process_frame
	SaveFiles.remove_tree(temp)


class FakeListing extends RefCounted:
	var names: Array
	func _init(n: Array) -> void:
		names = n
	func query(_kind: String, _args):
		return names.map(func(n): return {"name": n, "loadable": true})


# --- (c) the screens --------------------------------------------------------------------------

func test_screens() -> void:
	var temp := "/tmp/cubarium-save-backdrop-screens-%d" % Time.get_ticks_usec()
	var both := temp.path_join("Both")
	var old := temp.path_join("Old")
	var none := temp.path_join("None")
	for dir in [both, old, none]:
		DirAccess.make_dir_recursive_absolute(dir)
	var backdrop_picture := frame(64, 32)
	backdrop_picture.convert(Image.FORMAT_RGB8)
	SaveFiles.write_bytes(both.path_join(SaveFiles.BACKDROP), backdrop_picture.save_webp_to_buffer(false))
	thumb().save_png(both.path_join("thumb.png"))
	thumb().save_png(old.path_join("thumb.png"))
	check(SavePicture.pick(both) == both.path_join(SaveFiles.BACKDROP) and SavePicture.pick(old) == old.path_join("thumb.png")
		and SavePicture.pick(none) == "" and SavePicture.pick("") == "", "pick: backdrop, else thumbnail, else none")

	# The title: Continue's save behind it.
	var title = load("res://ui/main_screen.tscn").instantiate()
	root.add_child(title)
	var world: TextureRect = title.get_node("World")
	var stand_in := world.texture
	title.show_save({"name": "Both", "meta": {}, "thumb": both.path_join("thumb.png"), "backdrop": both.path_join(SaveFiles.BACKDROP)})
	check(world.texture == stand_in, "title: the stand-in while the picture is decoded (the first frame never waits)")
	check(await until(func(): return not title.backdrop.waiting(), 240) and world.texture != stand_in
		and world.texture.get_size() == Vector2(64, 32), "title: Continue's save's backdrop behind it")
	check(world.texture_filter == CanvasItem.TEXTURE_FILTER_LINEAR_WITH_MIPMAPS and world.stretch_mode == TextureRect.STRETCH_KEEP_ASPECT_COVERED,
		"title: scaled smoothly, covering the screen with its shape kept")
	title.show_save({"name": "Old", "meta": {}, "thumb": old.path_join("thumb.png"), "backdrop": ""})
	check(await until(func(): return not title.backdrop.waiting(), 240) and world.texture != stand_in
		and world.texture.get_size() == Vector2(8, 4), "title: an old save shows its thumbnail")
	title.show_save({})
	check(world.texture == stand_in and world.texture_filter == CanvasItem.TEXTURE_FILTER_NEAREST, "title: no save, the stand-in as before")
	title.show_save({"name": "None", "meta": {}, "thumb": "", "backdrop": ""})
	check(world.texture == stand_in, "title: a save with no picture, the stand-in")
	title.queue_free()

	# The loading screen: the save being opened behind its scrim; the picture the title decoded
	# is shown at once.
	var title2 = load("res://ui/main_screen.tscn").instantiate()
	root.add_child(title2)
	title2.show_save({"name": "Both", "meta": {}, "thumb": both.path_join("thumb.png"), "backdrop": both.path_join(SaveFiles.BACKDROP)})
	await until(func(): return not title2.backdrop.waiting(), 240)
	title2.queue_free()
	var loading = load("res://ui/loading_screen.tscn").instantiate()
	root.add_child(loading)
	var lworld: TextureRect = loading.get_node("World")
	var lstand := lworld.texture
	loading.close()  # Without a shell it opens showing its sample; the app's opens hidden.
	loading.open("Opening", true, both)
	check(lworld.visible and lworld.texture != lstand and lworld.texture.get_size() == Vector2(64, 32) and loading.picture.decodes == 0,
		"loading: the backdrop the title decoded, at once")
	loading.close()
	loading.open("Opening", true, old)
	check(await until(func(): return not loading.picture.waiting(), 240) and lworld.texture.get_size() == Vector2(8, 4),
		"loading: an old save shows its thumbnail")
	loading.close()
	loading.open("Opening", true, none)
	check(lworld.texture == lstand, "loading: a save with no picture, the stand-in")
	loading.close()
	loading.open("Opening", false, both)
	check(not lworld.visible, "loading: a world running behind it still shows through")
	loading.queue_free()
	await process_frame
	SaveFiles.remove_tree(temp)
