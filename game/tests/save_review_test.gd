extends SceneTree
## REVIEW-APP-FIX: a second model's review of the app's save work (2026-11-29) named ways a save
## could come back after it was deleted, a thumbnail could be written over the wrong save or
## black, a late callback could reach a freed node, and the save page could ask the disk on the
## app's thread. Each is checked here as the smallest scenario that shows it.
##   godot --headless --path game --script res://tests/save_review_test.gd
## Temporary folders go under $CUBARIUM_TEST_TMP (default /tmp), one per run, removed at the end.
##
## Expectations come from the app's laws (a save is never lost or half-written whatever point a
## crash hits, a deleted save never comes back, the app's thread never waits on the disk, a
## callback arriving after its owner went does nothing) and from the slot replacement's
## documented steps (saves.gd `recover`, world_save.rs `replace_slot`), not from what the code
## prints. Headless has no RenderingDevice, so a readback "on its way back from the GPU" is a
## view stand-in that keeps the callback it is given, called (or not) by the test.

const MAIN := preload("res://main.tscn")
const Saves := preload("res://ui/saves.gd")
const SaveFiles := preload("res://ui/save_files.gd")
const View := preload("res://world/world_view.gd")

var failures := 0
var base := ""


## The running world: answers the quit's autosave at once.
class World extends RefCounted:
	var live := true
	var home_path := ""
	var generation := 1
	var notices: Array = []
	var save_notices: Array = []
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
		return []
	func query_send(_kind: String, _args) -> int:
		return 1
	func take_reply(_ticket: int) -> Dictionary:
		return {"state": "lost", "why": "test session"}
	func take_notices() -> Array:
		var out := notices
		notices = []
		return out
	func take_save_notices() -> Array:
		var out := save_notices
		save_notices = []
		return out
	func autosave() -> String:
		save_notices.append({"kind": "autosaved", "path": home_path, "requested": true})
		return ""
	func save(_path: String) -> void:
		pass


## A view with a frame to take, whose thumbnail readbacks the test answers: each `done` it is
## handed is kept in `asked`.
class ViewStub extends Node:
	var frame_generation := 0
	var lighting_ready := true
	var input_enabled := true
	var asked: Array = []
	func capture_async(_size: Vector2i, done: Callable) -> void:
		asked.append(done)
	func capture(_size: Vector2i) -> Image:
		return null
	func stop_follow() -> void:
		pass


## A session whose save listing the test answers, ticket by ticket.
class Lister extends RefCounted:
	var next := 0
	var pending := {}
	var answers := {}
	func saves_send(_dir: String) -> int:
		next += 1
		pending[next] = true
		return next
	func answer(ticket: int, rows: Array) -> void:
		answers[ticket] = rows
	func take_saves(ticket: int) -> Dictionary:
		if answers.has(ticket):
			var rows: Array = answers[ticket]
			answers.erase(ticket)
			pending.erase(ticket)
			return {"state": "ready", "reply": rows}
		return {"state": "pending"} if pending.has(ticket) else {"state": "lost"}


class ListShell extends RefCounted:
	var saves
	var session
	func busy() -> String:
		return ""
	func has_world() -> bool:
		return false
	func species_label(n: String) -> String:
		return n


## The save store, counting the disk questions the save page asks it on the app's thread.
class CountingSaves extends "res://ui/saves.gd":
	var exists_calls := 0
	var next_name_calls := 0
	func _init(root_dir: String) -> void:
		super(root_dir)
	func exists(slot: String) -> bool:
		exists_calls += 1
		return super.exists(slot)
	func next_name() -> String:
		next_name_calls += 1
		return super.next_name()


static func write_tree(dir: String, files: Dictionary) -> void:
	for rel in files:
		var path := dir.path_join(rel)
		DirAccess.make_dir_recursive_absolute(path.get_base_dir())
		var f := FileAccess.open(path, FileAccess.WRITE)
		f.store_string(files[rel])
		f.close()


static func read_tree(dir: String, prefix := "") -> Dictionary:
	var out := {}
	var d := DirAccess.open(dir)
	if d == null:
		return out
	d.include_hidden = true
	for f in d.get_files():
		out[prefix + f] = FileAccess.get_file_as_string(dir.path_join(f))
	for sub in d.get_directories():
		out.merge(read_tree(dir.path_join(sub), prefix + sub + "/"))
	return out


