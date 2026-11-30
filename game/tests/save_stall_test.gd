extends SceneTree
## APP-SAVE-STALL: saving, the autosave's thumbnail and the save list never do their file or
## GPU work on the app's frame, and give what they gave before.
##   godot --headless --path game --script res://tests/save_stall_test.gd
## (a) A capture moves its pixels in bulk (one blit per row and column) and gives the same
##     picture as the per-pixel copy it replaced, in each framing; `capture_async` gives it too.
## (b) A manual save's commit, a delete and the autosave thumbnail's write run on a thread of
##     their own; the save still waits for its thumbnail; the slot ends as before.
## (c) The save slots page lists through the session's thread (`saves_send`): the same slots in
##     the same order as the waiting listing, their thumbnails read off the app's thread.

const MAIN := preload("res://main.tscn")
const View := preload("res://world/world_view.gd")
const Saves := preload("res://ui/saves.gd")
const SaveFiles := preload("res://ui/save_files.gd")

var failures := 0


class FakeSession extends RefCounted:
	var live := true
	var home_path := ""
	var generation := 1
	var notices: Array = []
	## Saves are written at once; their `saved` notice is held here until `release`.
	var held: Array = []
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
		held.append({"kind": "saved", "path": path})
	func release() -> void:
		notices.append_array(held)
		held = []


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
	await test_capture()
	await test_save_commit_off_thread()
	await test_delete_off_thread()
	await test_listing()
	print("SAVE STALL TEST: %d failures" % failures)
	quit(1 if failures > 0 else 0)


# --- (a) the capture --------------------------------------------------------------------

## The capture as it was made before APP-SAVE-STALL, pixel by pixel through
## `_screen_to_frame`: the picture the bulk capture must give.
func per_pixel_capture(view, target_size: Vector2i, image: Image) -> Image:
	var out := Image.create_empty(maxi(target_size.x, 1), maxi(target_size.y, 1), false, Image.FORMAT_RGBA8)
	out.fill(Color.BLACK)
	var scale := minf(float(target_size.x) / view.size.x, float(target_size.y) / view.size.y)
	var fit := Vector2i(maxi(1, int(view.size.x * scale)), maxi(1, int(view.size.y * scale)))
	var origin := (target_size - fit) / 2
	for y in fit.y:
		for x in fit.x:
			var p := Vector2((x + 0.5) * view.size.x / fit.x, (y + 0.5) * view.size.y / fit.y)
			var source: Vector2 = view._screen_to_frame(p)
			if source.x >= 0.0:
				out.set_pixel(origin.x + x, origin.y + y, image.get_pixel(int(source.x), int(source.y)))
	return out


## A frame whose every pixel names its own column and row, so a pixel taken from the wrong
## place shows.
func coded_frame(w: int, h: int) -> Image:
	var data := PackedByteArray()
	data.resize(w * h * 4)
	for y in h:
		for x in w:
			var i := (y * w + x) * 4
			data[i] = x & 255
			data[i + 1] = y & 255
			data[i + 2] = ((x >> 8) & 15) | (((y >> 8) & 15) << 4)
			data[i + 3] = 255
	return Image.create_from_data(w, h, false, Image.FORMAT_RGBA8, data)


