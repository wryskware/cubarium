extends SceneTree
## REVIEW-APP-TESTS: independent tests of REVIEW-APP-FIX (the save-safety fixes), written by a
## separate pass that did not write the change.
##   godot --headless --path game --script res://tests/save_review_independent_test.gd
## Temporary folders go under $CUBARIUM_TEST_TMP (default /tmp), one per run, removed at the end.
##
## Every expectation comes from the app's laws, not from what the code prints: a save is never
## lost or half-written whatever point a crash hits; a deleted save never comes back; a renamed
## save is found under its new name only; a callback arriving after its owner went, or after a
## quit began, does nothing; a failed capture never replaces a good thumbnail; a thumbnail lands
## only in the save it was taken for. And from the documented replacement steps (saves.gd
## `recover`, world_save.rs `replace_slot`), and the old `next_name` (main 1d14b0956): the
## first "Snapshot N" not taken by a save.
##
## A thumbnail write is held "at its rename" through the one seam that exists: its job's Guard
## (save_files.gd), whose mutex the write takes before it renames. The test takes that mutex
## first (Godot's Mutex is reentrant, so the app's own call-off on this thread still goes
## through) and lets go once the folder has been changed. A write is held "before it starts" by
## leaving it in the queue behind a first job: nothing calls `take` here but the test.

const MAIN := preload("res://main.tscn")
const Saves := preload("res://ui/saves.gd")
const SaveFiles := preload("res://ui/save_files.gd")
const View := preload("res://world/world_view.gd")

var failures := 0
var base := ""


## The running world: answers the quit's autosave at once, and a manual save by writing it.
class World extends RefCounted:
	var live := true
	var home_path := ""
	var generation := 1
	var notices: Array = []
	var save_notices: Array = []
	var saved_files := {"state": "saved", "world-3.voxel": "the world", "layers/a.bin": "layer a"}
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
	func save(path: String) -> void:
		for rel in saved_files:
			var p := path.path_join(rel)
			DirAccess.make_dir_recursive_absolute(p.get_base_dir())
			var f := FileAccess.open(p, FileAccess.WRITE)
			f.store_string(saved_files[rel])
			f.close()
		notices.append({"kind": "saved", "path": path})


## A view whose thumbnail readbacks the test answers: each `done` it is handed is kept.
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
	var answers := {}
	func saves_send(_dir: String) -> int:
		next += 1
		return next
	func take_saves(ticket: int) -> Dictionary:
		if answers.has(ticket):
			var rows: Array = answers[ticket]
			answers.erase(ticket)
			return {"state": "ready", "reply": rows}
		return {"state": "pending"}


class Asker extends RefCounted:
	var asked: Array = []
	func ask(message: String, _ok: String, _on_ok: Callable, _field := false, _text := "") -> void:
		asked.append(message)


class PageShell extends RefCounted:
	var saves
	var session
	var dialog := Asker.new()
	var saved: Array = []
	func busy() -> String:
		return ""
	func has_world() -> bool:
		return true
	func species_label(n: String) -> String:
		return n
	func save_slot(name: String) -> String:
		saved.append(name)
		return ""


# --- plumbing ---------------------------------------------------------------------------------

static func write_tree(dir: String, files: Dictionary) -> void:
	for rel in files:
		var path := dir.path_join(rel)
		DirAccess.make_dir_recursive_absolute(path.get_base_dir())
		var f := FileAccess.open(path, FileAccess.WRITE)
		f.store_string(files[rel])
		f.close()


## Every file under `dir` (hidden ones too) as relative path -> text.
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


## The names of the folders and files directly in `dir`, hidden ones too, sorted.
static func entries(dir: String) -> Array:
	var d := DirAccess.open(dir)
	if d == null:
		return []
	d.include_hidden = true
	var out: Array = Array(d.get_directories()) + Array(d.get_files())
	out.sort()
	return out


## Every file or folder under `dir` whose name holds `part`.
static func named_under(dir: String, part: String) -> Array:
	var out := []
	var d := DirAccess.open(dir)
	if d == null:
		return out
	d.include_hidden = true
	for f in d.get_files():
		if f.contains(part):
			out.append(dir.path_join(f))
	for sub in d.get_directories():
		if sub.contains(part):
			out.append(dir.path_join(sub))
		out.append_array(named_under(dir.path_join(sub), part))
	return out