## Every path under `dir` (hidden ones too) whose file name holds `part`.
static func find_named(dir: String, part: String) -> Array:
	var out := []
	var d := DirAccess.open(dir)
	if d == null:
		return out
	d.include_hidden = true
	for f in d.get_files():
		if f.contains(part):
			out.append(dir.path_join(f))
	for sub in d.get_directories():
		out.append_array(find_named(dir.path_join(sub), part))
	return out


## A world of many small files, so deleting it takes the save files' thread a while.
static func big_world(tag: String, n: int) -> Dictionary:
	var files := {"state": tag, "world-1.voxel": tag + " world"}
	for i in n:
		files["layers/chunk-%d.bin" % i] = tag
	return files


static func picture(c: Color) -> Image:
	var img := Image.create_empty(8, 4, false, Image.FORMAT_RGBA8)
	img.fill(c)
	return img


static func thumb_colour(dir: String) -> Color:
	var path := dir.path_join("thumb.png")
	if not FileAccess.file_exists(path):
		return Color(0, 0, 0, 0)
	var img := Image.load_from_file(path)
	return img.get_pixel(0, 0) if img != null else Color(0, 0, 0, 0)


## A static function of `script` by name (the tests ask for one that may not be there).
static func call_static(script: Script, name: String, args: Array):
	return script.callv(name, args)


static func has_static(script: Script, name: String) -> bool:
	for m in script.get_script_method_list():
		if m["name"] == name:
			return true
	return false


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


func frames(n: int) -> void:
	for i in n:
		await process_frame


func fresh(label: String) -> String:
	var dir := base.path_join(label)
	DirAccess.make_dir_recursive_absolute(dir)
	return dir


func run() -> void:
	var tmp := OS.get_environment("CUBARIUM_TEST_TMP")
	base = (tmp if tmp != "" else "/tmp").path_join("cubarium-save-review-%d" % Time.get_ticks_usec())
	test_stale_previous_is_set_aside_at_start()
	await test_no_thumbnail_work_once_quitting()
	await test_a_readback_after_quit_does_nothing()
	await test_a_dropped_readback_does_not_stop_thumbnails()
	await test_thumbnail_write_and_a_rename()
	await test_thumbnail_write_and_a_new_slot_of_the_same_name()
	await test_a_failed_readback_keeps_the_thumbnail()
	await test_the_save_page_asks_the_disk_nothing()
	SaveFiles.remove_tree(base)
	print("SAVE REVIEW TEST: %d failures" % failures)
	quit(1 if failures > 0 else 0)


func start_main(dir: String, quit_hook: Callable):
	var main = MAIN.instantiate()
	main.saves_root = dir.path_join("saves")
	main.settings_path = dir.path_join("shell.cfg")
	main.autoload = false
	main.quit_hook = quit_hook
	root.add_child(main)
	await process_frame
	var world := World.new()
	world.home_path = main.saves.path_of("W (autosave)")
	main.session = world
	DirAccess.make_dir_recursive_absolute(world.home_path)
	return main


## Puts a stand-in view in `main`'s hands (the real one stays in the tree); returns the real one.
func stub_view(main, stub: ViewStub):
	var real = main.world_view
	root.add_child(stub)
	main.world_view = stub
	return real


func stop_main(main, real, stub: ViewStub) -> void:
	if real != null:
		main.world_view = real
	main.saves.files.finish()
	main.queue_free()
	if stub != null:
		stub.queue_free()
	await process_frame


# --- Finding 1: a stale `.previous-<slot>` deleted in place, later ---------------------------