func test_capture() -> void:
	# Every 8-bit value survives get_pixel/set_pixel unchanged, so "the same picture" is exact.
	var probe := Image.create_empty(256, 1, false, Image.FORMAT_RGBA8)
	var bytes := PackedByteArray()
	for v in 256:
		bytes.append_array([v, 255 - v, v, 255])
	probe.set_data(256, 1, false, Image.FORMAT_RGBA8, bytes)
	var copy := Image.create_empty(256, 1, false, Image.FORMAT_RGBA8)
	for x in 256:
		copy.set_pixel(x, 0, probe.get_pixel(x, 0))
	check(copy.get_data() == probe.get_data(), "capture: a pixel's 8-bit values survive the per-pixel copy (so the bulk copy must match it exactly)")

	var view := View.new()
	view.size = Vector2(1000, 600)
	root.add_child(view)
	view.set_process(false)
	view.renderer = RendererStub.new()
	view.baseline_size = Vector2i(256, 128)
	view.raster_size = Vector2i(256, 128)
	view.reset_framing()
	view._image = coded_frame(256, 128)
	var framings := {
		"overview, letterboxed": func(): pass,
		"zoomed across the ring's seam": func():
			view._zoom = 2.0
			view._center = Vector2(250, 70)
			view._apply_pan(),
		"detail crop": func():
			view._zoom = 4.0
			view._center = Vector2(254, 64)
			view.frame_factor = 4.0
			view.frame_view_x = 888
			view.frame_view_y = 192
			view._image = coded_frame(1000, 600)
			view.raster_size = Vector2i(1000, 600)
			view._apply_pan(),
		"free camera": func():
			view.frame_free = true
			view.raster_size = Vector2i(1280, 720)
			view._image = coded_frame(1280, 720),
	}
	for name in framings:
		framings[name].call()
		for target in [Vector2i(320, 160), Vector2i(101, 61)]:
			var want := per_pixel_capture(view, target, view._image)
			var got: Image = view.capture(target)
			check(got.get_size() == want.get_size() and got.get_data() == want.get_data(),
				"capture (%s, %s): the bulk copy gives the per-pixel picture" % [name, target])
			var plan: Dictionary = view._capture_plan(target)
			var blits := 0
			for c in plan["cols"]:
				blits += 1 if c >= 0 else 0
			for r in plan["rows"]:
				blits += 1 if r >= 0 else 0
			var pixels: int = plan["cols"].size() * plan["rows"].size()
			print("  counts (%s, %s): per-pixel script copies before %d, blits after %d" % [name, target, pixels, blits])
			check(blits <= plan["cols"].size() + plan["rows"].size(), "capture (%s, %s): at most one blit per column and row" % [name, target])
		# The CPU path has the frame already: capture_async answers at once, the same picture,
		# and reads nothing back from the GPU.
		var answers := []
		view.capture_async(Vector2i(320, 160), func(image: Image): answers.append(image))
		check(answers.size() == 1 and answers[0].get_data() == view.capture(Vector2i(320, 160)).get_data() and view.capture_reads == 0,
			"capture_async (%s): on the CPU path, at once, the same picture, no GPU read" % name)
	view._image = null
	var none := []
	view.capture_async(Vector2i(32, 16), func(image: Image): none.append(image))
	# REVIEW-APP-FIX: with no frame there is no picture to hand on (it was a black one, which
	# then replaced a save's good thumbnail).
	check(none.size() == 1 and none[0] == null, "capture_async with no frame: answered once, with no picture")
	view.queue_free()
	await process_frame


# --- (b) the save's file work ------------------------------------------------------------

func start_main(dir: String):
	var main = MAIN.instantiate()
	main.saves_root = dir.path_join("saves")
	main.settings_path = dir.path_join("shell.cfg")
	main.autoload = false
	main.quit_hook = func(): pass
	root.add_child(main)
	await process_frame
	return main


func file_count(path: String) -> int:
	var n := 0
	var d := DirAccess.open(path)
	if d == null:
		return 0
	d.include_hidden = true
	n += d.get_files().size()
	for sub in d.get_directories():
		n += 1 + file_count(path.path_join(sub))
	return n