static func picture(c: Color, w := 8, h := 4) -> Image:
	var img := Image.create_empty(w, h, false, Image.FORMAT_RGBA8)
	img.fill(c)
	return img


static func bytes_of(path: String) -> PackedByteArray:
	return FileAccess.get_file_as_bytes(path) if FileAccess.file_exists(path) else PackedByteArray()


static func colour_of(path: String) -> Color:
	if not FileAccess.file_exists(path):
		return Color(0, 0, 0, 0)
	var img := Image.load_from_file(path)
	return img.get_pixel(0, 0) if img != null else Color(0, 0, 0, 0)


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
	base = (tmp if tmp != "" else "/tmp").path_join("cubarium-save-indep-%d" % Time.get_ticks_usec())
	var only := OS.get_environment("CUBARIUM_TEST_ONLY")
	if only == "" or only == "files":
		test_start_up_after_a_kill_at_each_step()
		test_a_stale_previous_beside_a_half_written_slot()
		for op in ["deleted", "renamed", "renamed and the name reused", "deleted and recreated", "renamed away and back"]:
			for when in ["before", "during"]:
				await test_a_thumbnail_write_and_a_moved_slot(op, when)
		await test_two_writes_for_one_slot()
		for step in ["before", "between", "after"]:
			await test_a_thumbnail_write_and_the_extensions_replacement(step)
	if only == "" or only == "app":
		await test_readback_sizes_through_the_app()
		await test_a_given_up_readback_coming_back_late_writes_nothing()
		await test_the_close_request_with_a_readback_in_flight()
		await test_quit_during_a_commit()
		test_a_capture_with_no_frame_hands_on_no_picture()
	if only == "" or only == "page":
		await test_the_offered_name()
	SaveFiles.remove_tree(base)
	print("SAVE REVIEW INDEPENDENT TEST: %d failures" % failures)
	quit(1 if failures > 0 else 0)


# --- start-up after a kill ----------------------------------------------------------------------

## What a kill at each step leaves on disk, all at once, and start-up run on it (twice, as a
## second kill and start): every whole save stays as it was, a deleted one does not come back,
## a slot caught between its two renames gets its previous save back, and the leftovers (a
## thumbnail half written in staging, folders set aside for deleting, a stale previous) go.
## (There is no separate save index: the listing reads the slot folders, so "an index older than
## the folders" has nothing to go stale.)
func test_start_up_after_a_kill_at_each_step() -> void:
	var root_dir := fresh("kill").path_join("saves")
	var staging := root_dir + ".staging"
	var s_new := {"state": "S new", "world-2.voxel": "S new world", "thumb.png": "S new thumb"}
	var u_old := {"state": "U old", "world-1.voxel": "U old world", "thumb.png": "U old thumb"}
	var k := {"state": "K", "world-1.voxel": "K world"}
	# S: a replacement's new save moved in, the old one not yet deleted (a stale previous).
	write_tree(root_dir.path_join("S"), s_new)
	write_tree(staging.path_join(".previous-S"), {"state": "S old", "world-1.voxel": "S old world"})
	# U: moved aside, its new save (here's commit) still in staging: killed between the renames.
	write_tree(staging.path_join(".previous-U"), u_old)
	write_tree(staging.path_join("U"), {"state": "U new", "world-2.voxel": "U new world"})
	# D: deleted (renamed aside), killed half way through deleting it.
	write_tree(staging.path_join(".discard-5-9-D"), {"layers/b.bin": "D layer"})
	# K: its stale previous already set aside by an earlier start, killed before it was deleted.
	write_tree(root_dir.path_join("K"), k)
	write_tree(staging.path_join(".discard-6-1-.previous-K"), {"state": "K old", "world-0.voxel": "K old world"})
	# A thumbnail written in staging, killed before its rename into a save.
	write_tree(staging, {".thumb-77-1.png": "half a picture"})

	var saves = Saves.new(root_dir)
	check(entries(root_dir) == ["K", "S", "U"], "kill: start-up leaves exactly the slots K, S, U (%s)" % [entries(root_dir)])
	check(read_tree(root_dir.path_join("S")) == s_new, "kill: S keeps the new save that had moved in, not the stale previous")
	check(read_tree(root_dir.path_join("U")) == u_old, "kill: U, caught between its renames, has its previous save back whole")
	check(read_tree(root_dir.path_join("K")) == k, "kill: K stays as it was")
	check(not DirAccess.dir_exists_absolute(staging.path_join(".previous-S")),
		"kill: S's stale previous is out of its name before start-up returns")
	saves.files.finish()
	check(named_under(staging, ".thumb-").is_empty() and named_under(staging, ".discard-").is_empty()
		and named_under(staging, ".previous-").is_empty(),
		"kill: after the save files' thread, no half thumbnail, folder set aside or previous is left (%s)" % [entries(staging)])
	var again = Saves.new(root_dir)
	again.files.finish()
	check(entries(root_dir) == ["K", "S", "U"] and read_tree(root_dir.path_join("S")) == s_new
		and read_tree(root_dir.path_join("U")) == u_old and read_tree(root_dir.path_join("K")) == k,
		"kill: a second start changes nothing and brings nothing back (%s)" % [entries(root_dir)])


