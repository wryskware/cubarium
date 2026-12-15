extends SceneTree
## DEV-PANEL: the dev panel through the real shell, Settings tab and WorldView, with an
## in-memory session and a renderer double (no graphics device):
## - the apostrophe opens it and closes it again;
## - open, it pauses nothing, is no overlay, adds no scrim (no new screen-sized control), is a
##   narrow strip, takes no keyboard focus, and the pointer reaches the world outside it and
##   not through it;
## - a Settings row changed in the panel goes through the shell's own Settings handler (the
##   renderer is asked, the shell's settings file stores it), and the Settings tab shows it
##   (opened afterwards, or at once while open); a change on the Settings tab shows in the panel;
## - a row that needs a restart is marked so.
##   godot --headless --path game --script res://tests/dev_panel_test.gd -- DIR
## DIR: an empty scratch directory.

const Main := preload("res://main.tscn")
var failures := 0
var scratch := ""


class SessionDouble:
	extends RefCounted
	var generation := 0
	var loaded_home := ""
	var pauses := 0
	var notices: Array[Dictionary] = []
	var save_notices: Array[Dictionary] = []

	func status() -> Dictionary:
		return {"running": generation > 0, "generation": generation}

	func home() -> String:
		return loaded_home

	func load_with_home(_slot: String, next_home: String) -> void:
		loaded_home = next_home
		generation += 1
		notices.append({"kind": "loaded"})

	func autosave() -> String:
		save_notices.append({"kind": "autosaved", "requested": true, "path": loaded_home})
		return ""

	func take_notices() -> Array:
		var result := notices.duplicate()
		notices.clear()
		return result

	func take_save_notices() -> Array:
		var result := save_notices.duplicate()
		save_notices.clear()
		return result

	func query(_kind: String, _args) -> Dictionary:
		return {"animals": []}

	func query_send(_kind: String, _args) -> int:
		return 0

	func take_reply(_ticket: int) -> Dictionary:
		return {"state": "ready", "reply": {"ready": false}}

	func pause() -> void:
		pauses += 1

	func resume() -> void:
		pass


