extends SceneTree
## APP-SAVE-STALL, independent pass: moving a save's file work, the save list and the save
## thumbnail off the app's frame must not change what ends on disk, what the list shows or when
## Quit lets the process end. These checks look for the ways that fails: ordering and
## interleaving.
##   godot --headless --path game --script res://tests/save_stall_indep_test.gd
## Temporary folders go under $CUBARIUM_TEST_TMP (default /tmp), one per run, removed at the end.
##
## Expectations come from the requirement (the same saves on disk, the same list, a save whole,
## Quit after the save) and from the slot replacement's documented steps (saves.gd `recover`,
## world_save.rs `replace_slot`): never from what the code prints.
## Headless has no thumbnail path (main.gd skips it under the headless display, and there is no
## RenderingDevice), so a thumbnail "on its way back from the GPU" is made by marking the save
## as waiting and handing the image in as the capture's callback would (`_on_save_thumbnail`).

const MAIN := preload("res://main.tscn")
const Saves := preload("res://ui/saves.gd")
const SaveFiles := preload("res://ui/save_files.gd")
const View := preload("res://world/world_view.gd")

var failures := 0
var base := ""


## The running world: saves write what `write` holds; their notices wait in `held` until
## `release`, so a test decides when "the world has saved" arrives.
class World extends RefCounted:
	var live := true
	var home_path := ""
	var generation := 1
	var notices: Array = []
	var save_notices: Array = []
	var held: Array = []
	var write := {}
	## Set: the next save fails with this text instead.
	var fail_text := ""
	var autosaves := 0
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
	## The quit's own save of the running world into its autosave (answered at once).
	func autosave() -> String:
		autosaves += 1
		save_notices.append({"kind": "autosaved", "path": home_path, "requested": true})
		return ""
	func save(path: String) -> void:
		if fail_text != "":
			held.append({"kind": "save_failed", "path": path, "text": fail_text})
			fail_text = ""
			return
		for rel in write:
			var file := path.path_join(rel)
			DirAccess.make_dir_recursive_absolute(file.get_base_dir())
			var f := FileAccess.open(file, FileAccess.WRITE)
			f.store_string(write[rel])
			f.close()
		held.append({"kind": "saved", "path": path})
	func release() -> void:
		notices.append_array(held)
		held = []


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


class RendererStub extends RefCounted:
	func set_camera(_zoom: float, _center: Vector2, _screen: Vector2i) -> void:
		pass
	func take_frame():
		return null
	func detach() -> void:
		pass
	func free_reset() -> void:
		pass


static func write_tree(dir: String, files: Dictionary) -> void:
	for rel in files:
		var path := dir.path_join(rel)
		DirAccess.make_dir_recursive_absolute(path.get_base_dir())
		var f := FileAccess.open(path, FileAccess.WRITE)
		f.store_string(files[rel])
		f.close()


## Every file under `dir` (hidden ones too) by its path below `dir`, with its text.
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


## A world of many small files, so deleting it takes a while.
static func big_world(tag: String, n: int) -> Dictionary:
	var files := {"state": tag, "world-1.voxel": tag + " world"}
	for i in n:
		files["layers/chunk-%d.bin" % i] = tag
	return files


## What staging holds that should be gone once nothing is in flight.
static func leftovers(saves) -> Array:
	var d := DirAccess.open(saves.staging)
	if d == null:
		return []
	d.include_hidden = true
	return Array(d.get_directories())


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


func fresh(label: String) -> String:
	var dir := base.path_join(label)
	DirAccess.make_dir_recursive_absolute(dir)
	return dir


func run() -> void:
	var tmp := OS.get_environment("CUBARIUM_TEST_TMP")
	base = (tmp if tmp != "" else "/tmp").path_join("cubarium-save-stall-indep-%d" % Time.get_ticks_usec())
	await test_saves_in_quick_succession()
	await test_quit_waits_for_a_commit()
	await test_quit_while_the_thumbnail_is_pending()
	await test_failed_save_while_the_thumbnail_is_pending()
	await test_delete_then_save_and_quit_during_delete()
	test_crash_recovery()
	test_deleted_after_a_crash_stays_deleted()
	await test_list_answers_in_order()
	await test_page_closed_before_answers()
	await test_take_saves_tickets()
	await test_capture_sizes()
	SaveFiles.remove_tree(base)
	print("SAVE STALL INDEPENDENT TEST: %d failures" % failures)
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
	return main


