extends RefCounted
## **A save's file work, off the app's thread** (APP-SAVE-STALL): putting a finished save in
## its slot, writing a thumbnail (and the save's backdrop), deleting a folder, reading the
## slots' thumbnails. Each job
## is a Dictionary (`kind` and its fields; see `run`); jobs run in the order submitted on one
## background thread, and their results come back, in that order, from `take`, which the
## owner calls once a frame. Nothing here touches the extension or the scene: only files and
## Images, which Godot lets a thread use.
##
## One thread at a time: whatever is queued when it is free goes to a new thread as one batch,
## so a job never overtakes an earlier one. `finish` (also on free) waits for the thread and
## runs what is still queued, so a job submitted is always done.

const THUMB := "thumb.png"
## SAVE-BACKDROP (Wrysk, 2026-12-07: "on world loading, can we make it so that the screenshot of
## the save is whats shown as the background?"): a larger picture of the save, from the same
## frame as its thumbnail, shown behind the loading screen and the title's Continue. Lossy WebP,
## scaled down with Lanczos (`backdrop_bytes`): it lives in players' cloud saves, so it is kept
## modest. Kept across saves as the thumbnail is (world_save.rs keeps both).
const BACKDROP := "backdrop.webp"

var _queue: Array = []
var _thread: Thread = null
## Results of jobs run on the app's thread (a thread that would not start), for the next take.
var _done: Array = []
var _next_id := 0
## The thumbnail writes whose results are not yet taken: [their folder, their Guard], by job id.
var _thumb_writes := {}
## Jobs whose results have been taken, by where they ran: on a background thread, or on the
## app's thread (a thread that would not start, or `finish`). For the tests' counts.
var ran_off_thread := 0
var ran_on_app_thread := 0


## Shared by a thumbnail write (on the save files' thread) and the app's thread: the app calls a
## write off before it renames or deletes the folder, and the write goes into its folder only
## while it is not called off, holding `lock` across that one rename. So a write never lands
## in a folder moved after it was asked for, or in a new save given the old one's name.
class Guard extends RefCounted:
	var lock := Mutex.new()
	var off := false


## Freed with work left: it is done before this goes. (A RefCounted script being freed cannot
## call its own methods, so this reaches the thread and its jobs directly.)
func _notification(what: int) -> void:
	if what == NOTIFICATION_PREDELETE:
		if _thread != null:
			_thread.wait_to_finish()
			_thread = null
		if not _queue.is_empty():
			load("res://ui/save_files.gd").run_all(_queue)
			_queue = []


## Queue `job`; returns its id (its result's `id`).
func submit(job: Dictionary) -> int:
	_next_id += 1
	job["id"] = _next_id
	if job["kind"] == "thumb":
		var guard := Guard.new()
		job["guard"] = guard
		_thumb_writes[_next_id] = [job["dir"], guard]
	_queue.append(job)
	_start()
	return _next_id


## Call off every thumbnail write into the folder `dir` that is not in place yet: the caller is
## about to rename or delete that folder. Waits at most for one rename on the save files' thread.
func call_off_thumbs(dir: String) -> void:
	for id in _thumb_writes:
		if _thumb_writes[id][0] == dir:
			var guard: Guard = _thumb_writes[id][1]
			guard.lock.lock()
			guard.off = true
			guard.lock.unlock()


## Nothing queued or running.
func idle() -> bool:
	return _queue.is_empty() and _thread == null and _done.is_empty()


## The results of the jobs finished since the last take, in order; never waits.
func take() -> Array:
	var out := _done
	_done = []
	if _thread != null and not _thread.is_alive():
		out.append_array(_thread.wait_to_finish())
		_thread = null
	_start()
	return _counted(out)


func _counted(results: Array) -> Array:
	for r in results:
		_thumb_writes.erase(r["id"])
		if r["thread"] == OS.get_main_thread_id():
			ran_on_app_thread += 1
		else:
			ran_off_thread += 1
	return results


## Wait for the running batch and run what is queued here: every job submitted is done.
## Its results are returned (and not given again by `take`).
func finish() -> Array:
	var out := _done
	_done = []
	if _thread != null:
		out.append_array(_thread.wait_to_finish())
		_thread = null
	var rest := _queue
	_queue = []
	out.append_array(run_all(rest))
	return _counted(out)


