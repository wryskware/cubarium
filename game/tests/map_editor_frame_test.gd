extends SceneTree
## The map editor's frame cost (review 2026-11-26, findings 5 and 17), against the session
## double, with no world or renderer:
## - 5: a frame never makes the blocking reads (map_state, map_checks); while the sim's command
##   point holds the editor (the double's `busy`) the editor keeps its last state and reads the
##   writer's work once it is free; the check rows are fetched only while the Checks page shows,
##   and then only when what they report moved.
## - Follow-up: the top-down picture's heightmap read and the Life page's entries read never
##   wait either; a held read keeps what shows, and a heightmap read before the rebuild never
##   marks the picture as current, so a later read catches up.
## - 17: seen notices are retired, the unseen ones are bounded, and the count stays exact.
## Run: LIBGL_ALWAYS_SOFTWARE=1 godot --headless --path game --script res://tests/map_editor_frame_test.gd

const Fake := preload("res://tests/map_session_fake.gd")

class ViewDouble extends RefCounted:
	var frame_generation := 0
	var lighting_ready := true
	var tool = null
	var pick := {}
	func free_pick() -> Dictionary:
		return pick.duplicate()
	func set_focus(_p: Vector3) -> void:
		pass
	func set_free_camera(_on: bool) -> void:
		pass
	func reset_framing() -> void:
		pass

var failures := 0
var editor
var backend


func _initialize() -> void:
	run.call_deferred()


func check(ok: bool, what: String) -> void:
	print(("PASS " if ok else "FAIL ") + what)
	if not ok:
		failures += 1


func frames(n: int) -> void:
	for i in n:
		await process_frame


func reset_reads() -> void:
	for k in backend.reads:
		backend.reads[k] = 0