func stop_main(main) -> void:
	main.queue_free()
	await process_frame


# --- 1. Saves to one slot in quick succession --------------------------------------------

## A second save to a slot asked while the first is in flight is refused as before; one asked
## the very frame the first has landed replaces it whole: the slot ends holding the last save's
## files and nothing of the first's or the original's, and nothing is left in staging.
func test_saves_in_quick_succession() -> void:
	var main = await start_main(fresh("quick"), func(): pass)
	var world: World = main.session
	var slot: String = main.saves.path_of("S")
	write_tree(slot, big_world("original", 1500))
	var first := {"state": "one", "world-5.voxel": "first", "only-in-first": "x"}
	var second := {"state": "two", "world-6.voxel": "second"}
	world.write = first
	check(main.save_slot("S") == "", "quick saves: the first is asked")
	check(main.save_slot("S") == "Wait for the saving to finish.", "quick saves: a second while the first is in flight is refused as before")
	world.release()
	# The first frame the shell says it is not saving, the slot must already hold the first save.
	var landed := false
	for i in 600:
		await process_frame
		if main.busy() == "":
			landed = true
			break
	var want_first := first.duplicate()
	want_first["world-home"] = "W (autosave)"
	check(landed and read_tree(slot) == want_first, "quick saves: when the shell stops saying \"saving\", the slot is the first save, whole (%s files)" % read_tree(slot).size())
	world.write = second
	check(main.save_slot("S") == "", "quick saves: a second asked the frame the first landed")
	world.release()
	check(await until(func(): return main.busy() == "" and main.saves.files.idle(), 600), "quick saves: the second lands")
	var want_second := second.duplicate()
	want_second["world-home"] = "W (autosave)"
	check(read_tree(slot) == want_second, "quick saves: the slot holds exactly the second save (%s)" % [read_tree(slot).keys()])
	check(leftovers(main.saves).is_empty(), "quick saves: nothing left in staging (%s)" % [leftovers(main.saves)])
	var said: Array = main.notices.said.filter(func(t): return t == "Saved \"S\".")
	check(said.size() == 2, "quick saves: \"Saved\" said once per save (%d)" % said.size())
	await stop_main(main)


# --- 2. Quit while a save is being put in its slot -----------------------------------------

## The window's close request arriving as the saved world is handed to the commit: the process
## is let go only once the slot holds the new save whole, and the quit's own world save follows.
func test_quit_waits_for_a_commit() -> void:
	var at_quit := {}
	var quits := [0]
	var main = await start_main(fresh("quit-commit"), func(): quits[0] += 1)
	var slot: String = main.saves.path_of("Q")
	main.quit_hook = func():
		quits[0] += 1
		at_quit.merge(read_tree(slot), true)
		at_quit["(staging)"] = ",".join(leftovers(main.saves))
	var world: World = main.session
	write_tree(slot, big_world("old", 3000))
	world.write = {"state": "new", "world-9.voxel": "new world"}
	check(main.save_slot("Q") == "", "quit during commit: save asked")
	world.release()
	main.notification(Node.NOTIFICATION_WM_CLOSE_REQUEST)
	for i in 600:
		await process_frame
		if quits[0] > 0:
			break
	var want := {"state": "new", "world-9.voxel": "new world", "world-home": "W (autosave)", "(staging)": ""}
	check(quits[0] == 1, "quit during commit: the app quits, once (%d)" % quits[0])
	check(at_quit == want, "quit during commit: at quit the slot is the new save whole and staging is clear (%s files)" % at_quit.size())
	check(world.autosaves == 1, "quit during commit: the quit's own world save ran (%d)" % world.autosaves)
	await stop_main(main)


# --- 2b. Quit while the save's thumbnail is still on its way ------------------------------

