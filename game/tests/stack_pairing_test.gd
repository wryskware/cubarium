extends SceneTree
## Headless picker contract for the stacked masses (STACK-PICKER, Wrysk 2026-10-27: "yeah we
## should add it"): offered in New World and in Map Editor Generate only on the square world, at
## its own 32 m height on the square's torus. The default follows the loaded catalog.
## No terrain is drawn and no world renderer runs:
##   godot --headless --path game --script res://tests/stack_pairing_test.gd
## New World needs the Rust extension (the session's `presets` query); without it those checks
## print SKIP. Exits 0 only if every check passed.

const Fake := preload("res://tests/map_session_fake.gd")

class SessionDouble extends RefCounted:
	var real = ClassDB.instantiate("CubariumSession")
	var generated := []
	func query(name, args):
		return real.query(name, args)
	func map_list(path):
		return real.map_list(path)
	func candidates():
		return []
	func status():
		return real.status()
	func founding():
		return real.founding()
	func cancel():
		real.cancel()
	func generate_candidates(spec, count):
		generated.append({"spec": spec, "count": count})
		return ""

class ShellDouble extends RefCounted:
	var session := SessionDouble.new()
	func founding_estimate_s(_key):
		return 0.0
	func record_founding_s(_key, _elapsed):
		pass
	func found_candidate(_i, _dir := "", _spec := {}):
		return ""

class ViewDouble extends RefCounted:
	var frame_generation := 0
	var lighting_ready := true
	var free_camera := false
	func free_pick() -> Dictionary:
		return {}
	func set_focus(_p: Vector3) -> void:
		pass
	func set_free_camera(on: bool) -> void:
		free_camera = on
	func reset_framing() -> void:
		pass
	func capture(size: Vector2i) -> Image:
		return Image.create_empty(size.x, size.y, false, Image.FORMAT_RGBA8)

var failures := 0


func _initialize() -> void:
	run.call_deferred()


func check(ok: bool, what: String) -> void:
	print(("PASS " if ok else "FAIL ") + what)
	if not ok:
		failures += 1


func index_of(list: Array, key: String, value: String) -> int:
	for i in list.size():
		if list[i].get(key, "") == value:
			return i
	return -1


func names(list: Array) -> Array:
	return list.map(func(t): return t["name"])


func run() -> void:
	if ClassDB.class_exists("CubariumSession"):
		new_world()
	else:
		print("SKIP New World pairing (no CubariumSession extension)")
	map_editor()
	print("stack_pairing_test: %d failure(s)" % failures)
	quit(1 if failures > 0 else 0)