func _start() -> void:
	if _thread != null or _queue.is_empty():
		return
	var batch := _queue
	_queue = []
	_thread = Thread.new()
	if _thread.start(run_all.bind(batch)) != OK:
		_thread = null
		_done.append_array(run_all(batch))


static func run_all(jobs: Array) -> Array:
	var out := []
	for job in jobs:
		out.append(run(job))
	return out


## One job; its result carries `id`, `kind` and the outcome:
## - `commit` {from, to, backup, thumb (Image or null), home, backdrop}: the finished save in
##   staging `from` moved into its slot `to`, with its thumbnail, its backdrop (`backdrop_bytes`'
##   makings, {} for none) and home link; `problem` "" or why not.
## - `thumb` {dir, image, temp, guard, backdrop}: `image` written as `dir`'s thumbnail, and the
##   backdrop made from `backdrop` as its backdrop, each replacing the old whole (`write_thumb`);
##   `error` (an Error; OK when nothing was written because the folder went or the write was
##   called off).
## - `remove` {path}: the folder and everything under it deleted.
## - `thumbs` {paths}: each slot folder's thumbnail read; `images` (an Image or null each).
static func run(job: Dictionary) -> Dictionary:
	var out := {"id": job.get("id", 0), "kind": job["kind"], "thread": OS.get_thread_caller_id()}
	match job["kind"]:
		"commit":
			out["problem"] = commit(job["from"], job["to"], job["backup"], job.get("thumb"), job.get("home", ""), job.get("backdrop", {}))
		"thumb":
			out["error"] = write_thumb(job["dir"], job["image"], job.get("temp", ""), job.get("guard"), job.get("backdrop", {}))
		"remove":
			remove_tree(job["path"])
		"thumbs":
			var images := []
			for dir in job["paths"]:
				var path: String = String(dir).path_join(THUMB)
				images.append(Image.load_from_file(path) if FileAccess.file_exists(path) else null)
			out["images"] = images
	return out


## Move a finished save from staging `from` into its slot `to`, replacing what was there, with
## its thumbnail, its backdrop (made from `backdrop`, `backdrop_bytes`) and home link. "" or why
## not. The previous save waits at `backup` until the new one is in place, and is put back if
## it cannot be.
static func commit(from: String, to: String, backup: String, thumb: Image, home: String, backdrop := {}) -> String:
	if not DirAccess.dir_exists_absolute(from):
		return "the save went missing before it could be put in its slot"
	if thumb != null and not thumb.is_empty():
		var png_error := thumb.save_png(from.path_join(THUMB))
		if png_error != OK:
			return "could not save the thumbnail (%s)" % error_string(png_error)
	var webp := backdrop_bytes(backdrop)
	if not webp.is_empty():
		var webp_error := write_bytes(from.path_join(BACKDROP), webp)
		if webp_error != OK:
			return "could not save the backdrop (%s)" % error_string(webp_error)
	if home != "":
		var problem := write_home(from, home)
		if problem != "":
			return problem
	remove_tree(backup)
	var had_slot := DirAccess.dir_exists_absolute(to)
	if had_slot:
		var keep_error := DirAccess.rename_absolute(to, backup)
		if keep_error != OK:
			return "could not keep the previous save (%s)" % error_string(keep_error)
	var err := DirAccess.rename_absolute(from, to)
	if err != OK:
		if had_slot:
			var restore_error := DirAccess.rename_absolute(backup, to)
			if restore_error != OK:
				return "could not move or restore the save; the previous save is at %s" % backup
		return "could not move the save into its slot (%s)" % error_string(err)
	remove_tree(backup)
	return ""


## The small shell-owned sidecar naming the world's autosave (saves.gd `HOME`).
static func write_home(dir: String, home: String) -> String:
	var file := FileAccess.open(dir.path_join("world-home"), FileAccess.WRITE)
	if file == null:
		return "Could not attach the world's autosave (%s)." % error_string(FileAccess.get_open_error())
	file.store_string(home)
	return "" if file.get_error() == OK else "Could not write the world's autosave link."


