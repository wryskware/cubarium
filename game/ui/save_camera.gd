extends RefCounted
## **A save remembers where the camera was** (CAM-POSE; Wrysk, 2026-12-10, card 20261210-55wqs:
## "Open where you left it. A loaded world shows the same view you had when it was saved (place,
## turn, tilt, zoom). Home still takes you back to the framed view."). The regular (orbit)
## camera's pose is kept beside each save as its own small file, as the save's pictures are
## (save_files.gd `THUMB`, `BACKDROP`); the Rust save format does not change. A named save keeps
## the pose it was asked at, an autosave (periodic, on loading another world, on quitting) the
## pose when it completes. Loading hands the pose to the renderer before the load is sent, so the
## world's first frame is drawn at it (main.gd `_load_now`, WorldRenderer `free_open_at`).
##
## `camera.json`, one JSON object:
##   {"version": 1, "focus": [x, y, z], "yaw": deg, "pitch": deg, "zoom": voxels, "slice": level}
## `focus` in voxels, `yaw` and `pitch` in degrees as `WorldRenderer.free_camera()` gives them,
## `zoom` the eye's distance from the focus in voxels, `slice` the highest level shown (-1: all).
## A file that is missing, unreadable, of another version or missing a number reads as {}: the
## world opens on its framed view, saying nothing. Whether the pose fits the world is the
## renderer's question (`OrbitPose::camera_in`).

const FILE := "camera.json"
const VERSION := 1


## Write `pose` (`WorldRenderer.free_orbit_pose()`'s keys) as folder `dir`'s camera file,
## replacing any there in one rename. OK, or why not. A pose of {} (the locked or orthographic
## view, no frame yet) or with a value not finite removes any camera file there instead, so a
## save never keeps an older save's pose.
static func write(dir: String, pose: Dictionary) -> Error:
	if dir == "" or not DirAccess.dir_exists_absolute(dir):
		return ERR_FILE_NOT_FOUND
	var path := dir.path_join(FILE)
	var data := _data_of(pose)
	if data.is_empty():
		return DirAccess.remove_absolute(path) if FileAccess.file_exists(path) else OK
	var next := path + ".next"
	var file := FileAccess.open(next, FileAccess.WRITE)
	if file == null:
		return FileAccess.get_open_error()
	file.store_string(JSON.stringify(data, "\t", false, true))
	var err := file.get_error()
	file.close()
	if err == OK:
		err = DirAccess.rename_absolute(next, path)
	if FileAccess.file_exists(next):
		DirAccess.remove_absolute(next)
	return err


## Folder `dir`'s camera pose (`free_open_at`'s keys: `focus` a Vector3), or {} when it has none
## that reads.
static func read(dir: String) -> Dictionary:
	if dir == "":
		return {}
	var path := dir.path_join(FILE)
	if not FileAccess.file_exists(path):
		return {}
	var data = JSON.parse_string(FileAccess.get_file_as_string(path))
	if not (data is Dictionary) or not _is_number(data.get("version")) or int(data["version"]) != VERSION:
		return {}
	var focus = data.get("focus")
	if not (focus is Array) or focus.size() != 3:
		return {}
	for v in focus:
		if not _is_number(v):
			return {}
	var pose := {"focus": Vector3(focus[0], focus[1], focus[2])}
	for key in ["yaw", "pitch", "zoom"]:
		if not _is_number(data.get(key)):
			return {}
		pose[key] = float(data[key])
	pose["slice"] = int(data["slice"]) if _is_number(data.get("slice")) else -1
	return pose


## The file's object for `pose`, {} when a value is missing or not finite.
static func _data_of(pose: Dictionary) -> Dictionary:
	var focus = pose.get("focus")
	if not (focus is Vector3) or not focus.is_finite():
		return {}
	var data := {"version": VERSION, "focus": [focus.x, focus.y, focus.z]}
	for key in ["yaw", "pitch", "zoom"]:
		if not _is_number(pose.get(key)) or not is_finite(float(pose[key])):
			return {}
		data[key] = float(pose[key])
	data["slice"] = int(pose["slice"]) if _is_number(pose.get("slice")) else -1
	return data


static func _is_number(v) -> bool:
	return v is float or v is int
