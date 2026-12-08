extends SceneTree
## TOP-BAR: the shell's top bar, its speed buttons, the dev panel's simulation readout and its
## Full weather row, through the real shell (main.tscn) with an in-memory session and the dev
## panel test's renderer double (no graphics device):
## - a world with no colonists shows the bar (one bar in the whole UI, none in the colony HUD)
##   with the day and the time; colony mode keeps that one bar and lays the HUD's rail under it;
## - a speed button, clicked, sets the session's speed and resumes, and the bar lights it; Pause
##   pauses and resumes; P still pauses, and the bar follows it; the paused badge stays hidden
##   while the bar shows Paused;
## - a click on the bar does not reach the world, and one beside it does;
## - the menu (a screen over the world) and the colony's plan view hide the bar;
## - the dev panel's Full weather row exists, is off at first and puts the season and the weather
##   on the bar's second line; off again, the line goes; the player's bar shows neither;
## - the dev panel reads the ticks a second, the target and the milliseconds a tick from the
##   session's tick costs.
##   godot --headless --path game --script res://tests/top_bar_test.gd -- DIR
## DIR: an empty scratch directory.

const Main := preload("res://main.tscn")
const RendererDouble := preload("res://tests/dev_panel_test.gd").RendererDouble
var failures := 0
var scratch := ""


## The dev panel test's session, with a clock, a pause and a speed, colonists on demand and the
## loop's tick costs.
class Session extends "res://tests/dev_panel_test.gd".SessionDouble:
	var paused := false
	var speed := 1.0
	var colonists := 0
	var stepped := 0
	var step_ns := 0
	var worst_ms := 0.0

	func status() -> Dictionary:
		return {"running": generation > 0, "generation": generation, "paused": paused, "speed": speed,
			"view_held": false}

	func pause() -> void:
		pauses += 1
		paused = true

	func resume() -> void:
		paused = false

	func set_speed(x: float) -> void:
		speed = x

	func query(kind: String, _args) -> Dictionary:
		match kind:
			"clock":
				# 06:24 on day 3; a quarter into a 40-day year; 2.5 days into the second wet spell,
				# 12 days long.
				return {"day": 3, "hour": 6.4, "year": {"number": 0, "phase": 0.25}, "year_days": 40.0,
					"dry_season": false, "season": {"state": "wet", "cycle": 1, "days_in": 2.5, "days_long": 12.0}}
			"environment":
				return {"rain": "shower", "rain_mm_per_h": 2.5, "temperature_c": 24.3, "rh": 0.876,
					"cloud_cover": 0.5, "fog": 0.1, "front_depth_c": null}
			"populations":
				return {"animals": [{"species": "colonist", "alive": colonists}]}
		return {"animals": []}

	func tick_costs() -> Dictionary:
		var w := worst_ms
		worst_ms = 0.0
		return {"stepped": stepped, "step_ns": step_ns, "worst_ms": w}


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


func named(node: Node, name: String, out: Array) -> Array:
	if node.name == name:
		out.append(node)
	for c in node.get_children():
		named(c, name, out)
	return out