## `image` as `dir`'s thumbnail, and the backdrop made from `backdrop` (`backdrop_bytes`; none
## for {}) as its backdrop: each written to a temporary file (`temporary`, outside the save, in
## staging; beside the thumbnail when ""; the backdrop's is `temporary` + `.backdrop.webp`), then
## renamed over the old one in one step, unless `guard` was called off or the folder is gone
## (renamed, deleted or being replaced by the extension's autosave): then nothing is written and
## the answer is OK. No picture, nothing written.
static func write_thumb(dir: String, image: Image, temporary := "", guard: Guard = null, backdrop := {}) -> Error:
	if image == null or image.is_empty():
		return OK
	if temporary == "":
		temporary = dir.path_join(THUMB + ".next")
	else:
		DirAccess.make_dir_recursive_absolute(temporary.get_base_dir())
	var err := image.save_png(temporary)
	var webp := backdrop_bytes(backdrop) if err == OK else PackedByteArray()
	var webp_temporary := temporary + ".backdrop.webp"
	if not webp.is_empty():
		err = write_bytes(webp_temporary, webp)
	if err == OK:
		if guard != null:
			guard.lock.lock()
		if (guard == null or not guard.off) and DirAccess.dir_exists_absolute(dir):
			err = DirAccess.rename_absolute(temporary, dir.path_join(THUMB))
			if err == OK and not webp.is_empty():
				err = DirAccess.rename_absolute(webp_temporary, dir.path_join(BACKDROP))
		if guard != null:
			guard.lock.unlock()
	for left in [temporary, webp_temporary]:
		if FileAccess.file_exists(left):
			DirAccess.remove_absolute(left)
	return err


## The save's backdrop as WebP bytes, made from `backdrop` ({} or no frame: empty): `frame` (an
## Image of the whole frame read back), and how the view showed it, `aspect` (the free camera's
## frame, drawn stretched to the view's width over height) or `plan` (a `capture` plan at the
## view's size, world_view.gd `_capture_from`); `width` (the most pixels across; never scaled
## up) and `quality` (lossy WebP, 0 to 1). Scaled down with Lanczos. Runs on the save files'
## thread: the copy, the scaling and the encoding are the costly part of a save's pictures.
static func backdrop_bytes(backdrop: Dictionary) -> PackedByteArray:
	var picture := backdrop_image(backdrop)
	if picture == null:
		return PackedByteArray()
	return picture.save_webp_to_buffer(true, clampf(float(backdrop.get("quality", 0.8)), 0.0, 1.0))


## `backdrop_bytes`' picture before it is encoded; null with no frame.
static func backdrop_image(backdrop: Dictionary) -> Image:
	var frame = backdrop.get("frame")
	if not (frame is Image) or frame.is_empty():
		return null
	var picture: Image
	if backdrop.has("plan"):
		picture = WorldView._capture_from(backdrop["plan"], frame)
	else:
		picture = frame.duplicate()
	var aspect := float(backdrop.get("aspect", float(picture.get_width()) / maxf(picture.get_height(), 1.0)))
	var w := mini(int(backdrop.get("width", 1280)), picture.get_width())
	var size := Vector2i(maxi(w, 1), maxi(roundi(w / maxf(aspect, 1e-3)), 1))
	if size != picture.get_size():
		picture.resize(size.x, size.y, Image.INTERPOLATE_LANCZOS)
	picture.convert(Image.FORMAT_RGB8)
	return picture


## `bytes` written to `path` whole; OK or why not.
static func write_bytes(path: String, bytes: PackedByteArray) -> Error:
	var file := FileAccess.open(path, FileAccess.WRITE)
	if file == null:
		return FileAccess.get_open_error()
	file.store_buffer(bytes)
	var err := file.get_error()
	file.close()
	return err


## Delete a directory and everything under it (or the file at `path`).
static func remove_tree(path: String) -> void:
	if FileAccess.file_exists(path):
		DirAccess.remove_absolute(path)
		return
	if not DirAccess.dir_exists_absolute(path):
		return
	var d := DirAccess.open(path)
	if d == null:
		return
	d.include_hidden = true
	for f in d.get_files():
		DirAccess.remove_absolute(path.path_join(f))
	for sub in d.get_directories():
		remove_tree(path.path_join(sub))
	DirAccess.remove_absolute(path)
