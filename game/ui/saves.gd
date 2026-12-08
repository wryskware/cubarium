extends RefCounted
## **Save slots on disk**: one named directory per slot under `root` (`user://saves/`,
## globalized), each holding the session's save (`world-N.voxel`, its layers and
## `meta.json`) and the shell's pictures of it: `thumb.png` and `backdrop.webp` (SAVE-BACKDROP).
##
## A save is written into a staging directory beside the root and moved into place only
## once the session says `saved`: overwriting a slot never mixes two worlds' files (a
## slot's load takes its newest `world-N.voxel` by tick, so an older world's later tick
## would win), and a failed save leaves the old slot as it was.

const SaveFiles := preload("res://ui/save_files.gd")
const THUMB := "thumb.png"
const BACKDROP := SaveFiles.BACKDROP
const MAX_NAME := 40
const AUTOSAVE_SUFFIX := " (autosave)"
const HOME := "world-home"
## A folder set aside to be deleted: `<root>.staging/.discard-<n>-<name>`.
const DISCARD := ".discard-"
## A thumbnail being written, before it is renamed into its save: `<root>.staging/.thumb-<n>.png`.
const THUMB_TEMP := ".thumb-"

var root := ""
var staging := ""
## The file work that would stall the app's frame (save_files.gd): the shell takes its
## results each frame.
var files := SaveFiles.new()
var _discards := 0
var _thumb_temps := 0


func _init(root_dir: String) -> void:
	root = root_dir.rstrip("/")
	staging = root + ".staging"
	DirAccess.make_dir_recursive_absolute(root)
	recover()


## Put back any slot a crash left half replaced. A replacement (here, or the extension's
## autosave in world_save.rs) moves the slot to `<root>.staging/.previous-<name>` and then
## moves the new save in; a crash between the two leaves only the previous save, which is
## moved back when its slot is missing; when the slot is there the new save had moved in, and
## the stale previous one is set aside now and deleted off the app's thread. Returns the names
## restored. Folders set aside to be deleted, and thumbnails half written, that the app closed
## before deleting are deleted now, off the app's thread.
func recover() -> Array:
	var restored := []
	var d := DirAccess.open(staging)
	if d == null:
		return restored
	d.include_hidden = true
	for f in d.get_files():
		if f.begins_with(THUMB_TEMP):
			files.submit({"kind": "remove", "path": staging.path_join(f)})
	for dir in d.get_directories():
		if dir.begins_with(DISCARD):
			files.submit({"kind": "remove", "path": staging.path_join(dir)})
			continue
		if not dir.begins_with(".previous-"):
			continue
		var slot := dir.trim_prefix(".previous-")
		if name_problem(slot) != "":
			continue
		if exists(slot):
			# The new save moved in before the crash: this previous one is stale. Left in
			# place it would come back as the slot the next time the player deleted or
			# renamed that slot (found by APP-SAVE-STALL's independent tests). It is renamed
			# aside here, not deleted under its own name later: until the save files' thread
			# reached it, a delete or rename of the slot and a crash would still bring it back,
			# and the extension's autosave takes this very name for its live backup
			# (world_save.rs `replace_slot`), which that delete would then remove (REVIEW-APP-FIX).
			discard(staging.path_join(dir))
			continue
		if DirAccess.rename_absolute(staging.path_join(dir), path_of(slot)) == OK:
			restored.append(slot)
		else:
			push_warning("Could not restore the previous save of \"%s\" from %s." % [slot, staging.path_join(dir)])
	return restored


## The slots, newest first, as the session's `saves` query lists them (read without
## loading any world), each with `thumb` and `backdrop` (paths, or "") added. It reads every
## slot's files on the calling thread: the save slots page lists with `list_send` instead.
func list(session) -> Array:
	var slots = session.query("saves", {"dir": root})
	if typeof(slots) != TYPE_ARRAY:
		return []
	for s in slots:
		var thumb := root.path_join(s["name"]).path_join(THUMB)
		s["thumb"] = thumb if FileAccess.file_exists(thumb) else ""
		var backdrop := root.path_join(s["name"]).path_join(BACKDROP)
		s["backdrop"] = backdrop if FileAccess.file_exists(backdrop) else ""
	return slots