## Which buttons are lit, as Pause and the speeds' words ("pause", "1", "2", "3").
func lit(bar) -> Array:
	var out := []
	var b: Array = bar.buttons()
	for i in b.size():
		if b[i].button_pressed:
			out.append("pause" if i == 0 else str(int(bar.SPEEDS[i - 1])))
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
	var session := Session.new()
	main.session = session
	main.top_bar.setup(session, main)
	var renderer := RendererDouble.new()
	main.world_view.renderer = renderer
	main.world_view.attach(session)
	main.colony.setup(session, main.world_view)
	await frames(2)
	main.load_slot("First (autosave)")
	await frames(4)
	if main.menu.visible:
		main.close_menu()
	await frames(2)
	check(main.has_world() and not main.overlay_open(), "fixture: a world runs with nothing over it")
	var bar = main.top_bar

	# --- A world with no colonists ------------------------------------------------------
	main._colony_check = 99.0
	await frames(2)
	check(not main.colony.active, "fixture: no colonists, no colony mode")
	check(bar.is_visible_in_tree(), "the bar shows over a world with no colonists")
	check(named(main.ui, "TopBar", []).size() == 1 and main.colony.get_node_or_null("Clock") == null,
		"one bar in the whole UI, and no clock frame in the colony HUD")
	var row: Node = bar.get_node("Margin/Lines/Row")
	check((row.get_node("Day") as Label).text == "Day 3" and (row.get_node("Time") as Label).text == "06:24",
		"the day and the time from the clock (%s, %s)" % [(row.get_node("Day") as Label).text, (row.get_node("Time") as Label).text])
	check(not bar.get_node("Margin/Lines/Weather").visible and bar.weather_text == "",
		"the player's bar shows no season and no weather")
	var r: Rect2 = bar.get_global_rect()
	var screen := Rect2(Vector2.ZERO, Vector2(root.size))
	check(screen.encloses(r) and r.end.x > screen.size.x - 60.0 and r.position.y < 60.0,
		"top right, inside the screen (%s)" % r)
	check(lit(bar) == ["1"] and not row.get_node("Paused").visible, "1× lit at first, not paused (%s)" % [lit(bar)])

	# --- The speed buttons ----------------------------------------------------------------
	var b: Array = bar.buttons()
	check(b.size() == 1 + bar.SPEEDS.size(), "Pause and one button a speed (%d)" % b.size())
	click(b[2].get_global_rect().get_center())
	await frames(2)
	check(is_equal_approx(session.speed, bar.SPEEDS[1]) and not session.paused and lit(bar) == [str(int(bar.SPEEDS[1]))],
		"a speed button sets the session's speed and lights (speed %s, lit %s)" % [session.speed, lit(bar)])
	click(b[0].get_global_rect().get_center())
	await frames(2)
	check(session.paused and main.player_paused and lit(bar) == ["pause"] and row.get_node("Paused").is_visible_in_tree(),
		"Pause pauses the world, as the player's pause, and lights with Paused (%s, %s)" % [session.paused, lit(bar)])
	check(not main.paused_label.visible, "the paused badge stays hidden while the bar says Paused")
	click(b[0].get_global_rect().get_center())
	await frames(2)
	check(not session.paused and not main.player_paused and lit(bar) == [str(int(bar.SPEEDS[1]))],
		"Pause again resumes at the speed in force (%s)" % [lit(bar)])
	click(b[0].get_global_rect().get_center())
	await frames(2)
	click(b[1].get_global_rect().get_center())
	await frames(2)
	check(not session.paused and is_equal_approx(session.speed, 1.0) and lit(bar) == ["1"],
		"a speed button while paused sets the speed and resumes (%s, %s)" % [session.paused, lit(bar)])
	tap(KEY_P)
	await frames(2)
	check(session.paused and lit(bar) == ["pause"], "P still pauses, and the bar follows (%s)" % [lit(bar)])
	tap(KEY_P)
	await frames(2)
	check(not session.paused and lit(bar) == ["1"], "and P resumes (%s)" % [lit(bar)])
	session.speed = 0.5
	await frames(2)
	check(lit(bar).is_empty() and row.get_node("Speed").is_visible_in_tree(),
		"a speed no button has lights none and shows in words (%s)" % (row.get_node("Speed") as Label).text)
	session.speed = 1.0
	await frames(2)
	var takes_focus: Array = b.filter(func(x): return (x as Control).focus_mode != Control.FOCUS_NONE)
	check(takes_focus.is_empty() and (root.gui_get_focus_owner() == null or not bar.is_ancestor_of(root.gui_get_focus_owner())),
		"its buttons take no keyboard focus")

	# --- The pointer ------------------------------------------------------------------------
	var world_events := [0]
	var count := func(e: InputEvent):
		if e is InputEventMouseButton:
			world_events[0] += 1
	main.world_view.gui_input.connect(count)
	click(Vector2(screen.size.x * 0.3, screen.size.y * 0.5))
	await frames(2)
	check(world_events[0] == 2, "a click beside the bar reaches the world (%d events)" % world_events[0])
	world_events[0] = 0
	var day_label: Control = row.get_node("Day")
	click(day_label.get_global_rect().get_center())
	click(Vector2(r.position.x + 4.0, r.get_center().y))
	await frames(2)
	check(world_events[0] == 0, "clicks on the bar, off its buttons, do not (%d events)" % world_events[0])
	main.world_view.gui_input.disconnect(count)

	# --- Colony mode: one bar, the rail under it ----------------------------------------------
	main.colony_forced = true
	main._sync_colony_mode()
	await frames(3)
	check(main.colony.active and bar.is_visible_in_tree() and named(main.ui, "TopBar", []).size() == 1,
		"colony mode keeps the one bar (active %s, shown %s)" % [main.colony.active, bar.is_visible_in_tree()])
	var foot: float = bar.get_global_rect().end.y
	check(absf(main.colony._bar_bottom() - foot) < 1.0 and main.colony.clock == bar,
		"the colony HUD lays its rail out under the bar's foot (%s vs %s)" % [main.colony._bar_bottom(), foot])
	main.colony.set_plan_open(true)
	await frames(2)
	check(not bar.visible, "the plan view, with its own time line, hides the bar")
	main.colony.set_plan_open(false)
	await frames(2)
	check(bar.visible, "and leaving it shows the bar again")
	main.colony_forced = false
	main._sync_colony_mode()
	await frames(2)

	# --- A screen over the world hides it ---------------------------------------------------
	main.open_menu()
	await frames(2)
	check(not bar.visible, "the menu hides the bar")
	main.close_menu()
	await frames(2)
	check(bar.visible, "and closing it shows the bar again")

	# --- The dev panel: Full weather, and the simulation's readout ---------------------------
	var panel = main.dev_panel
	panel.open()
	await frames(3)
	check(panel.control_of("Full weather") != null and panel.shown("Full weather") == false,
		"the dev panel has a Full weather row, off at first")
	var pr: Rect2 = panel.get_global_rect()
	check(not pr.intersects(bar.get_global_rect()),
		"the open panel, docked right, leaves the bar clear (%s vs %s)" % [pr, bar.get_global_rect()])
	panel.choose("Full weather", true)
	await frames(2)
	var line: Label = bar.get_node("Margin/Lines/Weather")
	var text := line.text
	var facts := ["3 of 12", "11 of 40", "2.5", "24.3", "88", "50", "10"]
	var missing := facts.filter(func(f): return not text.contains(f))
	check(bar.full_weather and line.is_visible_in_tree() and missing.is_empty(),
		"on, the bar's second line has the season, the year, the rain, the air and the sky (%s; missing %s)" % [text, missing])
	check(not pr.intersects(bar.get_global_rect()), "and the taller bar still clears the panel")
	panel.choose("Full weather", false)
	await frames(2)
	check(not bar.full_weather and not line.visible, "off, the line goes")

	session.stepped = 1000
	session.step_ns = 5_000_000_000
	panel._update_sim()
	session.stepped += 20
	session.step_ns += 20 * 12_500_000
	session.worst_ms = 31.25
	panel._sim_at -= 1000
	panel._update_sim()
	var sim: String = panel.sim_text()
	check(sim.contains("ticks/s") and sim.contains("target 20") and sim.contains("12.50 ms mean") and sim.contains("31.25 ms worst"),
		"the panel reads the ticks a second, the target at 1× and the mean and worst ms a tick (%s)" % sim.replace("\n", " | "))
	var tps := sim.get_slice("Sim ", 1).get_slice(" ticks/s", 0).to_float()
	check(tps > 15.0 and tps <= 20.5, "about 20 ticks a second for 20 ticks over about a second (%s)" % tps)
	session.speed = 2.0
	session.stepped += 40
	session.step_ns += 40 * 10_000_000
	panel._sim_at -= 1000
	panel._update_sim()
	check(panel.sim_text().contains("target 40") and panel.sim_text().contains("10.00 ms mean"),
		"at 2× the target is 40 a second (%s)" % panel.sim_text().replace("\n", " | "))
	session.speed = 1.0
	session.paused = true
	panel._sim_at -= 1000
	panel._update_sim()
	check(panel.sim_text().contains("paused"), "paused, it says so (%s)" % panel.sim_text().replace("\n", " | "))
	panel.close()

	print("TOP-BAR test: %d failed" % failures)
	main.queue_free()
	await frames(2)
	quit(1 if failures else 0)