func test_quit_while_the_thumbnail_is_pending() -> void:
	for arrives in [true, false]:
		var label := "arrives" if arrives else "never comes"
		var quits := [0]
		var at_quit := {}
		var main = await start_main(fresh("quit-thumb-%s" % label.replace(" ", "-")), func(): pass)
		var slot: String = main.saves.path_of("T")
		main.quit_hook = func():
			quits[0] += 1
			at_quit.merge(read_tree(slot), true)
		var world: World = main.session
		write_tree(slot, big_world("old", 200))
		world.write = {"state": "new", "world-2.voxel": "new world"}
		check(main.save_slot("T") == "", "quit, thumbnail %s: save asked" % label)
		var serial: int = main.pending_save["serial"]
		main.pending_save["thumb_wait"] = true  # as on a display: the capture is in flight
		main.request_quit()
		world.release()
		for i in 5:
			await process_frame
		check(quits[0] == 0 and read_tree(slot).get("state", "") == "old",
			"quit, thumbnail %s: the app waits; the old slot stands meanwhile" % label)
		var thumb := Image.create_empty(16, 8, false, Image.FORMAT_RGBA8)
		thumb.fill(Color(0.2, 0.4, 0.6, 1.0))
		if arrives:
			main._on_save_thumbnail(serial, thumb)
		check(await until(func(): return quits[0] > 0, 600), "quit, thumbnail %s: the app quits after the save" % label)
		check(at_quit.get("state", "") == "new" and at_quit.get("world-2.voxel", "") == "new world"
			and not at_quit.has("world-1.voxel") and not at_quit.has("layers/chunk-0.bin"),
			"quit, thumbnail %s: at quit the slot is the new save, none of the old" % label)
		check(at_quit.has("thumb.png") == arrives, "quit, thumbnail %s: the thumbnail is in the slot exactly when it came" % label)
		if not arrives:
			# A thumbnail turning up after the save went in without one changes nothing.
			main._on_save_thumbnail(serial, thumb)
			for i in 5:
				await process_frame
			check(not FileAccess.file_exists(slot.path_join("thumb.png")), "quit, thumbnail never comes: a late one is not written")
		await stop_main(main)


# --- 2c. A save failing while its thumbnail is pending -----------------------------------

func test_failed_save_while_the_thumbnail_is_pending() -> void:
	var quits := [0]
	var main = await start_main(fresh("fail-thumb"), func(): quits[0] += 1)
	var world: World = main.session
	var slot: String = main.saves.path_of("F")
	var old := big_world("old", 50)
	write_tree(slot, old)
	world.fail_text = "the disk is full"
	check(main.save_slot("F") == "", "failed save: asked")
	var serial: int = main.pending_save["serial"]
	main.pending_save["thumb_wait"] = true
	world.release()
	check(await until(func(): return main.busy() == "", 60), "failed save: the shell stops saving")
	var thumb := Image.create_empty(4, 4, false, Image.FORMAT_RGBA8)
	main._on_save_thumbnail(serial, thumb)
	check(await until(func(): return main.saves.files.idle(), 120), "failed save: its file work ends")
	for i in 5:
		await process_frame
	var reports: Array = main.notices.said.filter(func(t): return t.contains("the disk is full"))
	check(reports.size() == 1, "failed save: the failure is reported once (%s)" % [reports])
	check(read_tree(slot) == old, "failed save: the previous save is intact")
	check(leftovers(main.saves).is_empty(), "failed save: its staging folder is cleared (%s)" % [leftovers(main.saves)])
	# Quit right after still finishes cleanly.
	main.request_quit()
	check(await until(func(): return quits[0] == 1, 120), "failed save: quit afterwards goes through")
	check(read_tree(slot) == old, "failed save: the previous save is still intact at quit")
	await stop_main(main)


# --- 1b/2d. Delete, then save to the same name; quit during a delete ----------------------

