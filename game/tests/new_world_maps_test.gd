extends SceneTree
## Headless picker contract: real metadata and corrupt-map binding, no world renderer.

class SessionDouble extends RefCounted:
	var real = ClassDB.instantiate("CubariumSession")
	var generated := []
	var status_override := {}
	var founding_override := {}
	func query(name, args):
		return real.query(name, args)
	func map_list(path):
		return real.map_list(path)
	func candidates():
		return []
	func status():
		return real.status() if status_override.is_empty() else status_override
	func founding():
		return real.founding() if founding_override.is_empty() else founding_override
	func cancel():
		real.cancel()
	func generate_candidates(spec, count):
		generated.append({"spec": spec, "count": count})
		return ""

class ShellDouble extends RefCounted:
	var session := SessionDouble.new()
	var picks := []
	var home := ""
	var founded_count := 0
	func founding_estimate_s(_key):
		return 0.0
	func record_founding_s(_key, _elapsed):
		pass
	func found_candidate(i, dir := "", spec := {}):
		picks.append({"index": i, "dir": dir})
		return session.real.found_map_into(dir, spec, home) if dir != "" else ""
	func on_founded(_info):
		founded_count += 1

var failures := 0
var scratch := OS.get_cache_dir().path_join("cubarium-new-world-maps-test")


func _initialize() -> void:
	run.call_deferred()


func check(ok: bool, what: String) -> void:
	print(("PASS " if ok else "FAIL ") + what)
	if not ok:
		failures += 1


func reply(session, ticket: int) -> Dictionary:
	var end := Time.get_ticks_msec() + 60000
	while Time.get_ticks_msec() < end:
		var r: Dictionary = session.take_reply(ticket)
		if r.get("state") == "ready":
			return r.get("reply", {})
		await process_frame
	return {"error": "timed out"}


func run() -> void:
	clear(scratch)
	DirAccess.make_dir_recursive_absolute(scratch)
	var shell := ShellDouble.new()
	shell.home = scratch.path_join("world-home")
	var picker = load("res://ui/new_world.tscn").instantiate()
	picker.shell = shell
	picker.maps_root = scratch.path_join("maps")
	root.add_child(picker)
	picker.setup()
	picker.select("terrarium", "saved_maps")
	picker.open()
	check(picker._cards.is_empty() and picker._status.text.contains("No saved maps"), "empty source gives a plain notice")
	var fixed: Array = picker.sizes.filter(func(s): return not s.get("custom", false))
	fixed.sort_custom(func(a, b): return a["size"][0] * a["size"][1] * a["size"][2] < b["size"][0] * b["size"][1] * b["size"][2])
	var real = shell.session.real
	var made := await reply(real, real.map_blank({"size": fixed[0]["id"], "kind": "flat"}))
	check(made.get("ok") == true, "real session creates the map fixture")
	var image := Image.create_empty(64, 32, false, Image.FORMAT_RGBA8)
	image.fill(Color(0.2, 0.5, 0.3))
	var dir: String = picker.maps_root.path_join("directory-id")
	var saved := await reply(real, real.map_save(dir, "Named garden", image.save_png_to_buffer()))
	check(saved.get("ok") == true, "real session saves metadata and thumbnail")
	# Listing must succeed when the terrain cannot possibly be read.
	DirAccess.remove_absolute(dir.path_join("terrain.bin"))
	picker.list_maps()
	check(picker._cards.size() == 1 and picker._cards[0]["ready"], "saved source lists without terrain.bin")
	var card: Dictionary = picker._cards[0]
	check(card["root"].get_node("%Name").text == "Named garden" and card["map"]["dir"] == dir, "card keeps display name and directory separately")
	check(card.has("texture") and card["holder"].get_child_count() > 1, "card uses the saved thumbnail")
	check(card["summary"].text.contains(str(int(fixed[0]["size"][0]))), "card shows the saved dimensions")
	check(not picker._size.visible and not picker._water.visible and not picker._seed_box.visible
		and picker._size_note.text.contains("fixed by map"), "map fixes size, terrain, water, climate and seed")
	picker.open_large(0)
	check(picker.is_large_open() and picker._large_title.text == "Named garden", "saved thumbnail opens large by name")
	picker.close_large()
	picker._pick(0)
	check(shell.picks[-1]["dir"] == dir and picker.is_founding(), "Found starts the map binding by directory")
	var end := Time.get_ticks_msec() + 15000
	while picker.is_founding() and Time.get_ticks_msec() < end:
		await process_frame
	check(not picker.is_founding() and picker._status.text.contains("Named garden"), "corrupt terrain returns its named refusal to the picker")
	check(card["state"].text == "Refused" and card["summary"].text.contains("Named garden")
		and not real.status().get("running", false) and real.home() == "", "refusal stays on the card and founds no world")
	DirAccess.make_dir_recursive_absolute(picker.maps_root.path_join("Broken metadata"))
	picker.list_maps()
	check(picker._cards.any(func(c): return not c["ready"] and c["summary"].text.contains("Broken metadata")), "bad map.json is unavailable by name")
	# The loop publishes the new generation before its final running status. The
	# shell's initial autosave must not run in that interval.
	picker._founding = true
	picker._found_index = 0
	picker._found_generation = int(real.status()["generation"])
	shell.session.founding_override = {"state": "done"}
	shell.session.status_override = {"generation": picker._found_generation + 1, "running": false}
	picker._follow_founding()
	check(picker.is_founding() and shell.founded_count == 0, "new generation alone cannot trigger the initial autosave")
	shell.session.status_override["running"] = true
	picker._follow_founding()
	check(not picker.is_founding() and shell.founded_count == 1, "running status completes the handoff exactly once")
	shell.session.status_override.clear()
	shell.session.founding_override.clear()
	picker.select("terrarium", "terrarium")
	check(not picker.saved_maps() and picker._size.visible and picker._seed_box.visible, "switching back restores generated controls")
	picker._seed.text = "7"
	picker.generate(2)
	var request: Dictionary = shell.session.generated[-1]
	check(request["count"] == 2 and request["spec"]["seed"] == "7" and not request["spec"].has("map"), "generated source sends its original candidate spec")
	picker.select("terrarium", "terrarium")
	check(picker._cards.size() == 2 and picker._generating, "generated form choices preserve the existing candidate batch")
	picker._generating = false
	picker._clear_cards()
	var generated: Dictionary = picker._card(0, 2.0)
	generated["ready"] = true
	picker._cards.append(generated)
	picker._pick(0)
	check(shell.picks[-1] == {"index": 0, "dir": ""}, "generated Found still uses the candidate index")
	picker.cancel()
	picker.queue_free()
	await process_frame
	real.close()
	clear(scratch)
	print("NEW WORLD MAPS %s (%d failures)" % ["OK" if failures == 0 else "FAILED", failures])
	quit(0 if failures == 0 else 1)


func clear(path: String) -> void:
	if not DirAccess.dir_exists_absolute(path):
		return
	for name in DirAccess.get_directories_at(path):
		clear(path.path_join(name))
	for name in DirAccess.get_files_at(path):
		DirAccess.remove_absolute(path.path_join(name))
	DirAccess.remove_absolute(path)