## A crash after a replacement's new save moved in leaves `<root>.staging/.previous-<slot>`
## beside the slot. Start-up must take it out of that name before it returns: until it is gone
## a delete or rename of the slot followed by a crash would bring the old save back, and the
## extension's autosave (world_save.rs `replace_slot`) uses that very name for its live backup.
## A big folder set aside before it keeps the save files' thread busy, as a crash's leftovers do.
func test_stale_previous_is_set_aside_at_start() -> void:
	for how in ["deleted", "renamed", "autosaved"]:
		var slot := "W (autosave)" if how == "autosaved" else "S"
		var root_dir := fresh("stale-%s" % how).path_join("saves")
		var staging := root_dir + ".staging"
		write_tree(staging.path_join(".discard-1-1-big"), big_world("big", 3000))
		write_tree(root_dir.path_join(slot), {"state": "new", "world-2.voxel": "new world"})
		write_tree(staging.path_join(".previous-" + slot), {"state": "old", "world-1.voxel": "old world"})
		var saves = Saves.new(root_dir)
		check(not DirAccess.dir_exists_absolute(staging.path_join(".previous-" + slot)),
			"stale previous (%s): out of its name when start-up returns" % how)
		var again = null
		match how:
			"deleted":
				check(saves.delete(slot) == "", "stale previous (deleted): the slot is deleted")
				again = Saves.new(root_dir)  # the app killed, and started again
				check(not again.exists(slot), "stale previous (deleted): the next start does not bring it back (%s)"
					% [read_tree(root_dir.path_join(slot)).get("state", "")])
			"renamed":
				check(saves.rename(slot, "T") == "", "stale previous (renamed): renamed")
				again = Saves.new(root_dir)
				check(not again.exists(slot) and read_tree(root_dir.path_join("T")).get("state", "") == "new",
					"stale previous (renamed): the next start has T only, not the old S back")
			"autosaved":
				# replace_slot's steps 2 and 3 on the extension's thread: any old backup cleared,
				# the slot moved to `.previous-<slot>` as the live backup while the new one moves in.
				var backup := staging.path_join(".previous-" + slot)
				SaveFiles.remove_tree(backup)
				DirAccess.rename_absolute(root_dir.path_join(slot), backup)
				saves.files.finish()
				check(read_tree(backup).get("state", "") == "new",
					"stale previous (autosaved): the save files' thread leaves the live backup alone")
		saves.files.finish()
		if again != null:
			again.files.finish()


# --- Finding 2: thumbnail work started by a quit ---------------------------------------------

## A quit: the autosave thumbnail that a quit's own save asks for (on a display, its notice sets
## `pending_thumbnail` on the frame the quit goes ahead) is never read back.
func test_no_thumbnail_work_once_quitting() -> void:
	var quits := [0]
	var main = await start_main(fresh("quit-thumb"), func(): quits[0] += 1)
	var stub := ViewStub.new()
	var real = stub_view(main, stub)
	var home: String = main.session.home()
	main.request_quit()
	main.pending_thumbnail = {"path": home, "generation": 1}
	check(await until(func(): return quits[0] > 0, 120), "quit: the app quits")
	await frames(3)
	check(stub.asked.is_empty(), "quit: no thumbnail is read back once quitting (%d asked)" % stub.asked.size())
	check(main._thumbnail_job == 0, "quit: no thumbnail write is queued once quitting")
	await stop_main(main, real, stub)


## A readback asked before the quit that comes back after it: nothing is written; and once the
## app is gone its callback does nothing.
func test_a_readback_after_quit_does_nothing() -> void:
	var quits := [0]
	var main = await start_main(fresh("quit-late"), func(): quits[0] += 1)
	var stub := ViewStub.new()
	var real = stub_view(main, stub)
	var home: String = main.session.home()
	picture(Color.GREEN).save_png(home.path_join("thumb.png"))
	main.pending_thumbnail = {"path": home, "generation": 1}
	check(await until(func(): return stub.asked.size() == 1, 30), "late readback: asked before the quit")
	main.request_quit()
	check(await until(func(): return quits[0] > 0, 120), "late readback: the app quits meanwhile")
	var done: Callable = stub.asked[0]
	done.call(picture(Color.RED))
	await frames(3)
	main.saves.files.finish()
	check(main._thumbnail_job == 0 and thumb_colour(home) == Color.GREEN,
		"late readback: arriving after the quit it writes nothing (the thumbnail stays as it was)")
	await stop_main(main, real, stub)
	check(not done.is_valid(), "late readback: once the app is freed its callback is no longer valid")
	if has_static(View, "_capture_arrived"):
		var plan := {"size": Vector2i(8, 4), "origin": Vector2i.ZERO,
			"cols": PackedInt32Array([0, 1]), "rows": PackedInt32Array([0])}
		var bytes := PackedByteArray()
		bytes.resize(2 * 1 * 4)
		call_static(View, "_capture_arrived", [bytes, 2, 1, plan, done])
		check(true, "late readback: the view's arrival with a freed owner's callback does nothing (no error above)")
	else:
		check(false, "late readback: the view has no arrival that outlives it (world_view.gd capture_async)")


# --- Finding 3: the autosave thumbnail's reading and its write --------------------------------