## A slot that is present but lacks its world file, beside a whole previous. A kill cannot make
## this (a slot arrives by one rename of a finished folder, here and in world_save.rs), so the
## laws do not say which copy start-up keeps; this records what it does for the report.
func test_a_stale_previous_beside_a_half_written_slot() -> void:
	var root_dir := fresh("half").path_join("saves")
	var staging := root_dir + ".staging"
	write_tree(root_dir.path_join("H"), {"state": "H new"})
	write_tree(staging.path_join(".previous-H"), {"state": "H old", "world-1.voxel": "H old world"})
	var saves = Saves.new(root_dir)
	saves.files.finish()
	print("INFO half-written slot beside a whole previous: slot now %s; whole previous kept: %s" % [
		read_tree(root_dir.path_join("H")),
		not named_under(staging, "previous-H").is_empty()])


# --- thumbnail writes and a slot moved under them -------------------------------------------

## A Saves with the slot S (a green thumbnail) and its files thread given a first job, so that a
## thumbnail write submitted next waits in the queue until the test calls `take`.
func saves_with_slot(label: String):
	var root_dir := fresh(label).path_join("saves")
	var saves = Saves.new(root_dir)
	write_tree(saves.path_of("S"), {"state": "S", "world-1.voxel": "S world"})
	picture(Color.GREEN).save_png(saves.path_of("S").path_join("thumb.png"))
	saves.files.submit({"kind": "remove", "path": root_dir.path_join("not-there")})
	return saves


## Runs the save files' thread to the end; the results of its jobs by id.
func drain(saves) -> Dictionary:
	var results := []
	await until(func():
		results.append_array(saves.files.take())
		return saves.files.idle(), 600)
	results.append_array(saves.files.finish())
	var by_id := {}
	for r in results:
		by_id[r["id"]] = r
	return by_id


## Hold `job` (a submitted thumbnail write) at its rename: the Guard's mutex is taken here, and
## the write is started and has its picture in staging.
func hold_at_rename(saves, job: Dictionary) -> bool:
	job["guard"].lock.lock()
	return await until(func():
		saves.files.take()
		return FileAccess.file_exists(job["temp"]), 600)