func test_save_commit_off_thread() -> void:
	var temp := "/tmp/cubarium-save-stall-%d" % Time.get_ticks_usec()
	var main = await start_main(temp)
	var fake := FakeSession.new()
	fake.home_path = main.saves.path_of("World 1 (autosave)")
	main.session = fake
	# The slot being overwritten holds a whole previous world: many files to delete.
	var old: String = main.saves.path_of("Beta")
	DirAccess.make_dir_recursive_absolute(old.path_join("layers"))
	for i in 400:
		var f := FileAccess.open(old.path_join("layers").path_join("chunk-%d.bin" % i), FileAccess.WRITE)
		f.store_string("old")
	var before: int = file_count(old)
	var files: SaveFiles = main.saves.files
	var off_before := files.ran_off_thread
	var here_before := files.ran_on_app_thread

	check(main.save_slot("Beta") == "", "save: asked")
	var serial: int = main.pending_save["serial"]
	# As on a display: the thumbnail is still on its way back from the GPU when the world has saved.
	main.pending_save["thumb_wait"] = true
	fake.release()
	for i in 10:
		await process_frame
	check(main.busy() == "saving" and FileAccess.file_exists(old.path_join("layers/chunk-0.bin")),
		"save: the saved world waits for its thumbnail, the old slot untouched (%d files)" % before)
	var thumb := Image.create_empty(8, 4, false, Image.FORMAT_RGBA8)
	thumb.fill(Color.DARK_CYAN)
	main._on_save_thumbnail(serial, thumb)
	check(await until(func(): return main.busy() == "", 240), "save: committed once the thumbnail came")
	check(main.notices.said.has("Saved \"Beta\"."), "save: the same message as before")
	check(FileAccess.get_file_as_string(old.path_join("world-7.voxel")) == "the new world" and not DirAccess.dir_exists_absolute(old.path_join("layers")),
		"save: the slot holds the new world only")
	var written := Image.load_from_file(old.path_join("thumb.png"))
	check(written != null and written.get_data() == thumb.get_data(), "save: with its thumbnail")
	check(FileAccess.get_file_as_string(old.path_join("world-home")) == "World 1 (autosave)", "save: with its home link")
	check(not DirAccess.dir_exists_absolute(main.saves.staging.path_join(".previous-Beta")), "save: the previous world deleted")
	print("  counts (manual save): jobs off the app's thread %d, on it %d; the previous slot's %d files deleted off it"
		% [files.ran_off_thread - off_before, files.ran_on_app_thread - here_before, before])
	check(files.ran_off_thread - off_before >= 1 and files.ran_on_app_thread == here_before,
		"save: its commit (thumbnail, link, renames, delete) ran off the app's thread")

	# A late thumbnail for a save already done changes nothing.
	main._on_save_thumbnail(serial, thumb)
	check(main.pending_save.is_empty() and files.idle(), "save: a late thumbnail is ignored")

	# The autosave's thumbnail: written off the app's thread into the running world's autosave.
	DirAccess.make_dir_recursive_absolute(fake.home_path)
	main.pending_thumbnail = {"path": fake.home_path, "generation": fake.generation}
	main._on_autosave_thumbnail(main.pending_thumbnail, thumb)
	check(await until(func(): return FileAccess.file_exists(fake.home_path.path_join("thumb.png")), 240),
		"autosave thumbnail: written")
	check(files.ran_on_app_thread == here_before, "autosave thumbnail: written off the app's thread")
	main.queue_free()
	await process_frame
	SaveFiles.remove_tree(temp)


func test_delete_off_thread() -> void:
	var temp := "/tmp/cubarium-save-stall-del-%d" % Time.get_ticks_usec()
	var saves := Saves.new(temp.path_join("saves"))
	var slot := saves.path_of("Gone")
	DirAccess.make_dir_recursive_absolute(slot)
	for i in 200:
		FileAccess.open(slot.path_join("f%d" % i), FileAccess.WRITE).store_string("x")
	check(saves.delete("Gone") == "" and not saves.exists("Gone"), "delete: the slot is gone at once")
	var taken := []
	for i in 240:
		taken.append_array(saves.files.take())
		if saves.files.idle():
			break
		await process_frame
	var left := Array(DirAccess.get_directories_at(saves.staging)).filter(func(n): return n.begins_with(Saves.DISCARD))
	check(taken.size() == 1 and taken[0]["thread"] != OS.get_main_thread_id() and left.is_empty(),
		"delete: its 200 files deleted off the app's thread, nothing left aside (%s)" % [left])
	# A folder set aside that the app closed before deleting goes at the next start.
	var aside := saves.staging.path_join(Saves.DISCARD + "1-1-Old")
	DirAccess.make_dir_recursive_absolute(aside)
	saves = Saves.new(temp.path_join("saves"))
	saves.files.finish()
	check(not DirAccess.dir_exists_absolute(aside), "delete: a folder left aside is deleted at the next start")
	saves = null
	SaveFiles.remove_tree(temp)
	SaveFiles.remove_tree(temp.path_join("saves.staging"))