## A running world's renderer: records what it is asked, answers what it was last told.
class RendererDouble:
	extends RefCounted
	var live: SessionDouble
	var generation_drawn := -1
	var free := false
	var locked := false
	var calls: Array = []
	var motion := {"movement": "smooth", "subpixel": true}
	var sun := "map"
	var aa := "smooth"
	var scale := 100
	var vines := true
	var counted := 0
	## DEV-ROWS: the presentation options, as a config gives them (the double's own values,
	## not the defaults: the panel must show what the renderer says, whatever it is).
	var options := {"render.rock_look": "slate", "render.rock_strata": "none", "render.rock.cap": 0.4,
		"render.rock.grain": 0.28, "render.rock.flecks": 0.125, "render.rock.strata": 0.5,
		"render.meadow.strength_calm": 0.4, "render.meadow.strength_breezy": 1.0,
		"render.meadow.strength_lively": 2.0, "render.meadow.sheen": 0.8, "render.meadow.cover_looks": true,
		"light.torus_haze_enabled": true, "light.torus_haze_start_worlds": 1.25, "light.horizon": "curve",
		"light.horizon_distance_m": 96.0, "drape.cords": false,
		"render.fine.colonist_bodies": true, "sensor.nearby": false,
		"sensor.palette": "cyber", "sensor.through_ground": false}
	var cap := 60.0
	var buildings := true
	var hdr := {"enabled": false, "paper_white_nits": 200.0, "peak_nits": 1000.0}

	func attach(session: SessionDouble) -> void:
		live = session

	func detach() -> void:
		live = null

	func take_frame():
		var generation := live.generation if live != null else 0
		if generation == 0 or generation_drawn == generation:
			return null
		generation_drawn = generation
		return {"width": 2, "height": 2, "rgba": PackedByteArray([0, 0, 0, 255,
			0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255]),
			"view_x": 0, "generation": generation, "tick": 0, "free": free}

	func set_still_lighting(_tier: String) -> String:
		return ""

	func set_core_only(_on: bool) -> void:
		pass

	func free_only() -> bool:
		return false

	func set_free(on: bool) -> void:
		free = on

	func free_set_locked(on: bool) -> void:
		locked = on
		calls.append(["free_set_locked", on])

	func free_set_size(_size: Vector2i) -> void:
		pass

	func free_set_pointer(_at: Vector2, _radius: float) -> void:
		pass

	func free_set_stream(value: String) -> void:
		calls.append(["free_set_stream", value])

	func free_set_water(value: String) -> String:
		calls.append(["free_set_water", value])
		return ""

	func free_camera() -> Dictionary:
		return {"locked": locked, "side": 0, "top": false}

	func free_follow(_id: int) -> void:
		pass

	func free_reset() -> void:
		pass

	func free_pan_begin(_at: Vector2) -> void:
		pass

	func free_pan_to(_at: Vector2) -> void:
		pass

	func free_pan_end() -> void:
		pass

	func free_orbit(_yaw: float, _pitch: float) -> void:
		pass

	func free_pan_views(_right: float, _forward: float) -> void:
		pass

	func free_pick() -> Dictionary:
		return {"animal": -1}

	func set_camera(_zoom: float, _center: Vector2, _size: Vector2i) -> void:
		pass

	func pick(_x: int, _y: int, _radius: float) -> int:
		return -1

	func set_animal_motion(movement: String, subpixel: bool, _startup := false) -> String:
		motion = {"movement": movement, "subpixel": subpixel}
		calls.append(["set_animal_motion", movement, subpixel])
		return ""

	func animal_motion() -> Dictionary:
		return motion

	func set_particle_level(level: String) -> String:
		calls.append(["set_particle_level", level])
		return ""

	func particle_level() -> String:
		return "off"

	func set_fine_enabled(on: bool) -> void:
		calls.append(["set_fine_enabled", on])

	func fine_enabled() -> bool:
		return false

	func set_fine_detail(detail: String) -> void:
		calls.append(["set_fine_detail", detail])

	func fine_detail() -> String:
		return "normal"

	func set_fine_animal_draw(draw: String) -> void:
		calls.append(["set_fine_animal_draw", draw])

	func fine_animal_draw() -> String:
		return "skin"

	func set_sun_shadows(choice: String) -> void:
		sun = choice
		calls.append(["set_sun_shadows", choice])

	func sun_shadows() -> String:
		return sun

	func set_antialiasing(choice: String) -> void:
		aa = choice
		calls.append(["set_antialiasing", choice])

	func antialiasing() -> String:
		return aa

	func set_render_scale(percent: int) -> void:
		scale = percent
		calls.append(["set_render_scale", percent])

	func render_scale() -> int:
		return scale

	func set_vine_fine(on: bool) -> void:
		vines = on
		calls.append(["set_vine_fine", on])

	func vine_fine() -> bool:
		return vines

	func set_plan_view(_on: bool) -> void:
		pass

	func set_render_option(key: String, value) -> String:
		calls.append(["set_render_option", key, value])
		if not options.has(key):
			return "the presentation config has no option \"%s\"" % key
		options[key] = value
		return ""

	func render_option(key: String):
		return options.get(key)

	func set_frame_cap(fps: float) -> void:
		cap = fps
		calls.append(["set_frame_cap", fps])

	func frame_cap() -> float:
		return cap

	func free_set_edges(value: String) -> String:
		calls.append(["free_set_edges", value])
		return ""

	func free_set_primary(value: String) -> String:
		calls.append(["free_set_primary", value])
		return ""

	func free_set_sync(value: bool) -> void:
		calls.append(["free_set_sync", value])

	func set_buildings_enabled(on: bool) -> void:
		buildings = on
		calls.append(["set_buildings_enabled", on])

	func buildings_enabled() -> bool:
		return buildings

	func set_hdr_output(enabled: bool, paper_white_nits: float, peak_nits: float) -> void:
		hdr = {"enabled": enabled, "paper_white_nits": paper_white_nits, "peak_nits": peak_nits}
		calls.append(["set_hdr_output", enabled, paper_white_nits, peak_nits])

	func hdr_output() -> Dictionary:
		return hdr.duplicate()

	func stats() -> Dictionary:
		counted += 1
		return {"free_frames": counted * 30, "frames": counted * 30, "gpu_ms": counted * 30 * 4.0}


func _initialize() -> void:
	run.call_deferred()


func check(ok: bool, name: String) -> void:
	print(("PASS " if ok else "FAIL ") + name)
	if not ok:
		failures += 1


func frames(count: int) -> void:
	for i in count:
		await process_frame


func tap(key: Key) -> void:
	for down in [true, false]:
		var event := InputEventKey.new()
		event.keycode = key
		event.physical_keycode = key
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