func run() -> void:
	root.size = Vector2i(1920, 1080)
	backend = Fake.new()
	editor = load("res://ui/map_editor.tscn").instantiate()
	root.add_child(editor)
	editor.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	editor.maps_root = "/tmp/map-editor-frame-test-maps"
	editor.setup(backend, ViewDouble.new())
	editor.open()
	editor.size_choice.index = 0
	editor.blank_button.pressed.emit()
	backend.complete()
	await frames(2)
	check(not editor._current_map().is_empty(), "a blank map is open")

	# Finding 5: the folded editor's frames.
	editor.toggle_panel()
	check(not editor.panel.visible, "the panel is folded")
	reset_reads()
	await frames(5)
	check(backend.reads["map_state"] == 0 and backend.reads["map_checks"] == 0,
		"a frame never makes a blocking read (%s)" % str(backend.reads))
	check(backend.reads["map_state_try"] >= 5, "every frame reads the state without waiting (%s)" % str(backend.reads))
	check(backend.reads["map_checks_try"] == 0, "the folded panel fetches no check rows (%s)" % str(backend.reads))

	# A held editor: the last state stands, and the writer's work shows once it is done.
	var label_before := str(editor.state.get("label", ""))
	backend.busy = true
	backend._state["label"] = "Writer was here"
	await frames(3)
	check(str(editor.state.get("label", "")) == label_before and not editor._current_map().is_empty(),
		"while the writer holds the editor, the frame keeps the last state (label %s)" % str(editor.state.get("label")))
	backend.busy = false
	await frames(1)
	check(editor.state.get("label") == "Writer was here", "the writer's work shows once it is done")

	# The Checks page: rows only when what they report moved.
	editor.toggle_panel()
	editor.show_tab("Checks")
	reset_reads()
	await frames(5)
	check(backend.reads["map_checks_try"] == 1 and backend.reads["map_checks"] == 0,
		"five quiet frames on Checks fetch the rows once (%s)" % str(backend.reads))
	editor.run_checks()
	await frames(3)
	check(backend.reads["map_checks_try"] == 2 and str(editor.checks.get("background", {}).get("state")) == "running",
		"a run moves the rows' rev and the next frame fetches them (%s)" % str(backend.reads))
	backend.busy = true
	backend.finish_checks()
	await frames(2)
	check(editor.check_rows.get_children().filter(func(c): return c is BaseButton).is_empty(),
		"while the editor is held the rows wait")
	backend.busy = false
	await frames(1)
	check(editor.check_rows.get_children().filter(func(c): return c is BaseButton).size() == 3,
		"the finished run's rows show once the editor is free")
	editor.show_tab("Terrain")
	reset_reads()
	await frames(3)
	check(backend.reads["map_checks_try"] == 0 and backend.reads["map_checks"] == 0,
		"another page fetches no check rows (%s)" % str(backend.reads))
	editor.show_tab("Checks")
	await frames(1)
	check(backend.reads["map_checks_try"] == 1, "returning to Checks fetches them again")

	# Follow-up: the top-down picture's heightmap read and the entries read never wait either.
	editor.show_tab("Terrain")
	editor.topdown_ms = 0
	editor.topdown_box.button_pressed = true
	await frames(2)
	var ramp: PackedByteArray = editor.topdown_image.get_data() if editor.topdown_image != null else PackedByteArray()
	check(editor.topdown.visible and not ramp.is_empty(), "the top-down picture shows")
	backend.held_reads = ["map_heightmap_try"]
	backend.heights_shape = "hills"
	backend._bump(["t"])
	reset_reads()
	await frames(3)
	check(backend.reads["map_heightmap"] == 0 and backend.reads["map_heightmap_try"] >= 1,
		"while the editor is held the top-down read never waits (%s)" % str(backend.reads))
	check(editor.topdown_image.get_data() == ramp, "while the editor is held the picture stands")
	backend.held_reads = []
	await frames(2)
	var hills: PackedByteArray = editor.topdown_image.get_data()
	check(hills != ramp, "once the editor is free the new picture shows with no further input")
	# A read that lands before the rebuild gets the old heightmap; a later read catches up.
	backend.heights_stale = true
	backend.heights_shape = "ramp"
	backend._bump(["t"])
	await frames(2)
	check(editor.topdown_image.get_data() == hills, "a heightmap that trails t shows what it holds")
	backend.heights_stale = false
	await frames(2)
	check(editor.topdown_image.get_data() == ramp, "the picture catches up once the rebuilt heightmap can be read")
	editor.topdown_box.button_pressed = false
	editor.show_tab("Life")
	await frames(2)
	var entry_rows := func(): return editor.entry_rows.get_children().filter(func(c): return c is BaseButton).size()
	check(entry_rows.call() == 0, "a blank map lists no entries")
	backend.held_reads = ["map_life_entries_try"]
	backend._new_entry("plant", "springturf", [1, 2, 3])
	backend._bump(["p"])
	backend._sync_life()
	reset_reads()
	await frames(3)
	check(backend.reads["map_life_entries"] == 0 and backend.reads["map_life_entries_try"] >= 1,
		"while the editor is held the entries read never waits (%s)" % str(backend.reads))
	check(entry_rows.call() == 0, "while the editor is held the rows shown stand")
	backend.held_reads = []
	await frames(2)
	check(entry_rows.call() == 1, "once the editor is free the new entry shows with no further input")

	# Finding 17: notices while folded.
	editor.show_tab("Terrain")
	editor.toggle_panel()
	var many: int = editor.NOTICE_KEEP + 5
	for i in many:
		editor.add_notice("Notice %d" % i)
	check(editor.unseen_notices() == many, "every unseen notice counts (%d of %d)" % [editor.unseen_notices(), many])
	check(editor.notices.size() <= editor.NOTICE_KEEP, "what is kept is bounded (%d)" % editor.notices.size())
	await frames(1)
	var errors: int = editor.check_errors()
	check(editor.notice_count.text.begins_with(str(many + errors) + " "),
		"the folded count shows them all, beside %d check error(s) (%s)" % [errors, editor.notice_count.text])
	editor.toggle_panel()
	await frames(1)
	check(editor.unseen_notices() == 0 and editor.notices.is_empty(), "opening the panel retires what it showed")
	check(editor.status_label.text.contains("Notice %d" % (many - 1)), "the newest notice is shown")
	editor.add_notice("Seen at once")
	check(editor.notices.is_empty() and editor.unseen_notices() == 0, "a notice while the panel is open is not kept")
	editor.toggle_panel()
	await frames(1)
	check(editor.notice_count.text.begins_with(str(editor.check_errors()) + " "),
		"seen notices never count again (%s)" % editor.notice_count.text)

	editor.leave()
	print("map editor frame: %d failure(s)" % failures)
	quit(1 if failures > 0 else 0)