## A red thumbnail write for S, queued (`before`) or held at its rename (`during`), while S is
## deleted, renamed, renamed and its name taken by a new save, deleted and made again, or
## renamed away and back. The picture lands in no save but S's own (wherever S now is), the
## write reports no error, and no temporary picture is left.
func test_a_thumbnail_write_and_a_moved_slot(op: String, when: String) -> void:
	var label := "%s, %s the write" % [op, when]
	var saves = saves_with_slot("guard-%s-%s" % [op.replace(" ", "-"), when])
	var green := bytes_of(saves.path_of("S").path_join("thumb.png"))
	var red := picture(Color.RED).save_png_to_buffer()
	var job: Dictionary = saves.thumb_job(saves.path_of("S"), picture(Color.RED))
	var id: int = saves.files.submit(job)
	if when == "during":
		check(await hold_at_rename(saves, job), "%s: the write is held at its rename" % label)
	var blue_bytes := PackedByteArray()
	match op:
		"deleted":
			check(saves.delete("S") == "", "%s: deleted" % label)
		"renamed":
			check(saves.rename("S", "T") == "", "%s: renamed" % label)
		"renamed and the name reused":
			check(saves.rename("S", "T") == "", "%s: renamed" % label)
			write_tree(saves.path_of("S"), {"state": "another", "world-1.voxel": "another world"})
			picture(Color.BLUE).save_png(saves.path_of("S").path_join("thumb.png"))
			blue_bytes = bytes_of(saves.path_of("S").path_join("thumb.png"))
		"deleted and recreated":
			check(saves.delete("S") == "", "%s: deleted" % label)
			write_tree(saves.path_of("S"), {"state": "another", "world-1.voxel": "another world"})
			picture(Color.BLUE).save_png(saves.path_of("S").path_join("thumb.png"))
			blue_bytes = bytes_of(saves.path_of("S").path_join("thumb.png"))
		"renamed away and back":
			check(saves.rename("S", "T") == "" and saves.rename("T", "S") == "", "%s: renamed and back" % label)
	if when == "during":
		job["guard"].lock.unlock()
	var results := await drain(saves)
	check(results.has(id) and results[id]["error"] == OK,
		"%s: the write reports no error, so no notice is shown (%s)" % [label, results.get(id, {}).get("error", "no result")])
	match op:
		"deleted":
			check(not saves.exists("S") and entries(saves.root).is_empty(),
				"%s: nothing comes back (%s)" % [label, entries(saves.root)])
		"renamed":
			check(not saves.exists("S") and bytes_of(saves.path_of("T").path_join("thumb.png")) in [green, red],
				"%s: found as T only, with its own thumbnail (%s)" % [label, entries(saves.root)])
		"renamed and the name reused", "deleted and recreated":
			check(bytes_of(saves.path_of("S").path_join("thumb.png")) == blue_bytes,
				"%s: the new save of that name keeps its own thumbnail" % label)
			if op == "renamed and the name reused":
				check(bytes_of(saves.path_of("T").path_join("thumb.png")) in [green, red],
					"%s: the renamed save keeps a thumbnail of its own" % label)
		"renamed away and back":
			check(entries(saves.root) == ["S"] and bytes_of(saves.path_of("S").path_join("thumb.png")) in [green, red],
				"%s: S only, with its own thumbnail (%s)" % [label, entries(saves.root)])
	check(named_under(saves.staging, ".thumb-").is_empty() and named_under(saves.root, ".next").is_empty(),
		"%s: no temporary picture is left" % label)


## Two writes for one slot in a row: the later picture is the one kept.
func test_two_writes_for_one_slot() -> void:
	var saves = saves_with_slot("two-writes")
	saves.files.submit(saves.thumb_job(saves.path_of("S"), picture(Color.RED)))
	saves.files.submit(saves.thumb_job(saves.path_of("S"), picture(Color.BLUE)))
	await drain(saves)
	check(bytes_of(saves.path_of("S").path_join("thumb.png")) == picture(Color.BLUE).save_png_to_buffer(),
		"two writes in a row: the later picture wins")
	check(named_under(saves.staging, ".thumb-").is_empty(), "two writes in a row: no temporary picture is left")


## The extension's autosave replacing the same slot (world_save.rs `replace_slot`: clear the old
## backup, rename the slot to `.previous-<slot>`, rename the new save in, delete the backup;
## Rust shares no lock with the write). Its steps are taken here, on this thread, with the write
## held at its rename: all of them before the write goes on (`after`), only the first rename and
## then a kill (`between`), or none until the write is done (`before`). The slot is whole after
## each (the new save, or after the kill the previous one back), the write reports no error and
## leaves no temporary picture. Where the picture lands is printed for the report.
func test_a_thumbnail_write_and_the_extensions_replacement(step: String) -> void:
	var label := "extension's replacement %s the write" % step
	var root_dir := fresh("rust-%s" % step).path_join("saves")
	var saves = Saves.new(root_dir)
	var slot := "W (autosave)"
	var old_files := {"state": "W old", "world-1.voxel": "W old world"}
	var new_files := {"state": "W new", "world-2.voxel": "W new world", "layers/c.bin": "W new layer"}
	write_tree(saves.path_of(slot), old_files)
	var incoming: String = saves.staging.path_join("rust-incoming")
	write_tree(incoming, new_files)
	var backup: String = saves.staging.path_join(".previous-" + slot)
	saves.files.submit({"kind": "remove", "path": root_dir.path_join("not-there")})
	var job: Dictionary = saves.thumb_job(saves.path_of(slot), picture(Color.RED))
	var id: int = saves.files.submit(job)
	check(await hold_at_rename(saves, job), "%s: the write is held at its rename" % label)
	var results := {}
	match step:
		"before":
			job["guard"].lock.unlock()
			results = await drain(saves)
			_rust_replace(saves.path_of(slot), incoming, backup, true)
		"between":
			SaveFiles.remove_tree(backup)
			DirAccess.rename_absolute(saves.path_of(slot), backup)
			job["guard"].lock.unlock()
			results = await drain(saves)
		"after":
			_rust_replace(saves.path_of(slot), incoming, backup, true)
			job["guard"].lock.unlock()
			results = await drain(saves)
	check(results.has(id) and results[id]["error"] == OK, "%s: the write reports no error" % label)
	var slot_files := read_tree(saves.path_of(slot))
	var landed: bool = slot_files.erase("thumb.png")
	if step == "between":
		# The kill: the next start puts the previous save back.
		var again = Saves.new(root_dir)
		again.files.finish()
		slot_files = read_tree(saves.path_of(slot))
		landed = slot_files.erase("thumb.png")
		check(slot_files == old_files, "%s: after the kill the previous save is back whole (%s)" % [label, slot_files.keys()])
	else:
		check(slot_files == new_files, "%s: the slot holds the new save whole (%s)" % [label, slot_files.keys()])
	check(named_under(saves.staging, ".thumb-").is_empty() and not DirAccess.dir_exists_absolute(backup),
		"%s: no temporary picture or backup is left" % label)
	print("INFO %s: the picture %s" % [label, "landed in the slot" if landed else "was dropped"])