func stored(key: String) -> Variant:
	var f := ConfigFile.new()
	if f.load(scratch.path_join("settings.cfg")) != OK or not f.has_section_key("view", key):
		return null
	return f.get_value("view", key)


## Every visible control that covers at least half the screen: a scrim or a screen would.
func big_controls(node: Node, out: Array) -> Array:
	var screen := Vector2(root.size)
	if node is Control and (node as Control).is_visible_in_tree():
		var r := (node as Control).get_global_rect()
		if r.size.x * r.size.y >= 0.5 * screen.x * screen.y:
			out.append(node)
	for child in node.get_children():
		big_controls(child, out)
	return out


## A value for `row` other than `now`: another option, the other side of a switch, or a
## slider's other end.
func _another(row: Dictionary, now):
	match row["type"]:
		"toggle":
			return not bool(now)
		"stops", "options":
			for o in row["options"]:
				if not _same(o[0], now):
					return o[0]
		"slider":
			var r: Array = row["range"]
			return r[0] if now != null and float(now) > (r[0] + r[1]) / 2.0 else r[1]
	return null


func _same(a, b) -> bool:
	if typeof(a) in [TYPE_INT, TYPE_FLOAT] and typeof(b) in [TYPE_INT, TYPE_FLOAT]:
		return is_equal_approx(float(a), float(b))
	return typeof(a) == typeof(b) and a == b


func all_controls(node: Node, out: Array) -> Array:
	if node is Control:
		out.append(node)
	for child in node.get_children():
		all_controls(child, out)
	return out


func visible_rows(panel) -> Array:
	return panel.rows.filter(func(r): return panel.control_of(r.name).is_visible_in_tree()).map(func(r): return r.name)


func rebuild_panel(main):
	main.dev_panel.free()
	main.settings = ConfigFile.new()
	check(main.settings.load(main.settings_path) == OK, "the shell can reload the scratch settings")
	main.dev_panel = main.DevPanel.new()
	main.dev_panel.shell = main
	main.ui.add_child(main.dev_panel)
	main.dev_panel.open()
	return main.dev_panel