## `list` without reading on the app's thread: the session reads the slots on a thread of its
## own (`saves_send`). Returns a ticket for `list_take`; -1 when the session cannot (a stand-in
## session): then `list_take` answers at once, as `list` does.
func list_send(session) -> int:
	if session != null and session.has_method("saves_send"):
		return session.saves_send(root)
	return -1


## The slots for a `list_send` ticket, as `list` gives them but with `thumb` and `backdrop` ""
## and `thumb_dir` the slot's folder instead (its picture is read later, off the app's thread:
## `files`' `thumbs`); null while the session is still reading. A lost reading answers []
## (nothing listed), as a failed `list` does.
func list_take(session, ticket: int):
	var slots
	if ticket < 0:
		slots = session.query("saves", {"dir": root})
	else:
		var r: Dictionary = session.take_saves(ticket)
		if r.get("state", "") == "pending":
			return null
		slots = r.get("reply", [])
	if typeof(slots) != TYPE_ARRAY:
		return []
	for s in slots:
		s["thumb"] = ""
		s["backdrop"] = ""
		s["thumb_dir"] = root.path_join(s["name"])
	return slots


func path_of(slot: String) -> String:
	return root.path_join(slot)


func exists(slot: String) -> bool:
	return DirAccess.dir_exists_absolute(path_of(slot))


## Why `slot` can't be a slot name, or "". An autosave's own suffix doesn't count toward
## the length: the limit is on what the player types.
func name_problem(slot: String) -> String:
	if slot.strip_edges() != slot or slot.is_empty():
		return "A name can't be empty or start or end with a space."
	if slot.trim_suffix(AUTOSAVE_SUFFIX).length() > MAX_NAME:
		return "A name is at most %d characters." % MAX_NAME
	if slot.begins_with(".") or not slot.is_valid_filename():
		return "A name can't start with a dot or hold any of  / \\ : * ? \" < > |"
	return ""


## Automatic snapshots reserve their suffix; they belong to worlds, not Save as.
func is_autosave(slot: String) -> bool:
	return slot.ends_with(AUTOSAVE_SUFFIX) or slot == "Autosave"


func new_home() -> String:
	# A retained snapshot reserves its world identity even after its autosave is deleted.
	var referenced := {}
	var d := DirAccess.open(root)
	if d != null:
		for name in d.get_directories():
			var link := path_of(name).path_join(HOME)
			if FileAccess.file_exists(link):
				referenced[FileAccess.get_file_as_string(link).strip_edges()] = true
	var n := 1
	while exists("World %d" % n) or exists("World %d%s" % [n, AUTOSAVE_SUFFIX]) or referenced.has("World %d%s" % [n, AUTOSAVE_SUFFIX]):
		n += 1
	return "World %d%s" % [n, AUTOSAVE_SUFFIX]


## An app snapshot carries its attached autosave name in a small shell-owned sidecar.
## Older saves sensibly keep the existing name/auto-name pairing.
func home_of(slot: String) -> String:
	if is_autosave(slot):
		return slot
	var file := path_of(slot).path_join(HOME)
	if FileAccess.file_exists(file):
		var home := FileAccess.get_file_as_string(file).strip_edges()
		if name_problem(home) == "" and is_autosave(home):
			return home
	return slot + AUTOSAVE_SUFFIX


func write_home(dir: String, home: String) -> String:
	return SaveFiles.write_home(dir, home)


## The first free "Snapshot N".
func next_name() -> String:
	var n := 1
	while exists("Snapshot %d" % n):
		n += 1
	return "Snapshot %d" % n


## A clean staging directory for `slot`, to hand the session's `save`. One left by an
## earlier save is set aside at once and deleted off the app's thread.
func begin(slot: String) -> String:
	var dir := staging.path_join(slot)
	discard(dir)
	DirAccess.make_dir_recursive_absolute(dir)
	return dir