## world_save.rs `replace_slot`'s file steps, in order.
static func _rust_replace(slot: String, incoming: String, backup: String, had_slot: bool) -> void:
	SaveFiles.remove_tree(backup)
	if had_slot:
		DirAccess.rename_absolute(slot, backup)
	DirAccess.rename_absolute(incoming, slot)
	SaveFiles.remove_tree(backup)


# --- the app: readbacks and quits ------------------------------------------------------------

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


## A frame of w x h pixels read back as `n` bytes (w * h * 4 is whole), all white.
## The view's real readback arrival (world_view.gd `_capture_arrived`, static).
static func arrive(args: Array) -> void:
	(View as Script).callv("_capture_arrived", args)


static func readback(n: int) -> PackedByteArray:
	var data := PackedByteArray()
	data.resize(n)
	data.fill(255)
	return data


## The autosave's readback brings 0 bytes, one byte short, one byte over, then the right size
## (through the view's real arrival, `_capture_arrived`, into the app's real callback): the
## autosave's thumbnail is unchanged, byte for byte, after each of the first three; the last
## writes the frame's picture.
func test_readback_sizes_through_the_app() -> void:
	var main = await start_main(fresh("sizes"), func(): pass)
	var stub := ViewStub.new()
	var real = stub_view(main, stub)
	var home: String = main.session.home()
	var thumb := home.path_join("thumb.png")
	picture(Color.GREEN).save_png(thumb)
	var green := bytes_of(thumb)
	var w := 4
	var h := 2
	var plan := {"size": Vector2i(w, h), "origin": Vector2i.ZERO,
		"cols": PackedInt32Array([0, 1, 2, 3]), "rows": PackedInt32Array([0, 1])}
	var sizes := [0, w * h * 4 - 1, w * h * 4 + 1, w * h * 4]
	for i in sizes.size():
		main.pending_thumbnail = {"path": home, "generation": 1}
		if not await until(func(): return stub.asked.size() == i + 1, 30):
			check(false, "readback sizes: the app asks for readback %d" % (i + 1))
			break
		arrive([readback(sizes[i]), w, h, plan, stub.asked[i]])
		await until(func(): return main._thumbnail_job == 0 and main.saves.files.idle(), 120)
		main.saves.files.finish()
		if i < 3:
			check(bytes_of(thumb) == green, "readback of %d bytes for %dx%d: the thumbnail is unchanged" % [sizes[i], w, h])
		else:
			var got := Image.load_from_file(thumb)
			check(got != null and got.get_size() == Vector2i(w, h) and got.get_pixel(0, 0) == Color.WHITE
				and got.get_pixel(w - 1, h - 1) == Color.WHITE,
				"readback of the right size: the frame's picture is written")
	await stop_main(main, real, stub)


