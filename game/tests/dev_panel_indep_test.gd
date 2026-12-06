extends SceneTree
## DEV-PANEL independent tests (TESTS-SHELL), written from the owner's need ("flip game
## settings and see the picture change live, without the Settings window covering it; hidden
## options that are not shown to players") and the panel's documented contract (the header of
## ui/dev/dev_panel.gd), not from the implementer's test. Every row is reached generically
## through `declare_rows()` (the panel's `rows`), so rows added later are covered too:
## - opening (and the readout refreshing while open) and closing change no setting: neither
##   the shell's settings file nor its settings in memory, and no renderer setter is called;
## - every Settings row changed in the panel is the value in force, is shown, and is written
##   to the shell's settings file; opening the Settings tab afterwards changes none of them;
## - no Dev row writes anything to the settings file or to the shell's settings in memory,
##   except the two switches the header names ([view] ray_queries, frame_handoff);
## - docked left or right, the open strip stays inside the window at 1280x720 and 2560x1440;
## - with it open, a click on one of its controls leaves the keyboard with the game: the
##   pause key still pauses and resumes;
## - an apostrophe typed into a text field (a save's name) is text: it does not toggle the panel.
##   godot --headless --path game --script res://tests/dev_panel_indep_test.gd -- DIR
## DIR: an empty scratch directory. Prints PASS/FAIL lines; exits 0 only if all passed.

const Main := preload("res://main.tscn")
## The implementer's doubles (an in-memory session and a renderer that records its calls).
const Doubles := preload("res://tests/dev_panel_test.gd")

## The two switches the panel's header says the settings file already holds.
const DEV_STORED := ["view/ray_queries", "view/frame_handoff"]

var failures := 0
var scratch := ""


## The implementer's renderer double with the Dev rows' renderer setters and getters added, so
## those rows are enabled and actually apply.
class FullRenderer extends Doubles.RendererDouble:
	var buildings := true

	func free_set_edges(value: String) -> String:
		calls.append(["free_set_edges", value])
		return ""

	func free_set_primary(value: String) -> String:
		calls.append(["free_set_primary", value])
		return ""

	func free_set_sync(value: bool) -> String:
		calls.append(["free_set_sync", value])
		return ""

	func set_buildings_enabled(on: bool) -> void:
		buildings = on
		calls.append(["set_buildings_enabled", on])

	func buildings_enabled() -> bool:
		return buildings


func _initialize() -> void:
	run.call_deferred()


func check(ok: bool, name: String) -> void:
	print(("PASS " if ok else "FAIL ") + name)
	if not ok:
		failures += 1


func frames(count: int) -> void:
	for i in count:
		await process_frame


func key(code: Key, unicode := 0) -> void:
	for down in [true, false]:
		var event := InputEventKey.new()
		event.keycode = code
		event.physical_keycode = code
		event.unicode = unicode if down else 0
		event.pressed = down
		root.push_input(event, true)


func click(at: Vector2) -> void:
	for down in [true, false]:
		var event := InputEventMouseButton.new()
		event.button_index = MOUSE_BUTTON_LEFT
		event.pressed = down
		event.position = at
		event.global_position = at
		root.push_input(event, true)


func settings_file() -> String:
	return FileAccess.get_file_as_string(scratch.path_join("settings.cfg"))


## A ConfigFile as "section/key" -> value.
static func flat(cfg: ConfigFile) -> Dictionary:
	var out := {}
	for s in cfg.get_sections():
		for k in cfg.get_section_keys(s):
			out["%s/%s" % [s, k]] = cfg.get_value(s, k)
	return out


static func file_flat(path: String) -> Dictionary:
	var cfg := ConfigFile.new()
	if cfg.load(path) != OK:
		return {}
	return flat(cfg)


## Keys whose value differs between two flattened files (added, removed or changed).
static func changed_keys(a: Dictionary, b: Dictionary) -> Array:
	var out := []
	for k in a:
		if not b.has(k) or not same(a[k], b[k]):
			out.append(k)
	for k in b:
		if not a.has(k):
			out.append(k)
	return out


static func same(a, b) -> bool:
	if typeof(a) in [TYPE_INT, TYPE_FLOAT] and typeof(b) in [TYPE_INT, TYPE_FLOAT]:
		return is_equal_approx(float(a), float(b))
	return typeof(a) == typeof(b) and a == b


