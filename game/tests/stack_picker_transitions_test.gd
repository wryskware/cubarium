extends SceneTree
## Exercise the actual arrow signals and outgoing specs, without generating a world.
## Run only in a labd software-rendered command job after build-godot-ext.sh.

const Fake = preload("res://tests/map_session_fake.gd")

class PickerBackend extends RefCounted:
	var real = ClassDB.instantiate("CubariumSession")
	func query(what, args):
		return real.query(what, args)
	func map_list(_path):
		return []
	func candidates():
		return []

class Shell extends RefCounted:
	var session = PickerBackend.new()
	func founding_estimate_s(_key):
		return 0.0

class View extends RefCounted:
	var tool
	var frame_generation = 0
	var lighting_ready = true
	func set_free_camera(_on):
		pass
	func free_pick():
		return {}

var failures = 0

func _initialize():
	run.call_deferred()

func check(ok: bool, message: String):
	if not ok:
		failures += 1
	print(("PASS " if ok else "FAIL ") + message)

func index_named(entries: Array, key: String, value: String) -> int:
	for i in entries.size():
		if entries[i].get(key) == value:
			return i
	return -1

func selected(picker) -> String:
	return picker.terrains[picker._terrain.index]["name"]

func terrain_dimensions(size: Dictionary, terrain: Dictionary) -> Array:
	return terrain.get("size", size["size"])

func check_editor_default(editor, square: int, message: String):
	var size = editor.sizes[square]
	var terrain = editor.terrains[editor.preset_choice.index]
	check(terrain["name"] == size["default_terrain"], message + ": catalog default")
	var dims = terrain_dimensions(size, terrain)
	check(editor.size_note.text.contains("%d × %d × %d" % dims)
		and editor.size_note.text.contains("256") == (dims[1] == 256), message + ": default terrain extent note")

func check_stack(picker, message: String):
	var size = picker.sizes[picker._size.index]
	var terrain = picker.terrains[picker._terrain.index]
	check(selected(picker) == size["default_terrain"]
		and picker.world_dimensions() == terrain_dimensions(size, terrain), message + ": catalog default and its extent")
	var stack = index_named(picker.terrains, "name", "terrain-stack")
	check(stack >= 0, message + ": stack offered")
	picker._terrain.choose(stack)
	check(selected(picker) == "terrain-stack", message + ": stack selected")
	check(picker.world_dimensions() == [512, 256, 512], message + ": 256 rows")
	var spec = picker.spec()
	check(spec.get("size") == [512, 256, 512] and spec.get("terrain") == "terrain-stack", message + ": outgoing spec")
	var info = picker.shell.session.query("spec", spec)
	check(info is Dictionary and not info.has("error"), message + ": the real session accepts it")

func picker_transitions():
	var picker = load("res://ui/new_world.tscn").instantiate()
	picker.shell = Shell.new()
	root.add_child(picker)
	picker.set_process(false)
	picker.setup()
	picker._seed.text = "59"
	var square = index_named(picker.sizes, "id", "w512")
	check(square >= 0, "square is selectable")
	if square < 0:
		picker.free()
		return
	for next in picker.sizes.size():
		if next == square:
			continue
		var id = picker.sizes[next]["id"]
		picker._size.choose(square)
		check_stack(picker, "before " + id)
		var terrarium = index_named(picker.terrains, "name", "terrarium")
		check(terrarium >= 0, "Terrarium remains selectable")
		if terrarium < 0:
			continue
		picker._terrain.choose(terrarium)
		check(picker.world_dimensions() == [512, 128, 512], "Terrarium restores its own 128 rows")
		check(not picker.spec().has("terrain"), "Terrarium retains its config's own landform knobs")
		picker._size.choose(next)
		check(index_named(picker.terrains, "name", "terrain-stack") < 0, id + " never offers the stack")
		if picker.sizes[next].get("custom", false):
			for axis in 3:
				picker._dimension_inputs[axis].text = str([37, 128, 11][axis])
			check(picker.spec()["size"] == [37, 128, 11], "custom dimensions cannot inherit the stack's height")
		else:
			check(picker.world_dimensions() == picker.sizes[next]["size"], id + " has no stale stack extent")
		# The second transition starts with the stack selected, rather than Terrarium.
		picker._size.choose(square)
		check_stack(picker, "back from " + id)
		picker._size.choose(next)
		check(index_named(picker.terrains, "name", "terrain-stack") < 0, id + " drops a selected stack")
		picker._size.choose(square)
		check_stack(picker, "second return from " + id)
		picker._size.choose(next)
	picker.free()

func editor_transitions():
	var editor = load("res://ui/map_editor.tscn").instantiate()
	root.add_child(editor)
	var backend = Fake.new()
	editor.setup(backend, View.new())
	editor.set_process(false)
	var square = index_named(editor.sizes, "id", "w512")
	for next in editor.sizes.size():
		if next == square:
			continue
		for returning in [false, true]:
			editor.size_choice.choose(next)
			editor.size_choice.choose(square)
			check_editor_default(editor, square, "editor returns to the square")
			var terrarium = index_named(editor.terrains, "name", "terrarium")
			editor.preset_choice.choose(terrarium)
			check(not editor.size_note.text.contains("256"), "editor Terrarium note has no stale stack height")
			if returning:
				editor.preset_choice.choose(index_named(editor.terrains, "name", "terrain-stack"))
			editor.size_choice.choose(next)
			check(index_named(editor.terrains, "name", "terrain-stack") < 0, "editor excludes stack on " + editor.sizes[next]["id"])
			editor.size_choice.choose(square)
			check_editor_default(editor, square, "editor returns without a stale extent")
			for name in ["terrarium", "terrain-stack"]:
				editor.preset_choice.choose(index_named(editor.terrains, "name", name))
				var terrain = editor.terrains[editor.preset_choice.index]
				var dims = terrain_dimensions(editor.sizes[square], terrain)
				check(editor.size_note.text.contains("%d × %d × %d" % dims)
					and editor.size_note.text.contains("256") == (dims[1] == 256), "editor selected terrain extent note")
				# Inspect the actual Generate command, without the fake ever completing it.
				editor.seed.text = "59"
				backend.calls.clear()
				editor.generate()
				var sent = backend.calls.filter(func(c): return c["method"] == "generate")
				check(sent.size() == 1 and sent[0]["args"] == [{"size": editor.sizes[square]["id"], "preset": name, "seed": 59}], "editor Generate has no stale size or terrain")
				# End the fake Generate through the same Cancel action as the viewer.
				editor.cancel_operation()
				editor.refresh()
	editor.free()

func run():
	if not ClassDB.class_exists("CubariumSession"):
		check(false, "required CubariumSession extension is loaded")
	else:
		picker_transitions()
		editor_transitions()
	print("stack_picker_transitions_test: %d failure(s)" % failures)
	quit(1 if failures else 0)