## A readback given up after THUMB_WAIT_FRAMES, which comes back after the next one was asked:
## it writes nothing; the next one's picture is the one written.
func test_a_given_up_readback_coming_back_late_writes_nothing() -> void:
	var main = await start_main(fresh("given-up"), func(): pass)
	var stub := ViewStub.new()
	var real = stub_view(main, stub)
	var home: String = main.session.home()
	var thumb := home.path_join("thumb.png")
	picture(Color.GREEN).save_png(thumb)
	main.pending_thumbnail = {"path": home, "generation": 1}
	check(await until(func(): return stub.asked.size() == 1, 30), "given up: the first readback is asked")
	var bound: int = main.THUMB_WAIT_FRAMES + 30
	check(await until(func(): return stub.asked.size() == 2, bound), "given up: asked again within %d frames" % bound)
	if stub.asked.size() == 2:
		stub.asked[0].call(picture(Color.RED))
		await frames(2)
		main.saves.files.finish()
		check(colour_of(thumb) == Color.GREEN and main._thumbnail_job == 0,
			"given up: arriving late it writes nothing (thumbnail %s)" % colour_of(thumb))
		stub.asked[1].call(picture(Color.BLUE))
		await until(func(): return main._thumbnail_job == 0 and main.saves.files.idle(), 120)
		main.saves.files.finish()
		check(colour_of(thumb) == Color.BLUE, "given up: the readback asked after it is written (%s)" % colour_of(thumb))
	await stop_main(main, real, stub)


## The window's close request with a readback in flight, and an autosave notice after it (on a
## display that sets `pending_thumbnail`): the app quits, no readback is asked once the quit
## began, the one in flight writes nothing when it comes back, and once the app is freed the
## view's arrival for it does nothing.
func test_the_close_request_with_a_readback_in_flight() -> void:
	var quits := [0]
	var main = await start_main(fresh("close"), func(): quits[0] += 1)
	var stub := ViewStub.new()
	var real = stub_view(main, stub)
	var home: String = main.session.home()
	var thumb := home.path_join("thumb.png")
	picture(Color.GREEN).save_png(thumb)
	var green := bytes_of(thumb)
	main.pending_thumbnail = {"path": home, "generation": 1}
	check(await until(func(): return stub.asked.size() == 1, 30), "close request: a readback is in flight")
	main.notification(Node.NOTIFICATION_WM_CLOSE_REQUEST)
	# The quit's own autosave notice, on a display, asks for its thumbnail again (equal to the first).
	main.pending_thumbnail = {"path": home, "generation": 1}
	check(await until(func(): return quits[0] > 0, 120), "close request: the app quits")
	await frames(3)
	check(stub.asked.size() == 1, "close request: no readback is asked once the quit began (%d asked)" % stub.asked.size())
	var done: Callable = stub.asked[0]
	arrive([readback(4 * 2 * 4), 4, 2,
		{"size": Vector2i(4, 2), "origin": Vector2i.ZERO, "cols": PackedInt32Array([0, 1, 2, 3]), "rows": PackedInt32Array([0, 1])}, done])
	await frames(2)
	main.saves.files.finish()
	check(bytes_of(thumb) == green and main._thumbnail_job == 0,
		"close request: the readback in flight writes nothing when it comes back")
	check(quits[0] == 1, "close request: quits once (%d)" % quits[0])
	await stop_main(main, real, stub)
	arrive([readback(4 * 2 * 4), 4, 2,
		{"size": Vector2i(4, 2), "origin": Vector2i.ZERO, "cols": PackedInt32Array([0, 1, 2, 3]), "rows": PackedInt32Array([0, 1])}, done])
	check(bytes_of(thumb) == green, "close request: after the app is freed its readback's arrival changes nothing")


## A manual save whose commit is under way when the player quits: the app quits only after
## the commit, and the slot holds the saved world whole, with nothing left in staging.
func test_quit_during_a_commit() -> void:
	var quits := [0]
	var main = await start_main(fresh("quit-commit"), func(): quits[0] += 1)
	var saved_files: Dictionary = main.session.saved_files
	check(main.save_slot("Snap") == "", "quit during a commit: the save is asked for")
	check(await until(func(): return main.pending_save.get("job", 0) != 0, 30), "quit during a commit: its commit is queued")
	main.request_quit()
	check(await until(func(): return quits[0] > 0, 240), "quit during a commit: the app quits")
	var slot_files := read_tree(main.saves.path_of("Snap"))
	var whole := true
	for rel in saved_files:
		whole = whole and slot_files.get(rel, null) == saved_files[rel]
	check(whole, "quit during a commit: the slot holds the saved world whole (%s)" % [slot_files.keys()])
	main.saves.files.finish()
	check(not DirAccess.dir_exists_absolute(main.saves.staging.path_join("Snap"))
		and named_under(main.saves.staging, ".previous-").is_empty(),
		"quit during a commit: nothing of it is left in staging (%s)" % [entries(main.saves.staging)])
	await stop_main(main, null, null)