func test_delete_then_save_and_quit_during_delete() -> void:
	var quits := [0]
	var dir := fresh("delete")
	var main = await start_main(dir, func(): quits[0] += 1)
	var world: World = main.session
	var slot: String = main.saves.path_of("D")
	write_tree(slot, big_world("deleted", 3000))
	check(main.saves.delete("D") == "" and not DirAccess.dir_exists_absolute(slot), "delete then save: the slot goes at once")
	world.write = {"state": "fresh", "world-4.voxel": "fresh world"}
	check(main.save_slot("D") == "", "delete then save: the same name saved straight after")
	world.release()
	check(await until(func(): return main.busy() == "" and main.saves.files.idle(), 600), "delete then save: lands")
	check(read_tree(slot) == {"state": "fresh", "world-4.voxel": "fresh world", "world-home": "W (autosave)"},
		"delete then save: the slot holds the new save only (%d files)" % read_tree(slot).size())
	check(leftovers(main.saves).is_empty(), "delete then save: nothing set aside is left (%s)" % [leftovers(main.saves)])

	# Quit (the window's close) straight after deleting a big slot: the app quits, and once it
	# is gone (its nodes freed, as at exit) the deleted folder is gone too, not left aside.
	var big: String = main.saves.path_of("E")
	write_tree(big, big_world("gone", 3000))
	var staging: String = main.saves.staging
	check(main.saves.delete("E") == "", "quit during delete: deleted")
	main.notification(Node.NOTIFICATION_WM_CLOSE_REQUEST)
	check(await until(func(): return quits[0] == 1, 300), "quit during delete: the app quits")
	main.free()
	var left := Array(DirAccess.get_directories_at(staging))
	check(not DirAccess.dir_exists_absolute(big) and left.is_empty(),
		"quit during delete: once the app is freed the slot is deleted and nothing is left aside (%s)" % [left])

	# The same for the save store on its own: dropped with its delete still queued.
	var saves = Saves.new(dir.path_join("solo"))
	write_tree(saves.path_of("G"), big_world("gone", 2000))
	check(saves.delete("G") == "", "freed during delete: deleted")
	var solo_staging: String = saves.staging
	saves = null
	left = Array(DirAccess.get_directories_at(solo_staging))
	check(left.is_empty(), "freed during delete: its delete is done before it goes (%s)" % [left])


# --- 3. Crash recovery -----------------------------------------------------------------

const OLD := {"state": "old", "world-1.voxel": "old world", "layers/a": "o", "layers/b": "o"}
const NEW := {"state": "new", "world-2.voxel": "new world", "world-home": "W (autosave)", "thumb.png": "png"}
## What a kill part-way through deleting OLD leaves (remove_tree deletes a folder's files, then
## its sub-folders): some top files gone, the rest still there.
const OLD_PART := {"world-1.voxel": "old world", "layers/b": "o"}


## The folder states a kill leaves at each step of a slot replacement, which saves_files.gd
## `commit` and world_save.rs `replace_slot` both take in this order: (1) the new save whole in
## staging (thumbnail and home link written into it), (2) any old `.previous-` deleted, (3) the
## slot moved aside to `.previous-<name>`, (4) the new save moved into the slot, (5) the
## previous save deleted. And a delete (or a new save's stale staging folder) renamed aside to
## `.discard-*`, then deleted. Start-up must leave the slot old or new, whole, and clear what
## was set aside.
func test_crash_recovery() -> void:
	var cases := [
		["killed with the new save whole in staging", "S", {"slot": OLD, "staging": NEW}, [OLD]],
		["killed after the slot moved aside", "S", {"previous": OLD, "staging": NEW}, [OLD, NEW]],
		["killed after the new save moved in", "S", {"slot": NEW, "previous": OLD}, [NEW]],
		["killed deleting the previous save", "S", {"slot": NEW, "previous": OLD_PART}, [NEW]],
		["killed deleting a stale .previous before moving aside", "S", {"slot": OLD, "previous": OLD_PART, "staging": NEW}, [OLD, NEW]],
		["autosave killed after its slot moved aside", "W (autosave)", {"previous": OLD, "staging": NEW}, [OLD, NEW]],
		["killed deleting a stale staging folder set aside", "S", {"slot": OLD, "discard": OLD_PART}, [OLD]],
	]
	for c in cases:
		var label: String = c[0]
		var name: String = c[1]
		var state: Dictionary = c[2]
		var allowed: Array = c[3]
		var root_dir := fresh("crash-%s" % label.replace(" ", "-")).path_join("saves")
		var staging := root_dir + ".staging"
		DirAccess.make_dir_recursive_absolute(root_dir)
		if state.has("slot"):
			write_tree(root_dir.path_join(name), state["slot"])
		if state.has("staging"):
			write_tree(staging.path_join(name), state["staging"])
		if state.has("previous"):
			write_tree(staging.path_join(".previous-" + name), state["previous"])
		if state.has("discard"):
			write_tree(staging.path_join(".discard-17-1-" + name), state["discard"])
		var saves = Saves.new(root_dir)
		saves.files.finish()
		var got := read_tree(root_dir.path_join(name))
		check(allowed.any(func(w): return w == got), "crash recovery (%s): the slot is %s whole (%s)"
			% [label, " or ".join(allowed.map(func(w): return w["state"])), [got.keys()]])
		var discards := Array(DirAccess.get_directories_at(staging)).filter(func(n): return n.begins_with(".discard-"))
		check(discards.is_empty(), "crash recovery (%s): nothing set aside is left (%s)" % [label, discards])
	# A delete killed part-way: the slot stays deleted and its remains go.
	var root_dir := fresh("crash-delete").path_join("saves")
	DirAccess.make_dir_recursive_absolute(root_dir)
	write_tree((root_dir + ".staging").path_join(".discard-17-2-S"), OLD_PART)
	var saves = Saves.new(root_dir)
	saves.files.finish()
	check(not saves.exists("S") and Array(DirAccess.get_directories_at(saves.staging)).is_empty(),
		"crash recovery (killed part-way through a delete): the slot stays deleted and its remains go")