# --- (c) the save list ------------------------------------------------------------------

func test_listing() -> void:
	var temp := "/tmp/cubarium-save-stall-list-%d" % Time.get_ticks_usec()
	var saves := Saves.new(temp.path_join("saves"))
	var session := CubariumSession.new()
	var pictures := {}
	for name in ["Cedar", "Alder", "Birch (autosave)"]:
		var dir := saves.path_of(name)
		DirAccess.make_dir_recursive_absolute(dir)
		# A world file and no metadata: listed, not loadable (as an older build's save).
		FileAccess.open(dir.path_join("world-3.voxel"), FileAccess.WRITE).store_string("w")
		if name != "Alder":
			var img := Image.create_empty(6, 3, false, Image.FORMAT_RGBA8)
			img.fill(Color(name.length() / 20.0, 0.5, 0.25, 1.0))
			img.save_png(dir.path_join("thumb.png"))
			pictures[name] = img
	var want: Array = saves.list(session).map(func(s): return s["name"])
	check(want.size() == 3, "list: the waiting listing has the three slots (%s)" % [want])
	var ticket: int = saves.list_send(session)
	check(ticket >= 0, "list: the session reads it on its own thread")
	var got = null
	for i in 240:
		got = saves.list_take(session, ticket)
		if got != null:
			break
		await process_frame
	check(got != null and got.map(func(s): return s["name"]) == want, "list: the same slots in the same order (%s)" % [got])
	if got != null:
		var same := true
		var sync_rows: Array = saves.list(session)
		for i in got.size():
			for key in ["name", "loadable", "problem", "meta"]:
				same = same and str(got[i].get(key)) == str(sync_rows[i].get(key))
		check(same, "list: each slot's details as the waiting listing gives them")

	# The page: same rows, in order, with their thumbnails, filled in as they are read.
	var shell := ListShell.new()
	shell.saves = saves
	shell.session = session
	var page = load("res://ui/save_slots.tscn").instantiate()
	page.shell = shell
	root.add_child(page)
	await process_frame
	page.open("load")
	check(await until(func(): return page._rows.size() == 3, 240), "page: the rows arrive")
	var order := []
	for c in page._list.get_children():
		if c != page._empty:
			order.append(c.get_node("Margin/Columns/Info/Name").text)
	check(order == want, "page: in the listing's order (%s)" % [order])
	check(await until(func(): return page._thumbs_job == 0, 240), "page: the thumbnails are read")
	for name in pictures:
		var tex: Texture2D = page._rows[name]["thumb"].texture
		check(tex != null and tex.get_image().get_data() == pictures[name].get_data(), "page: %s shows its thumbnail" % name)
	check(page._rows["Alder"]["thumb"].texture == null, "page: a slot without a thumbnail shows none")
	check(page._thumbs.ran_on_app_thread == 0 and page._thumbs.ran_off_thread >= 1, "page: thumbnails read off the app's thread")
	page.queue_free()
	await process_frame
	saves = null
	SaveFiles.remove_tree(temp)


class ListShell:
	extends RefCounted
	var saves
	var session
	func busy() -> String:
		return ""
	func has_world() -> bool:
		return false
	func species_label(n: String) -> String:
		return n