func new_world() -> void:
	var shell := ShellDouble.new()
	var picker = load("res://ui/new_world.tscn").instantiate()
	picker.shell = shell
	root.add_child(picker)
	picker.setup()
	var square := index_of(picker.sizes, "id", "w512")
	check(square >= 0, "New World offers the square world")
	# The size selects its catalog default at that terrain's own height.
	picker._size.choose(square)
	var t = picker._selected_entry(picker.terrains, picker._terrain)
	var size = picker.sizes[square]
	check(t != null and t["name"] == size["default_terrain"]
		and picker.world_dimensions() == t.get("size", size["size"]),
		"the square selects its catalog default at its own extent")
	var stack := index_of(picker.terrains, "name", "terrain-stack")
	check(stack >= 0, "the square offers the stacked masses")
	picker._terrain.choose(stack)
	t = picker._selected_entry(picker.terrains, picker._terrain)
	check(t != null and t["name"] == "terrain-stack" and t["label"] == "Stacked masses",
		"the stacked masses can be chosen (%s)" % [t])
	check(picker.world_dimensions() == [512, 256, 512], "the stacked square is 512 × 256 × 512 (%s)" % [picker.world_dimensions()])
	var spec: Dictionary = picker.spec()
	check(spec.get("terrain") == "terrain-stack" and spec.get("size") == [512, 256, 512]
		and spec["config"].ends_with("config/desktop/terrarium-512.toml"),
		"its spec names the preset at 32 m on the square's own config (%s)" % [spec])
	var info = shell.session.query("spec", spec)
	check(info is Dictionary and not info.has("error") and info.get("landform") != "terrarium",
		"the session parses the stacked square spec (%s)" % [info])
	check(not picker._water_box.visible, "no terrarium water slider for the stacked masses")
	check(picker.generate(1) == "" and shell.session.generated.size() == 1
		and shell.session.generated[0]["spec"]["size"] == [512, 256, 512], "Generate asks for the stacked square")
	# The terrarium square stays selectable at its own 16 m.
	var terrarium := index_of(picker.terrains, "name", "terrarium")
	picker._terrain.choose(terrarium)
	check(picker.world_dimensions() == [512, 128, 512] and not picker.spec().has("terrain"),
		"the terrarium square is still 512 × 128 × 512 on its own config")
	picker.select("w512", "terrarium")
	check(picker._selected_entry(picker.terrains, picker._terrain)["name"] == "terrarium",
		"select() can still name the terrarium square")
	# Every other size: the stacked masses are not offered at all.
	for i in picker.sizes.size():
		if picker.sizes[i]["id"] == "w512":
			continue
		picker._size.choose(i)
		check(not "terrain-stack" in names(picker.terrains) and "saved_maps" in names(picker.terrains),
			"%s does not offer the stacked masses" % picker.sizes[i]["id"])
	# Off the square and back: the catalog default, with the stacked masses still offered.
	picker._size.choose(square)
	t = picker._selected_entry(picker.terrains, picker._terrain)
	check(t["name"] == size["default_terrain"] and picker.world_dimensions() == t.get("size", size["size"])
		and "terrain-stack" in names(picker.terrains), "back on the square, the catalog default and stack are offered")
	picker.queue_free()


func map_editor() -> void:
	var editor = load("res://ui/map_editor.tscn").instantiate()
	root.add_child(editor)
	var backend = Fake.new()
	editor.maps_root = OS.get_cache_dir().path_join("cubarium-stack-pairing-maps")
	editor.setup(backend, ViewDouble.new())
	editor.set_process(false)
	check(editor.sizes[editor.size_choice.index]["id"] == "w512", "the Map Editor opens on the square world")
	var size = editor.sizes[editor.size_choice.index]
	var terrain = editor.terrains[editor.preset_choice.index]
	var dims: Array = terrain.get("size", size["size"])
	check(terrain["name"] == size["default_terrain"]
		and editor.size_note.text.contains("%d × %d × %d" % dims)
		and editor.size_note.text.contains("256") == (dims[1] == 256), "the editor selects its catalog default at its own extent")
	var stack := index_of(editor.terrains, "name", "terrain-stack")
	check(stack >= 0, "the editor offers the stacked masses on the square")
	editor.preset_choice.choose(stack)
	check(editor.size_note.text.contains("512 × 256 × 512"), "the size note says the stacked extent (%s)" % editor.size_note.text)
	editor.seed.text = "1"
	editor.generate()
	var sent: Dictionary = {}
	for c in backend.calls:
		if c["method"] == "generate":
			sent = c
	check(not sent.is_empty() and sent["args"] == [{"size": "w512", "preset": "terrain-stack", "seed": 1}],
		"Generate sends the square size and the stacked preset (%s)" % [sent.get("args")])
	# Generate intentionally disables the choices. Finish that fake operation before
	# exercising size transitions, as a viewer must; the pairing expectations stay the same.
	editor.cancel_operation()
	editor.refresh()
	check(not editor.size_choice.disabled, "the editor size arrows are available after Cancel")
	for i in editor.sizes.size():
		if editor.sizes[i]["id"] == "w512":
			continue
		editor.size_choice.choose(i)
		check(not "terrain-stack" in names(editor.terrains), "Map Editor %s does not offer the stacked masses" % editor.sizes[i]["id"])
	editor.queue_free()