## A kill after the new save moved in (step 4 or 5) leaves `.previous-S`; recovery keeps the
## slot. If the player then deletes S, the next start must not bring a save called S back (the
## last request was the delete; with step 5's leftover it would be a half-deleted world).
func test_deleted_after_a_crash_stays_deleted() -> void:
	for previous in [OLD, OLD_PART]:
		var label := "whole" if previous == OLD else "part-deleted"
		var root_dir := fresh("crash-then-delete-%s" % label).path_join("saves")
		DirAccess.make_dir_recursive_absolute(root_dir)
		write_tree(root_dir.path_join("S"), NEW)
		write_tree((root_dir + ".staging").path_join(".previous-S"), previous)
		var saves = Saves.new(root_dir)
		saves.files.finish()
		check(saves.delete("S") == "", "deleted after a crash (%s previous): deleted" % label)
		saves.files.finish()
		saves = Saves.new(root_dir)
		saves.files.finish()
		check(not saves.exists("S"), "deleted after a crash (%s previous): the next start does not bring S back (%s)"
			% [label, [read_tree(root_dir.path_join("S")).keys()]])


# --- 4. The list -------------------------------------------------------------------------

func rows_of(page) -> Array:
	var out := []
	for c in page._list.get_children():
		if c != page._empty and not c.is_queued_for_deletion():
			out.append(c.get_node("Margin/Columns/Info/Name").text)
	return out


func row(name: String) -> Dictionary:
	return {"name": name, "loadable": false, "problem": "test", "meta": null}


func picture(c: Color) -> Image:
	var img := Image.create_empty(6, 3, false, Image.FORMAT_RGBA8)
	img.fill(c)
	return img


## Refreshed again while the first listing is still being read: the newer listing is shown and
## the older, answering later, never replaces it. A slot deleted while its thumbnail is read:
## gone from the list, and the row that stays shows its own picture.
func test_list_answers_in_order() -> void:
	var dir := fresh("list")
	var saves = Saves.new(dir.path_join("saves"))
	var lister := Lister.new()
	var shell := ListShell.new()
	shell.saves = saves
	shell.session = lister
	var a_pic := picture(Color(1, 0, 0, 1))
	var b_pic := picture(Color(0, 0, 1, 1))
	for pair in [["A", a_pic], ["B", b_pic]]:
		DirAccess.make_dir_recursive_absolute(saves.path_of(pair[0]))
		pair[1].save_png(saves.path_of(pair[0]).path_join("thumb.png"))
	var page = load("res://ui/save_slots.tscn").instantiate()
	page.shell = shell
	root.add_child(page)
	await process_frame
	page.open("load")
	var older: int = lister.next
	page.refresh()
	var newer: int = lister.next
	check(newer != older, "list: a refresh asks again")
	lister.answer(newer, [row("B"), row("A")])
	check(await until(func(): return rows_of(page) == ["B", "A"], 60), "list: the newer listing is shown (%s)" % [rows_of(page)])
	lister.answer(older, [row("Old only")])
	for i in 10:
		await process_frame
	check(rows_of(page) == ["B", "A"], "list: the older listing answering later does not replace it (%s)" % [rows_of(page)])

	# The thumbnails of [B, A] are being read; A is deleted and the list refreshed at once.
	check(saves.delete("A") == "", "list: A deleted while its thumbnail is read")
	page.refresh()
	lister.answer(lister.next, [row("B")])
	check(await until(func(): return rows_of(page) == ["B"] and page._thumbs.idle(), 120), "list: A is gone from the list (%s)" % [rows_of(page)])
	for i in 3:
		await process_frame
	var tex: Texture2D = page._rows["B"]["thumb"].texture if page._rows.has("B") else null
	check(tex != null and tex.get_image().get_data() == b_pic.get_data(), "list: B shows its own picture")
	page.queue_free()
	await process_frame
	saves.files.finish()