## A value for `row` other than the one in force (null when the row offers none).
static func other_value(row: Dictionary, now):
	match row["type"]:
		"toggle":
			return not (now == true)
		"stops", "options":
			for o in row["options"]:
				if now == null or not same(o[0], now):
					return o[0]
		"slider":
			var r: Array = row["range"]
			return r[1] if now != null and same(now, r[0]) else r[0]
	return null


## Renderer calls that change something (its setters), as opposed to reads.
static func setter_calls(calls: Array) -> Array:
	return calls.filter(func(c): return str(c[0]).begins_with("set_") or str(c[0]).begins_with("free_set"))


func inside_of(node: Node, ancestor: Node) -> bool:
	return node != null and (node == ancestor or ancestor.is_ancestor_of(node))


func find_controls(node: Node, cls: String, out: Array) -> Array:
	if node.is_class(cls) and (node as Control).is_visible_in_tree():
		out.append(node)
	for child in node.get_children():
		find_controls(child, cls, out)
	return out


func run() -> void:
	var args := OS.get_cmdline_user_args()
	if args.is_empty():
		printerr("Provide an empty scratch directory")
		quit(1)
		return
	scratch = args[0]
	if FileAccess.file_exists(scratch.path_join("settings.cfg")):
		printerr("The test needs an unused scratch directory")
		quit(1)
		return
	DirAccess.make_dir_recursive_absolute(scratch.path_join("saves").path_join("First (autosave)"))
	root.size = Vector2i(1920, 1080)
	var main = Main.instantiate()
	main.autoload = false
	main.settings_path = scratch.path_join("settings.cfg")
	main.saves_root = scratch.path_join("saves")
	root.add_child(main)
	var session = Doubles.SessionDouble.new()
	main.session = session
	var renderer := FullRenderer.new()
	main.world_view.renderer = renderer
	main.world_view.attach(session)
	main.colony.setup(session, main.world_view)
	await frames(2)
	main.load_slot("First (autosave)")
	await frames(4)
	check(main.has_world() and not main.overlay_open(), "fixture: a world runs with nothing over it")
	var panel = main.dev_panel
	check(not panel.visible, "the panel is closed at start")
	var rows: Array = panel.rows
	var settings_rows := rows.filter(func(r): return r["section"] == "Settings")
	var dev_rows := rows.filter(func(r): return r["section"] == "Dev")
	check(not settings_rows.is_empty() and not dev_rows.is_empty(),
		"fixture: the panel declares Settings and Dev rows (%d, %d)" % [settings_rows.size(), dev_rows.size()])
	# One stored setting first, so the file exists and a write would show as a difference.
	main._on_scope_changed(true)

	# --- Opening changes no setting ---------------------------------------------------
	var file_before := settings_file()
	var memory_before := flat(main.settings)
	renderer.calls.clear()
	key(KEY_APOSTROPHE, 39)
	await frames(3)
	check(panel.is_visible_in_tree(), "the apostrophe opens it")
	# The open strip re-reads its rows on a timer: make that happen too.
	panel.refresh()
	panel._process(panel.READOUT_S + 0.1)
	await frames(2)
	check(settings_file() == file_before, "opening it writes nothing to the settings file")
	check(changed_keys(memory_before, flat(main.settings)).is_empty(),
		"opening it changes no setting in memory (%s)" % [changed_keys(memory_before, flat(main.settings))])
	check(setter_calls(renderer.calls).is_empty(), "opening it asks the renderer to change nothing (%s)" % [setter_calls(renderer.calls)])
	key(KEY_APOSTROPHE, 39)
	await frames(2)
	check(not panel.visible, "the apostrophe closes it")
	check(settings_file() == file_before and setter_calls(renderer.calls).is_empty(),
		"closing it changes nothing either (%s)" % [setter_calls(renderer.calls)])
	key(KEY_APOSTROPHE, 39)
	await frames(3)

	# --- Settings rows: in force, shown and stored --------------------------------------
	var chosen := {}
	var skipped := []
	for row in settings_rows:
		var name: String = row["name"]
		if row.has("enabled") and not row["enabled"].call():
			skipped.append(name)
			continue
		var now = row["get"].call()
		var want = other_value(row, now)
		var before := settings_file()
		panel.choose(name, want)
		await frames(1)
		var got = row["get"].call()
		var stored_now := settings_file()
		check(same(got, want) and same(panel.shown(name), want) and stored_now != before,
			"Settings row %s: %s -> %s is in force (%s), shown (%s) and stored (file changed %s)"
				% [name, now, want, got, panel.shown(name), stored_now != before])
		chosen[name] = want
	if not skipped.is_empty():
		print("note: Settings rows greyed at their turn and not changed: %s" % [skipped])
	var file_chosen := settings_file()
	main.open_settings()
	await frames(3)
	var reverted := []
	for name in chosen:
		var row = settings_rows.filter(func(r): return r["name"] == name)[0]
		if not same(row["get"].call(), chosen[name]) or not same(panel.shown(name), chosen[name]):
			reverted.append(name)
	check(reverted.is_empty() and settings_file() == file_chosen,
		"opening the Settings tab afterwards keeps every panel choice (changed: %s, file changed %s)"
			% [reverted, settings_file() != file_chosen])
	main.close_tabbed()
	await frames(2)

	# --- Dev rows store nothing -----------------------------------------------------------
	var applied := 0
	for row in dev_rows:
		var name: String = row["name"]
		var on: bool = row["enabled"].call() if row.has("enabled") else true
		var now = row["get"].call()
		var want = other_value(row, now)
		var file_was := file_flat(main.settings_path)
		var memory_was := flat(main.settings)
		panel.choose(name, want)
		await frames(1)
		if on and same(panel.shown(name), want):
			applied += 1
		var allowed := func(k): return not k in DEV_STORED
		var in_file := changed_keys(file_was, file_flat(main.settings_path)).filter(allowed)
		var in_memory := changed_keys(memory_was, flat(main.settings)).filter(allowed)
		check(in_file.is_empty() and in_memory.is_empty(),
			"Dev row %s (-> %s) stores nothing (file %s, memory %s)" % [name, want, in_file, in_memory])
	check(applied * 2 >= dev_rows.size(), "fixture: most Dev rows applied (%d of %d)" % [applied, dev_rows.size()])

	# --- Docked left and right at two window sizes ---------------------------------------
	for size in [Vector2i(1280, 720), Vector2i(2560, 1440)]:
		root.size = size
		await frames(3)
		for side in ["left", "right"]:
			panel.set_dock(side)
			panel.close()
			panel.open()
			await frames(3)
			var window := root.get_visible_rect()
			var rect: Rect2 = panel.get_global_rect()
			var on_side := rect.position.x < window.size.x * 0.5 if side == "left" else rect.end.x > window.size.x * 0.5
			check(rect.size.x > 0.0 and rect.size.y > 0.0 and window.encloses(rect) and on_side,
				"docked %s at %dx%d it stays inside the window (%s in %s)" % [side, size.x, size.y, rect, window])
	root.size = Vector2i(1920, 1080)
	panel.set_dock("right")
	await frames(3)

	# --- A click on the strip leaves the keyboard with the game ----------------------------
	var toggle: Control = null
	for row in rows:
		if row["type"] == "toggle" and (panel.control_of(row["name"]) as BaseButton).disabled == false:
			toggle = panel.control_of(row["name"])
			break
	check(toggle != null, "fixture: an enabled switch in the strip")
	if toggle != null:
		click(toggle.get_global_rect().get_center())
		await frames(2)
		var focus := root.gui_get_focus_owner()
		check(not inside_of(focus, panel), "a click on its switch takes no keyboard focus (%s)" % [focus])
		var paused: bool = main.player_paused
		key(KEY_P)
		await frames(2)
		check(main.player_paused != paused, "the game's pause key still works while it is open (paused %s)" % main.player_paused)
		key(KEY_P)
		await frames(2)
		check(main.player_paused == paused, "and again (paused %s)" % main.player_paused)
	panel.close()
	await frames(1)

	# --- An apostrophe typed into a save's name is text --------------------------------------
	main.slots.open("save")
	await frames(3)
	var fields := find_controls(main.slots, "LineEdit", []).filter(func(f): return f.editable)
	check(not fields.is_empty(), "fixture: the Save page has a name field")
	if not fields.is_empty():
		var field: LineEdit = fields[0]
		field.grab_focus()
		field.text = "Bob"
		field.caret_column = 3
		await frames(1)
		key(KEY_APOSTROPHE, 39)
		await frames(2)
		check(not panel.visible, "an apostrophe typed into the name does not open the panel")
		check(field.text == "Bob'", "and is typed into the name (%s)" % field.text)
		panel.open()
		field.grab_focus()
		await frames(1)
		key(KEY_APOSTROPHE, 39)
		await frames(2)
		check(panel.visible, "with the panel open, an apostrophe typed into the name does not close it")
		panel.close()

	main.world_view.renderer = null
	main.queue_free()
	await frames(2)
	print("dev_panel_indep_test: %d failure(s)" % failures)
	quit(1 if failures > 0 else 0)