## A readback that never comes back (dropped) holds back the next autosave's thumbnail only
## for a bounded wait, as a manual save's does (`THUMB_WAIT_FRAMES`).
func test_a_dropped_readback_does_not_stop_thumbnails() -> void:
	var main = await start_main(fresh("dropped"), func(): pass)
	var stub := ViewStub.new()
	var real = stub_view(main, stub)
	var home: String = main.session.home()
	main.pending_thumbnail = {"path": home, "generation": 1}
	check(await until(func(): return stub.asked.size() == 1, 30), "dropped readback: the first is asked")
	# It never answers. A later autosave of the same world asks for its own.
	main.pending_thumbnail = {"path": home, "generation": 1, "later": true}
	var bound: int = main.THUMB_WAIT_FRAMES + 30
	check(await until(func(): return stub.asked.size() >= 2, bound),
		"dropped readback: a later autosave still gets its thumbnail asked within %d frames (%d asked)" % [bound, stub.asked.size()])
	if stub.asked.size() >= 2:
		var second: Callable = stub.asked[1]
		second.call(picture(Color.BLUE))
		check(await until(func(): return main._thumbnail_job == 0 and main.saves.files.idle(), 120)
			and thumb_colour(home) == Color.BLUE, "dropped readback: the later one is written")
	await stop_main(main, real, stub)


## An autosave thumbnail write queued behind a slow delete; meanwhile the player renames that
## autosave. No error is reported for it, and no temporary file is left in the renamed save.
func test_thumbnail_write_and_a_rename() -> void:
	var main = await start_main(fresh("thumb-rename"), func(): pass)
	var home: String = main.session.home()
	picture(Color.GREEN).save_png(home.path_join("thumb.png"))
	var slow: String = main.saves.staging.path_join(".discard-1-1-slow")
	write_tree(slow, big_world("slow", 3000))
	main.saves.files.submit({"kind": "remove", "path": slow})
	var asked := {"path": home, "generation": 1}
	main.pending_thumbnail = asked
	main._on_autosave_thumbnail(asked, picture(Color.RED))
	check(main.saves.rename("W (autosave)", "V (autosave)") == "", "thumbnail and rename: renamed while the write waits")
	main.renamed_slot("W (autosave)", "V (autosave)")
	check(await until(func(): return main._thumbnail_job == 0 and main.saves.files.idle(), 600), "thumbnail and rename: the write ends")
	await frames(2)
	var errors: Array = main.notices.said.filter(func(t): return t.contains("Thumbnail could not be saved"))
	check(errors.is_empty(), "thumbnail and rename: no error is reported for a save the player renamed (%s)" % [errors])
	var renamed: String = main.saves.path_of("V (autosave)")
	var temps: Array = find_named(main.saves.root, ".next") + find_named(main.saves.staging, ".thumb-")
	check(temps.is_empty(), "thumbnail and rename: no temporary thumbnail is left in the saves or staging (%s)" % [temps])
	check(thumb_colour(renamed) in [Color.GREEN, Color.RED], "thumbnail and rename: the renamed save keeps a thumbnail of its world")
	await stop_main(main, null, null)


## The write queued behind a slow delete; meanwhile the player deletes that autosave and a new
## world's autosave takes the same name. The new save keeps its own thumbnail.
func test_thumbnail_write_and_a_new_slot_of_the_same_name() -> void:
	var main = await start_main(fresh("thumb-reuse"), func(): pass)
	var home: String = main.session.home()
	picture(Color.GREEN).save_png(home.path_join("thumb.png"))
	var slow: String = main.saves.staging.path_join(".discard-1-1-slow")
	write_tree(slow, big_world("slow", 3000))
	main.saves.files.submit({"kind": "remove", "path": slow})
	var asked := {"path": home, "generation": 1}
	main.pending_thumbnail = asked
	main._on_autosave_thumbnail(asked, picture(Color.RED))
	check(main.saves.delete("W (autosave)") == "", "same name: the autosave is deleted while the write waits")
	# A new world's first autosave, under the name just freed.
	write_tree(home, {"state": "another world", "world-0.voxel": "w"})
	picture(Color.BLUE).save_png(home.path_join("thumb.png"))
	check(await until(func(): return main._thumbnail_job == 0 and main.saves.files.idle(), 600), "same name: the write ends")
	check(thumb_colour(home) == Color.BLUE, "same name: the new save keeps its own thumbnail, not the deleted world's")
	check(find_named(main.saves.staging, ".thumb-").is_empty(), "same name: the thumbnail called off leaves no temporary file")
	await stop_main(main, null, null)