## The page closed while its listing and its thumbnail read are in flight: nothing is applied
## to it afterwards (the engine would report a freed node: see the run's log) and the reads end.
func test_page_closed_before_answers() -> void:
	var dir := fresh("closed")
	var saves = Saves.new(dir.path_join("saves"))
	for n in ["A", "B", "C"]:
		DirAccess.make_dir_recursive_absolute(saves.path_of(n))
		picture(Color(0.1 * n.length(), 0.5, 0.5, 1)).save_png(saves.path_of(n).path_join("thumb.png"))
	var lister := Lister.new()
	var shell := ListShell.new()
	shell.saves = saves
	shell.session = lister
	var page = load("res://ui/save_slots.tscn").instantiate()
	page.shell = shell
	root.add_child(page)
	await process_frame
	page.open("load")
	lister.answer(lister.next, [row("A"), row("B"), row("C")])
	await process_frame  # the rows arrive; their thumbnails are now being read
	page.refresh()  # and a listing asked that is never answered before the page goes
	var unanswered: int = lister.next
	page.queue_free()
	await process_frame
	lister.answer(unanswered, [row("A")])
	for i in 5:
		await process_frame
	check(true, "page closed before answers: no crash (check the log for \"previously freed\")")
	saves.files.finish()


## `take_saves` (the real session): a ticket never given, a negative one, and one already
## taken all answer "lost"; a real ticket answers pending or ready, then ready once.
func test_take_saves_tickets() -> void:
	var dir := fresh("tickets").path_join("saves")
	for n in ["One", "Two"]:
		DirAccess.make_dir_recursive_absolute(dir.path_join(n))
		FileAccess.open(dir.path_join(n).path_join("world-3.voxel"), FileAccess.WRITE).store_string("w")
	var session := CubariumSession.new()
	for t in [0, -7, 987654321]:
		var r: Dictionary = session.take_saves(t)
		check(r.get("state", "") == "lost", "take_saves: ticket %d never given is lost (%s)" % [t, r])
	var ticket: int = session.saves_send(dir)
	var answer := {}
	for i in 240:
		answer = session.take_saves(ticket)
		if answer.get("state", "") != "pending":
			break
		await process_frame
	var names: Array = answer.get("reply", []).map(func(s): return s["name"])
	names.sort()
	check(answer.get("state", "") == "ready" and names == ["One", "Two"], "take_saves: ready with the two slots (%s)" % [answer])
	check(session.take_saves(ticket).get("state", "") == "lost", "take_saves: an answer taken is lost the second time")
	var a: int = session.saves_send(dir)
	var b: int = session.saves_send(dir.path_join("nowhere"))
	var got_b := {}
	for i in 240:
		got_b = session.take_saves(b)
		if got_b.get("state", "") != "pending":
			break
		await process_frame
	var got_a := {}
	for i in 240:
		got_a = session.take_saves(a)
		if got_a.get("state", "") != "pending":
			break
		await process_frame
	check(got_b.get("reply", null) == [] and got_a.get("reply", []).size() == 2,
		"take_saves: two tickets in flight each answer their own root (b %s, a %d)" % [got_b, got_a.get("reply", []).size()])