## A view with no frame (no texture, nothing read back) asked for a capture without waiting:
## the capture failed, so it hands on no picture (null), which the app skips, rather than a
## black one that would replace a good thumbnail.
func test_a_capture_with_no_frame_hands_on_no_picture() -> void:
	var view = View.new()
	var got := []
	view.capture_async(Vector2i(8, 4), func(image): got.append(image))
	var image = got[0] if got.size() == 1 else "no answer"
	check(got.size() == 1 and got[0] == null,
		"capture with no frame: answered once with no picture (got %s)" % [
			"null" if image == null else ("a %s picture, top-left %s" % [image.get_size(), image.get_pixel(0, 0)]) if image is Image else image])
	view.free()


# --- the save page's offered name ------------------------------------------------------------

func row(name: String) -> Dictionary:
	return {"name": name, "loadable": false, "problem": "test", "meta": null}


func rows_shown(page) -> int:
	var n := 0
	for c in page._list.get_children():
		if c != page._empty and not c.is_queued_for_deletion():
			n += 1
	return n


## Open the page with an empty name box, let the player type `typed` before the listing comes
## (unless ""), answer it with `names`; the name box's text.
func offered(page, shell: PageShell, names: Array, typed := "") -> String:
	page._name.text = ""
	page.open("save")
	if typed != "":
		# Typing: the text changes and the box says so (a set from code does not emit it).
		page._name.text = typed
		page._name.text_changed.emit(typed)
	var rows := []
	for n in names:
		rows.append(row(n))
	shell.session.answers[shell.session.next] = rows
	await until(func(): return page._listing == -2 and rows_shown(page) == rows.size(), 60)
	await frames(1)
	return page._name.text


## The name offered keeps the old `next_name`'s meaning for real saves (the first "Snapshot N"
## no save has; autosaves and names in another case are other saves), comes from the listing,
## and never replaces what the player typed before the listing came. A folder that is not a save
## (so not listed) does not move the number on, and saving to its name asks before replacing it.
func test_the_offered_name() -> void:
	var dir := fresh("page")
	var shell := PageShell.new()
	shell.saves = Saves.new(dir.path_join("saves"))
	shell.session = Lister.new()
	var page = load("res://ui/save_slots.tscn").instantiate()
	page.shell = shell
	root.add_child(page)
	await process_frame
	var cases := [
		[[], "", "Snapshot 1", "no saves"],
		[["Snapshot 1", "Snapshot 3"], "", "Snapshot 2", "Snapshot 1 and 3 saved"],
		[["Snapshot 1 (autosave)", "World 1 (autosave)"], "", "Snapshot 1", "only autosaves"],
		[["snapshot 1"], "", "Snapshot 1", "\"snapshot 1\" saved, in another case"],
		[["Snapshot 1", "B"], "Mine", "Mine", "the player typed a free name before the listing came"],
		[["Snapshot 1", "B"], "B", "B", "the player typed a saved name (to overwrite it) before the listing came"],
	]
	for c in cases:
		var got: String = await offered(page, shell, c[0], c[1])
		check(got == c[2], "offered name, %s: %s (got %s)" % [c[3], c[2], got])
	# A folder in the saves root that is no save: not listed.
	var stray: String = shell.saves.path_of("Snapshot 1")
	write_tree(stray, {"notes.txt": "not a save"})
	var got: String = await offered(page, shell, [])
	check(got == "Snapshot 1", "offered name, a stray folder \"Snapshot 1\" (not listed): Snapshot 1 (got %s)" % got)
	page._on_save_new()
	check(shell.dialog.asked.size() == 1 and String(shell.dialog.asked[0]).contains("Snapshot 1") and shell.saved.is_empty(),
		"offered name, a stray folder: saving to it asks the overwrite question first (asked %s, saved %s)" % [shell.dialog.asked, shell.saved])
	check(read_tree(stray) == {"notes.txt": "not a save"}, "offered name, a stray folder: nothing is overwritten without the answer")
	page.queue_free()
	await process_frame
	shell.saves.files.finish()