## The job (for `files`) that writes `image` as the thumbnail of the save folder `dir`, and the
## backdrop made from `backdrop` (save_files.gd `backdrop_bytes`; {} none) as its backdrop:
## written in staging first, then renamed into the folder, unless that folder is renamed or
## deleted meanwhile (`discard`, `rename`): then nothing is written.
func thumb_job(dir: String, image: Image, backdrop := {}) -> Dictionary:
	_thumb_temps += 1
	return {"kind": "thumb", "dir": dir, "image": image, "backdrop": backdrop,
		"temp": staging.path_join("%s%d-%d.png" % [THUMB_TEMP, Time.get_ticks_usec(), _thumb_temps])}


## The job (for `files`) that moves a finished save from staging into its slot, replacing
## what was there, with its thumbnail, its backdrop (made from `backdrop`, {} none) and home
## link; its result's `problem` is "" or why not.
func commit_job(slot: String, thumb: Image, home := "", backdrop := {}) -> Dictionary:
	return {"kind": "commit", "from": staging.path_join(slot), "to": path_of(slot),
		"backup": staging.path_join(".previous-" + slot), "thumb": thumb, "home": home, "backdrop": backdrop}


## `commit_job` done here and now, on the calling thread: "" or why not.
func commit(slot: String, thumb: Image, home := "", backdrop := {}) -> String:
	return SaveFiles.run(commit_job(slot, thumb, home, backdrop))["problem"]


## Take the folder at `path` (a slot, or a staging folder) away now and delete it off the
## app's thread: it is renamed aside into staging at once (so its name is free and no list
## shows it), then deleted by `files`. Where it cannot be renamed it is deleted here.
func discard(path: String) -> void:
	if not DirAccess.dir_exists_absolute(path):
		return
	files.call_off_thumbs(path)
	DirAccess.make_dir_recursive_absolute(staging)
	_discards += 1
	var aside := staging.path_join("%s%d-%d-%s" % [DISCARD, Time.get_ticks_usec(), _discards, path.get_file()])
	if DirAccess.rename_absolute(path, aside) == OK:
		files.submit({"kind": "remove", "path": aside})
	else:
		remove_tree(path)


func rename(slot: String, to: String) -> String:
	if not is_autosave(slot) and is_autosave(to):
		return "This name belongs to a world autosave. Choose a snapshot name."
	to = rename_target(slot, to)
	var problem := name_problem(to)
	if problem != "":
		return problem
	if to == slot:
		return ""
	if exists(to):
		return "There is already a save called \"%s\"." % to
	files.call_off_thumbs(path_of(slot))
	var err := DirAccess.rename_absolute(path_of(slot), path_of(to))
	if err != OK:
		return "Could not rename it (%s)." % error_string(err)
	if is_autosave(slot):
		var d := DirAccess.open(root)
		if d != null:
			for name in d.get_directories():
				var link := path_of(name).path_join(HOME)
				if FileAccess.file_exists(link) and FileAccess.get_file_as_string(link).strip_edges() == slot:
					var link_problem := write_home(path_of(name), to)
					if link_problem != "":
						# Restore the directory and links already changed rather than leave a half rename.
						DirAccess.rename_absolute(path_of(to), path_of(slot))
						for changed in d.get_directories():
							var changed_link := path_of(changed).path_join(HOME)
							if FileAccess.file_exists(changed_link) and FileAccess.get_file_as_string(changed_link).strip_edges() == to:
								write_home(path_of(changed), slot)
						return link_problem
	return ""


func rename_target(slot: String, to: String) -> String:
	if is_autosave(slot) and not is_autosave(to):
		return to + AUTOSAVE_SUFFIX
	return to


func delete(slot: String) -> String:
	if name_problem(slot) != "" or not exists(slot):
		return "There is no save called \"%s\"." % slot
	discard(path_of(slot))
	return "" if not exists(slot) else "Could not delete it."


## Delete a directory and everything under it, here and now.
static func remove_tree(path: String) -> void:
	SaveFiles.remove_tree(path)
