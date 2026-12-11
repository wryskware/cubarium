extends RefCounted
## The AI identity travels with its world, beside camera.json.
const FILE := "ai.json"
const COLOURS := ["#42C5F8", "#6CF0B4", "#C8F25B", "#B48CFF"]
const CHROME := preload("res://fonts/gridlite-pe-vf-all.ttf")
const MAX_NAME := 12

static func clean_name(words: String) -> String:
	var result := ""
	for letter in words.to_upper():
		var code := letter.unicode_at(0)
		if code >= 32 and CHROME.has_char(code):
			result += letter
			if result.length() == MAX_NAME:
				break
	return result

## An empty name uses the drone's existing CUBEOS factory mark.
static func factory() -> Dictionary:
	return {"name": "", "colour": COLOURS[0]}

static func read(dir: String) -> Dictionary:
	var path := dir.path_join(FILE)
	if FileAccess.file_exists(path):
		var data = JSON.parse_string(FileAccess.get_file_as_string(path))
		if data is Dictionary and data.get("version") == 1 and data.get("colour") in COLOURS:
			var words = data.get("name")
			if words is String and words == clean_name(words).strip_edges():
				return {"name": words, "colour": data.colour}
	return factory()

static func write(dir: String, identity: Dictionary) -> Error:
	var path := dir.path_join(FILE)
	var next := path + ".next"
	var f := FileAccess.open(next, FileAccess.WRITE)
	if f == null:
		return FileAccess.get_open_error()
	f.store_string(JSON.stringify(identity.merged({"version": 1})))
	var err := f.get_error()
	f.close()
	if err == OK:
		err = DirAccess.rename_absolute(next, path)
	if err != OK:
		DirAccess.remove_absolute(next)
	return err