func check_layout(main) -> void:
	var panel = main.dev_panel
	var defaults := ["Dot font", "Full weather", "Sensor: nearby animals"]
	var lines := defaults.map(func(n): return panel.control_of(n).get_parent())
	check(visible_rows(panel) == defaults and panel._pinned.get_children() == lines,
		"only the three default pins show at first, in declaration order")
	var missing := []
	for row in panel.rows:
		var control: Control = panel.control_of(row.name)
		if control == null or not control.is_inside_tree() or not panel._controls[row.name].pin is Button:
			missing.append(row.name)
	check(missing.is_empty() and panel._controls.size() == panel.rows.size(),
		"every row has a control and a pin, including folded rows (missing %s)" % [missing])
	var settings: Dictionary = panel._groups.Settings
	var movement: Control = panel.control_of("Movement")
	var line := movement.get_parent()
	var pin: Button = panel._controls.Movement.pin
	var folded_height: float = panel.size.y
	check(settings.count.text == "(12)" and not movement.is_visible_in_tree(), "Settings starts folded with its count")
	click(settings.header.get_global_rect().get_center())
	await frames(3)
	check(movement.is_visible_in_tree() and settings.count.text == "" and panel.size.y > folded_height,
		"clicking the header unfolds Settings and grows the strip")
	click(pin.get_global_rect().get_center())
	await frames(3)
	check(panel._pinned.get_child(0) == line and panel.control_of("Movement") == movement
		and settings.body.get_child_count() == 11, "pinning moves the same control ahead of later pins")
	click(settings.header.get_global_rect().get_center())
	await frames(3)
	check(movement.is_visible_in_tree() and settings.count.text == "(11)",
		"a pinned row stays visible and is excluded from the folded count")
	click(settings.header.get_global_rect().get_center())
	await frames(3)
	click(pin.get_global_rect().get_center())
	await frames(3)
	check(settings.body.get_child(0) == line and panel._pinned.get_child_count() == defaults.size(),
		"unpinning returns the row to its declared place")
	click(settings.header.get_global_rect().get_center())
	await frames(3)
	check(visible_rows(panel) == defaults and panel.size.y == folded_height, "folding hides the rows and shrinks the strip")
	check(root.gui_get_focus_owner() == null, "pin and disclosure clicks leave the keyboard free")

	var water: Dictionary = panel._groups["Water and edges"]
	click(water.header.get_global_rect().get_center())
	await frames(3)
	click(panel._controls.Edges.pin.get_global_rect().get_center())
	await frames(3)
	panel = rebuild_panel(main)
	await frames(3)
	check(panel._pinned.get_child(2) == panel.control_of("Edges").get_parent()
		and panel.control_of("Water look").is_visible_in_tree() and not panel.control_of("Movement").is_visible_in_tree(),
		"the file restores pins in declaration order and only the unfolded groups")
	for n in defaults + ["Edges"]:
		click(panel._controls[n].pin.get_global_rect().get_center())
		await frames(2)
	panel = rebuild_panel(main)
	await frames(3)
	check(panel._pin_hint.is_visible_in_tree() and panel._pinned.get_child_count() == 0
		and visible_rows(panel) == ["Falling water", "Water look", "Edges"],
		"an explicitly empty pin list survives a rebuild and shows the hint")
	main.settings.set_value("dev_panel", "pins", ["Removed", "Movement"])
	main.settings.set_value("dev_panel", "unfolded", ["Old group", "Rock"])
	main.settings.save(main.settings_path)
	panel = rebuild_panel(main)
	await frames(3)
	check(panel._pinned.get_child_count() == 1 and panel.control_of("Movement").is_visible_in_tree()
		and panel.control_of("Rock look").is_visible_in_tree() and not panel.control_of("Edges").is_visible_in_tree(),
		"unknown rows and groups are ignored alongside known ones")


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
	var session := SessionDouble.new()
	main.session = session
	var renderer := RendererDouble.new()
	main.world_view.renderer = renderer
	main.world_view.attach(session)
	main.colony.setup(session, main.world_view)
	await frames(2)
	main.load_slot("First (autosave)")
	await frames(4)
	check(main.has_world() and not main.overlay_open(), "a world runs with nothing over it")
	var panel = main.dev_panel

	# --- The key, and what open does not do --------------------------------------------
	var big_before := big_controls(main.ui, [])
	var paused_before: bool = main.player_paused
	var pauses_before := session.pauses
	check(not panel.visible, "the panel starts closed")
	renderer.calls.clear()
	tap(KEY_APOSTROPHE)
	await frames(3)
	check(panel.is_visible_in_tree(), "the apostrophe opens the panel")
	var options_before: Dictionary = renderer.options.duplicate()
	var sets := renderer.calls.filter(func(c): return c[0] in ["set_render_option", "set_frame_cap",
		"free_set_edges", "free_set_primary", "free_set_sync", "set_buildings_enabled", "free_set_water", "free_set_stream"])
	check(sets.is_empty() and renderer.cap == 60.0, "opening the panel sets no Dev option (%s)" % [sets])
	var dev_shown := {}
	for row in panel.rows.filter(func(r): return r.has("key")):
		dev_shown[row["key"]] = panel.shown(row["name"])
	var mismatched := []
	for key in dev_shown:
		var want = renderer.options[key]
		var got = dev_shown[key]
		var near: bool = got == want if typeof(want) in [TYPE_BOOL, TYPE_STRING] else absf(float(got) - float(want)) <= 0.051
		if not near:
			mismatched.append([key, want, got])
	check(not dev_shown.is_empty() and mismatched.is_empty(),
		"the option rows show the renderer's values, not their own (%d rows, mismatched %s)" % [dev_shown.size(), mismatched])
	check(panel.shown("Frame cap") == 60.0, "and the frame cap the renderer reports (%s)" % [panel.shown("Frame cap")])
	check(main.player_paused == paused_before and session.pauses == pauses_before,
		"opening it pauses nothing (paused %s, pause calls %d)" % [main.player_paused, session.pauses - pauses_before])
	check(not main.overlay_open() and main.world_view.input_enabled,
		"it is no overlay: the world keeps its input (overlay %s, input %s)" % [main.overlay_open(), main.world_view.input_enabled])
	var big_after := big_controls(main.ui, [])
	check(big_after == big_before, "no scrim or screen-sized control appears (%d before, %d after)" % [big_before.size(), big_after.size()])
	var rect: Rect2 = panel.get_global_rect()
	var screen := Rect2(Vector2.ZERO, Vector2(root.size))
	check(rect.size.x > 0.0 and rect.size.x <= 0.25 * screen.size.x and screen.encloses(rect),
		"a narrow strip inside the screen (%s)" % rect)
	check(rect.end.x > screen.size.x - 40.0, "docked on the right edge (%s)" % rect)
	var focusable := all_controls(panel, []).filter(func(c: Control): return c.focus_mode != Control.FOCUS_NONE)
	check(focusable.is_empty(), "nothing in it takes the keyboard focus (%s)" % [focusable])

	await check_layout(main)
	panel = main.dev_panel
	rect = panel.get_global_rect()

	# The pointer reaches the world round the panel, and not through it.
	var world_events := [0]
	var count := func(e: InputEvent):
		if e is InputEventMouseButton:
			world_events[0] += 1
	main.world_view.gui_input.connect(count)
	click(Vector2(screen.size.x * 0.3, screen.size.y * 0.5))
	await frames(2)
	check(world_events[0] == 2, "a click beside the panel reaches the world (%d events)" % world_events[0])
	world_events[0] = 0
	click(rect.get_center())
	await frames(2)
	check(world_events[0] == 0, "a click on the panel does not (%d events)" % world_events[0])
	main.world_view.gui_input.disconnect(count)

	# --- One path with the Settings tab ------------------------------------------------
	var handlers := {}
	for s in main.settings_page.get_signal_list():
		for c in main.settings_page.get_signal_connection_list(s["name"]):
			var callable: Callable = c["callable"]
			if callable.get_object() == main:
				handlers[callable.get_method()] = s["name"]
	var direct := 0
	var strays := []
	for row in panel.rows:
		if row["section"] != "Settings":
			continue
		var set: Callable = row["set"]
		if set.get_object() == main:
			direct += 1
			if not handlers.has(set.get_method()):
				strays.append(row["name"])
	check(direct >= 9 and strays.is_empty(),
		"Settings rows call the handlers the Settings tab's signals reach (%d direct, strays %s)" % [direct, strays])
	var names: Array = panel.rows.filter(func(r): return r["section"] == "Settings").map(func(r): return r["name"])
	check(names == ["Movement", "Subpixel", "Zoom scope", "Particle effects", "Fine models", "Fine detail",
		"Animal style", "Sun shadows", "Antialiasing", "Render scale", "Latticevine", "Fixed Camera"],
		"every Settings tab row is mirrored, in its order (%s)" % [names])

	renderer.calls.clear()
	panel.choose("Sun shadows", "traced")
	check(renderer.calls.has(["set_sun_shadows", "traced"]) and stored("sun_shadows") == "traced",
		"Sun shadows from the panel: the renderer is asked and the choice stored (%s, %s)" % [renderer.calls, stored("sun_shadows")])
	panel.choose("Zoom scope", false)
	check(main.world_view.scope_enabled == false and stored("zoom_scope") == false,
		"Zoom scope from the panel: off in the view and stored (%s)" % [stored("zoom_scope")])
	panel.choose("Movement", "stepped")
	check(renderer.motion["movement"] == "stepped" and panel.control_of("Subpixel").disabled,
		"Movement from the panel: stepped drawn, Subpixel greyed (%s)" % [renderer.motion])

	main.open_settings()
	await frames(2)
	var page = main.settings_page
	check(page.get_node("%SunShadows").index == 1, "the Settings tab opened afterwards shows Traced")
	check(not page.get_node("%ZoomScope").button_pressed, "and Zoom scope off")
	check(page.movement == "stepped" and page.get_node("%Movement").index == 1, "and Movement Stepped")
	check(panel.is_visible_in_tree(), "the panel stays open over the Settings tab")

	panel.choose("Antialiasing", "four_samples")
	check(page.get_node("%Antialiasing").index == 2 and not page.get_node("%RenderScale").disabled,
		"a panel change shows at once on the open Settings tab (4 samples, Render scale still offered)")
	check(stored("antialiasing") == "four_samples", "and is stored (%s)" % [stored("antialiasing")])

	page.get_node("%Particles").choose(2)
	check(panel.shown("Particle effects") == "medium" and stored("particles") == "medium",
		"a Settings tab change shows in the panel (%s)" % [panel.shown("Particle effects")])
	page.get_node("%SunShadows").choose(0)
	check(panel.shown("Sun shadows") == "map", "and back (%s)" % [panel.shown("Sun shadows")])
	main.close_tabbed()
	await frames(2)

	# --- Dev rows ------------------------------------------------------------------------
	check(panel.shown("Water look") == null, "a Dev row with no getter shows no choice until one is made")
	panel.choose("Water look", "calm")
	check(renderer.calls.has(["free_set_water", "calm"]) and panel.shown("Water look") == "calm",
		"a Dev row applies live and then shows its choice")
	check(stored("water") == null, "and stores nothing in the shell's settings file")
	var mark := false
	for child in panel.control_of("GPU frame handoff").get_parent().get_children():
		if child is Label and child.text == "restart":
			mark = true
	check(mark, "a row that needs a restart is marked so")

	# --- DEV-ROWS: every Dev row ------------------------------------------------------------
	var dev_rows: Array = panel.rows.filter(func(r): return r["section"] == "Dev")
	var no_pair := []
	for row in dev_rows:
		if not (row.has("get") and row.has("set") and row["get"] is Callable and row["set"] is Callable):
			no_pair.append(row["name"])
	check(no_pair.is_empty(), "every Dev row has a getter and a setter (%d rows, missing %s)" % [dev_rows.size(), no_pair])
	var greyed := dev_rows.filter(func(r): return r.has("enabled") and not r["enabled"].call()).map(func(r): return r["name"])
	check(greyed.is_empty(), "every Dev row is live with a renderer that has its setter (greyed %s)" % [greyed])
	var unreached := []
	var unshown := []
	for row in dev_rows:
		if row["name"] in ["Ray queries", "GPU frame handoff", "Dot font"]:
			continue  # stored in the shell's settings file, checked by DEV-PANEL's own rows
		var now = panel.shown(row["name"])
		var next = _another(row, now)
		renderer.calls.clear()
		panel.choose(row["name"], next)
		var reached: bool = not renderer.calls.is_empty()
		if row["name"] == "Falling water":
			reached = main.world_view.free_stream == next  # the view's, sent on when its free camera is on
		if row["name"] == "Full weather":
			reached = main.top_bar.full_weather == next  # TOP-BAR: the shell's top bar's, no renderer's
		if row.has("key"):
			reached = renderer.calls.size() == 1 and renderer.calls[0][0] == "set_render_option" \
				and renderer.calls[0][1] == row["key"] and _same(renderer.calls[0][2], next)
		if not reached:
			unreached.append([row["name"], next, renderer.calls.duplicate()])
		if not _same(panel.shown(row["name"]), next):
			unshown.append([row["name"], next, panel.shown(row["name"])])
	check(unreached.is_empty(), "each Dev row's change reaches the renderer, with its key and value (%s)" % [unreached])
	check(unshown.is_empty(), "and the row shows the value set (%s)" % [unshown])
	check(renderer.options["render.rock_look"] != options_before["render.rock_look"]
		and renderer.cap != 60.0, "the renderer holds the new rock look and frame cap (%s, %s)" % [renderer.options["render.rock_look"], renderer.cap])
	var groups := {}
	for row in dev_rows:
		groups[row.get("group", "")] = true
	var subs := all_controls(panel, []).filter(func(c): return c is Label and groups.has(c.text) and c.text != "")
	check(subs.size() == groups.size() - (1 if groups.has("") else 0),
		"the Dev rows sit under sub-headers (%s)" % [subs.map(func(c): return c.text)])
	renderer.calls.clear()
	renderer.options["render.rock_look"] = "today"
	panel.refresh()
	check(panel.shown("Rock look") == "today" and renderer.calls.is_empty(),
		"a refresh shows the renderer's value again and sets nothing")
	var refused_before: Dictionary = panel.dev_values.duplicate()
	renderer.options.erase("drape.cords")
	panel.choose("Drape cords", not bool(refused_before.get("Drape cords")))
	check(panel.dev_values.get("Drape cords") == refused_before.get("Drape cords"),
		"a value the renderer refuses is not remembered")
	check(stored("rock_look") == null and stored("drape.cords") == null, "and the option rows store nothing in the shell's settings file")

	# --- Closing -------------------------------------------------------------------------
	tap(KEY_APOSTROPHE)
	await frames(2)
	check(not panel.visible, "the apostrophe closes it again")
	check(main.player_paused == paused_before and not main.overlay_open(), "and nothing is left paused or over the world")

	main.world_view.renderer = null
	main.queue_free()
	await frames(2)
	print("dev_panel_test: %d failure(s)" % failures)
	quit(1 if failures > 0 else 0)