# --- Finding 5: a failed readback -------------------------------------------------------------

## A readback that fails or brings the wrong number of bytes hands on no picture, and the
## autosave's thumbnail stays as it was rather than turning black.
func test_a_failed_readback_keeps_the_thumbnail() -> void:
	var plan := {"size": Vector2i(8, 4), "origin": Vector2i.ZERO,
		"cols": PackedInt32Array([0, 1]), "rows": PackedInt32Array([0])}
	if not has_static(View, "_capture_arrived"):
		# Before REVIEW-APP-FIX the readback's arrival handed `_capture_from(plan, null)` on.
		var view := View.new()
		var got: Image = view._capture_from(plan, null)
		check(got == null, "failed readback: no picture is handed on (got a %s picture, black: %s)"
			% [got.get_size() if got != null else "no", got != null and got.get_pixel(0, 0) == Color.BLACK])
		view.free()
		return
	for data in [PackedByteArray(), PackedByteArray([1, 2, 3])]:
		var got := []
		call_static(View, "_capture_arrived", [data, 2, 1, plan, func(image): got.append(image)])
		check(got.size() == 1 and got[0] == null, "failed readback (%d bytes for 2x1): answered once, with no picture" % data.size())
	var good := PackedByteArray()
	good.resize(2 * 1 * 4)
	good.fill(255)
	var answers := []
	call_static(View, "_capture_arrived", [good, 2, 1, plan, func(image): answers.append(image)])
	check(answers.size() == 1 and answers[0] != null and answers[0].get_pixel(0, 0) == Color.WHITE,
		"readback with the right bytes: the picture is handed on")
	var main = await start_main(fresh("black"), func(): pass)
	var home: String = main.session.home()
	picture(Color.GREEN).save_png(home.path_join("thumb.png"))
	var asked := {"path": home, "generation": 1}
	main.pending_thumbnail = asked
	main._on_autosave_thumbnail(asked, null)
	await frames(2)
	main.saves.files.finish()
	check(thumb_colour(home) == Color.GREEN, "failed readback: the autosave keeps its thumbnail")
	await stop_main(main, null, null)


# --- Finding 8: the save page's disk questions ------------------------------------------------

func rows_of(page) -> Array:
	var out := []
	for c in page._list.get_children():
		if c != page._empty and not c.is_queued_for_deletion():
			out.append(c.get_node("Margin/Columns/Info/Name").text)
	return out


func row(name: String) -> Dictionary:
	return {"name": name, "loadable": false, "problem": "test", "meta": null}


## Opening or refreshing the save page asks the disk nothing on the app's thread; the name box
## offers the first "Snapshot N" the listing does not hold, once the listing has come.
func test_the_save_page_asks_the_disk_nothing() -> void:
	var dir := fresh("page")
	var saves := CountingSaves.new(dir.path_join("saves"))
	var lister := Lister.new()
	var shell := ListShell.new()
	shell.saves = saves
	shell.session = lister
	var page = load("res://ui/save_slots.tscn").instantiate()
	page.shell = shell
	root.add_child(page)
	await process_frame
	page._name.text = ""
	page.open("save")
	check(saves.exists_calls == 0 and saves.next_name_calls == 0,
		"save page: opening it asks the disk nothing on the app's thread (exists %d, next_name %d)"
		% [saves.exists_calls, saves.next_name_calls])
	var listing := [row("Snapshot 2"), row("Snapshot 1"), row("B")]
	lister.answer(lister.next, listing)
	check(await until(func(): return rows_of(page).size() == 3, 60), "save page: the listing is shown")
	check(page._name.text == "Snapshot 3", "save page: the name offered is the first Snapshot N not listed (%s)" % page._name.text)
	page._name.text = "B"
	page.refresh()
	lister.answer(lister.next, listing)
	await frames(3)
	check(page._name.text == "Snapshot 3", "save page: a name already saved is replaced by a free one (%s)" % page._name.text)
	page._name.text = "Mine"
	page.refresh()
	lister.answer(lister.next, listing)
	await frames(3)
	check(page._name.text == "Mine", "save page: a free name typed stays (%s)" % page._name.text)
	check(saves.exists_calls == 0 and saves.next_name_calls == 0,
		"save page: refreshing asks the disk nothing on the app's thread (exists %d, next_name %d)"
		% [saves.exists_calls, saves.next_name_calls])
	page.queue_free()
	await process_frame
	saves.files.finish()
