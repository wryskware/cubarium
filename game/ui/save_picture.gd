extends RefCounted
## **A save's own picture behind a screen** (SAVE-BACKDROP; Wrysk, 2026-12-07: "on world
## loading, can we make it so that the screenshot of the save is whats shown as the
## background? maybe even on the home spash in the case of Continue being an option"). The
## loading screen and the title put the picture of the save being opened in their `World`
## picture, in place of the stand-in (ui/neon/art/world.png): its backdrop (save_files.gd
## `BACKDROP`), else its thumbnail (every save made before backdrops), else the stand-in.
## The picture covers the screen as the stand-in does (the TextureRect's own covered stretch:
## the aspect kept, cropped) and is drawn with linear filtering and mipmaps, so it scales
## smoothly; what lies over it (the scrim, the shade) is the screen's own and unchanged.
##
## The file is decoded off the app's thread (WorkerThreadPool) and shown when it arrives; the
## stand-in stays until then. The last picture decoded is kept for whichever screen asks for
## it next (the title decodes Continue's save; the loading screen Continue opens then shows it
## at once).

const SaveFiles := preload("res://ui/save_files.gd")

## The last picture decoded, by its file's key (`key_of`): shared by every screen.
static var _cache_key: Array = []
static var _cache_texture: Texture2D = null

var _rect: TextureRect
var _stand_in: Texture2D
var _stand_in_filter: int
## What is shown or on its way: the file's key ([] the stand-in), and the decode's number.
var _key: Array = []
var _serial := 0
## Decodes started and shown, for the tests.
var decodes := 0
## The picture shown: its path, "" for the stand-in.
var shown_path := ""
## The decodes on their way: their WorkerThreadPool task, and this (kept alive), by number.
var _tasks := {}
var _holds := {}


func _init(rect: TextureRect) -> void:
	_rect = rect
	_stand_in = rect.texture
	_stand_in_filter = rect.texture_filter


## The picture of the save in folder `dir` to show: its backdrop, else its thumbnail; "" for
## neither (the stand-in) or no folder.
static func pick(dir: String) -> String:
	if dir == "":
		return ""
	for file in [SaveFiles.BACKDROP, SaveFiles.THUMB]:
		var path := dir.path_join(file)
		if FileAccess.file_exists(path):
			return path
	return ""


## The picture's revision: [path, modified time, length]; [] for "".
static func key_of(path: String) -> Array:
	if path == "" or not FileAccess.file_exists(path):
		return []
	var f := FileAccess.open(path, FileAccess.READ)
	return [path, FileAccess.get_modified_time(path), f.get_length() if f != null else -1]


## Show the picture of the save in folder `dir` (`pick`), or the stand-in for "" or a save with
## no picture. A picture already shown, or the last one decoded, is shown at once; any other is
## decoded off the app's thread while what was shown stays (the stand-in on a change of save).
func show_save(dir: String) -> void:
	var path := pick(dir)
	var key := key_of(path)
	if key == _key:
		return
	_key = key
	_serial += 1
	if key.is_empty():
		_show(null, "")
		return
	if key == _cache_key and _cache_texture != null:
		_show(_cache_texture, path)
		return
	_show(null, "")
	decodes += 1
	# Kept alive until its decode has come back, whatever its screen does meanwhile.
	_holds[_serial] = self
	_tasks[_serial] = WorkerThreadPool.add_task(_decode.bind(_serial, key), false, "Save picture")


## On a worker thread: the picture's file decoded, with its mipmaps; handed back to `_arrive`.
func _decode(serial: int, key: Array) -> void:
	var image := Image.load_from_file(key[0])
	if image != null and not image.is_empty():
		image.generate_mipmaps()
	_arrive.call_deferred(serial, key, image)


## A decode has come back: shown if it is still the one wanted.
func _arrive(serial: int, key: Array, image: Image) -> void:
	WorkerThreadPool.wait_for_task_completion(_tasks[serial])
	_tasks.erase(serial)
	_holds.erase(serial)
	if image == null or image.is_empty():
		return
	var texture := ImageTexture.create_from_image(image)
	_cache_key = key
	_cache_texture = texture
	if serial == _serial and is_instance_valid(_rect):
		_show(texture, key[0])


## Whether a decode is on its way.
func waiting() -> bool:
	return not _key.is_empty() and shown_path == ""


func _show(texture: Texture2D, path: String) -> void:
	shown_path = path
	if not is_instance_valid(_rect):
		return
	if texture == null:
		_rect.texture = _stand_in
		_rect.texture_filter = _stand_in_filter
	else:
		_rect.texture = texture
		_rect.texture_filter = CanvasItem.TEXTURE_FILTER_LINEAR_WITH_MIPMAPS