# --- 5. Thumbnail content ----------------------------------------------------------------

## The capture as main had it before APP-SAVE-STALL (world_view.gd at 2a37b6496): pixel by
## pixel through `_screen_to_frame`, which this change left alone.
func reference_capture(view, target: Vector2i, image: Image) -> Image:
	var out := Image.create_empty(maxi(target.x, 1), maxi(target.y, 1), false, Image.FORMAT_RGBA8)
	out.fill(Color.BLACK)
	if view.size.x <= 0.0 or view.size.y <= 0.0:
		return out
	var scale := minf(float(target.x) / view.size.x, float(target.y) / view.size.y)
	var fit := Vector2i(maxi(1, int(view.size.x * scale)), maxi(1, int(view.size.y * scale)))
	var origin := (target - fit) / 2
	for y in fit.y:
		for x in fit.x:
			var p := Vector2((x + 0.5) * view.size.x / fit.x, (y + 0.5) * view.size.y / fit.y)
			var source: Vector2 = view._screen_to_frame(p)
			if source.x >= 0.0:
				out.set_pixel(origin.x + x, origin.y + y, image.get_pixel(int(source.x), int(source.y)))
	return out


## Each pixel spells out its own column and row, so one taken from the wrong place differs.
func coded(w: int, h: int) -> Image:
	var img := Image.create_empty(w, h, false, Image.FORMAT_RGBA8)
	for y in h:
		for x in w:
			img.set_pixel(x, y, Color8(x & 255, y & 255, ((x >> 8) & 15) | (((y >> 8) & 15) << 4), 255))
	return img


## `capture` and `capture_async` against the old per-pixel capture for views narrower than the
## capture, smaller than it in both directions (one frame pixel fills several thumbnail
## pixels), and of sizes that do not divide evenly, in the overview, zoomed across the ring's
## seam, and with the free camera. Headless has no RenderingDevice, so this is the CPU path only.
func test_capture_sizes() -> void:
	var views := [Vector2(50, 300), Vector2(100, 50), Vector2(333, 77), Vector2(64, 64)]
	var targets := [Vector2i(320, 160), Vector2i(101, 61), Vector2i(7, 3), Vector2i(1, 1)]
	var all_same := true
	var async_same := true
	var lit := 0
	var cases := 0
	for vs in views:
		for framing in ["overview", "seam", "free"]:
			var view := View.new()
			view.size = vs
			root.add_child(view)
			view.set_process(false)
			view.renderer = RendererStub.new()
			view.baseline_size = Vector2i(256, 128)
			view.raster_size = Vector2i(256, 128)
			view.reset_framing()
			view._image = coded(256, 128)
			view.size = vs
			if framing == "seam":
				view._zoom = 2.0
				view._center = Vector2(250, 64)
				view._apply_pan()
			elif framing == "free":
				view.frame_free = true
				view.raster_size = Vector2i(97, 41)
				view._image = coded(97, 41)
			for t in targets:
				cases += 1
				var want := reference_capture(view, t, view._image)
				var got: Image = view.capture(t)
				var same: bool = got.get_size() == want.get_size() and got.get_data() == want.get_data()
				if not same:
					all_same = false
					print("  differs: view %s, %s, capture %s" % [vs, framing, t])
				# Something of the frame shows, so a black picture cannot pass by accident.
				if want.get_data() != reference_capture_black(t).get_data():
					lit += 1
				var answers := []
				view.capture_async(t, func(image: Image): answers.append(image))
				if answers.size() != 1 or answers[0].get_data() != want.get_data():
					async_same = false
					print("  capture_async differs: view %s, %s, capture %s" % [vs, framing, t])
			view.free()
	check(all_same, "capture: the bulk capture equals the old per-pixel one in all %d cases" % cases)
	check(async_same, "capture_async: answers once with the same picture in all %d cases (CPU path)" % cases)
	check(lit > cases / 2, "capture: most cases show some of the frame (%d of %d)" % [lit, cases])


func reference_capture_black(t: Vector2i) -> Image:
	var out := Image.create_empty(maxi(t.x, 1), maxi(t.y, 1), false, Image.FORMAT_RGBA8)
	out.fill(Color.BLACK)
	return out
