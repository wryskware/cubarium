extends SceneTree
## The real shell, click and key handlers; fixed telemetry so the units and bearings
## have hand-worked answers. Pass an empty scratch directory after --.
const TopBarTest := preload("res://tests/top_bar_test.gd")

class Session extends TopBarTest.Session:
	func query(kind: String, args) -> Dictionary:
		if kind == "animal":
			return {"animal": {"label": "seedporter", "stage": "adult", "activity": "resting",
					"age_s": 7200, "lifespan_s": 32400, "energy": 0.81, "fullness": 0.71}}
		return super.query(kind, args)

class Renderer extends TopBarTest.RendererDouble:
	var picked := 12
	var box := Rect2(1000, 350, 110, 180)
	func free_set_drone(_on: bool) -> bool:
		return true
	func free_camera() -> Dictionary:
		return {"drawn_yaw": 260, "yaw": 240, "pitch": 0}
	func free_drone_height() -> float:
		return 32
	func free_animal_bounds(_id: int) -> Rect2:
		return box
	func free_pick() -> Dictionary:
		return {"animal": picked, "cell": Vector3i.ZERO}
	func set_highlight(_id: int) -> void:
		pass

var failures := 0
var main
var view
var screen
var renderer := Renderer.new()

func _initialize() -> void:
	run.call_deferred()

func check(ok: bool, what: String) -> void:
	print(("PASS " if ok else "FAIL ") + what)
	if not ok:
		failures += 1

func key(code: Key) -> void:
	var event := InputEventKey.new()
	event.pressed = true
	event.physical_keycode = code
	view._unhandled_key_input(event)

func click() -> void:
	for down in [true, false]:
		var event := InputEventMouseButton.new()
		event.position = renderer.box.get_center()
		event.pressed = down
		event.button_index = MOUSE_BUTTON_LEFT
		view._gui_input(event)
	screen._process(0)

func run() -> void:
	var args := OS.get_cmdline_user_args()
	if args.is_empty() or not args[0].is_absolute_path():
		quit(2)
		return
	root.size = Vector2i(1920, 1080)
	main = preload("res://main.tscn").instantiate()
	main.autoload = false
	main.saves_root = args[0].path_join("saves")
	main.settings_path = args[0].path_join("shell.cfg")
	root.add_child(main)
	var session := Session.new()
	session.generation = 1
	main.session = session
	view = main.world_view
	view.renderer = renderer
	view.attach(session)
	main.colony.setup(session, view)
	main.top_bar.setup(session, main)
	main.close_all()
	main.colony_forced = true
	main._sync_colony_mode()
	main.set_player_paused(true)
	await process_frame
	await process_frame
	# Renderer double's one picture is two pixels wide. Use native picture coordinates.
	view.frame_free = true
	view.raster_size = Vector2i(1920, 1080)
	main.colony.set_window_open(true)
	main.inspect.open(12)
	var parts := [main.top_bar, main.colony.tools, main.colony.rail, main.colony.log_line,
			main.colony.goal_line, main.paused_label, main.inspect, main.colony.window]
	var before := parts.map(func(p): return p.is_visible_in_tree())
	screen = main.drone_screen
	main.colony.brush.arm()
	main.colony.brush.state = main.colony.brush.State.PAINTING
	key(KEY_V)
	screen._process(0)
	check(screen.visible and parts.all(func(p): return not p.is_visible_in_tree()), "V hides all standard frames and shows drone HUD")
	check(main.colony.brush.armed and main.colony.brush.state == main.colony.brush.State.IDLE, "switching away drops a partial stroke and keeps its tool equipped")
	check(screen.mark.get_child(1).visible == false, "unnamed system mark has two segments")
	check(screen.clock.get_child(0).text == "DAY 3" and screen.clock.get_child(1).text == "06:24" and screen.clock.get_child(2).visible, "published clock and player pause")
	check(screen.flight.get_child(0).text == "4.0", "32 voxels of ground clearance read 4.0 m")
	check(screen.tape.heading == 90 and screen.tape.get_child(2).position.x + screen.tape.get_child(2).size.x / 2 == 220, "drawn sunrise bearing puts E under the index")
	check(screen.flight.get_child(0).modulate.a < 0.56 and is_equal_approx(screen.flight.color.a, 0.85), "at rest the type dims and the plate stays at 85 percent")
	view.drone_velocity = Vector3(24, 0, 32)
	screen._process(0)
	for entry in [[view.DRONE_SPEED_MIN, 1], [view.DRONE_SPEED_START, 3], [view.DRONE_SPEED_MAX, 5]]:
		view.drone_speed = entry[0]
		screen._process(0)
		check(screen._step_count == entry[1], "%d lit squares at base speed %.1f" % [entry[1], entry[0]])
	check(screen.flight.get_child(3).text == "5.0", "40 voxels per second read 5.0 m/s")
	key(KEY_TAB)
	check(not main.colony.plan_open(), "colony tool keys leave the watch-only view alone")
	# Leave and re-enter with no prior selection. Both visible and hidden frames restore.
	key(KEY_HOME)
	check(not screen.visible and parts.map(func(p): return p.is_visible_in_tree()) == before, "Home restores every earlier visibility")
	main.inspect.close()
	key(KEY_V)
	click()
	check(screen.tag.visible and not screen.opened and screen.tag.get_child(0).text == "SEEDPORTER", "click picks closed")
	click()
	check(screen.opened and screen._rule.visible and screen._fact_labels.Age[1].text == "2.0 h of 9.0 h", "second click opens the live facts")
	for box: Rect2 in [Rect2(1000, 350, 110, 180), Rect2(1730, 36, 100, 280), Rect2(1820, 270, 8, 8)]:
		renderer.box = box
		view.frames_shown += 1
		screen._process(0)
		var tag: Rect2 = screen.tag.get_rect()
		check(Rect2(Vector2(40, 40), screen.size - Vector2(80, 80)).encloses(tag) and
				screen._clear(tag, [screen.mark, screen.clock, screen.hints, screen.flight, screen.notice]),
				"tag keeps the screen inset and clears all other plates at %s" % box.position)
	check(screen.tag.position.x < renderer.box.position.x, "the tag flips to the left near the right edge")
	click()
	check(screen.tag.visible and not screen.opened, "third click closes the same tag")
	main.colony.reply = {"colonists": [{"id": 12, "name": "Rin", "job": "resting"}]}
	screen._read_target()
	check(screen.tag.get_child(0).text == "RIN" and screen.tag.get_child(1).text == "resting", "colonist name and activity use the same pick")
	renderer.picked = -1
	click()
	check(not screen.tag.visible and not screen.brackets.has_area(), "empty-ground click clears the tag and brackets")
	screen._process(8)
	screen._process(0)
	check(not screen.hints.visible, "entry hints expire after eight seconds")
	main.escape()
	main._process(0)
	check(main.menu.visible and not screen.visible and main.notices.is_visible_in_tree(), "Esc opens the normal menu and notice presentation")
	main.close_menu()
	main._process(0)
	check(screen.visible and not screen.hints.visible, "closing the menu resumes the same drone view")
	key(KEY_V)
	check(not screen.visible and not main.inspect.visible, "V exits with the earlier closed inspector still closed")
	print("DRONE-SCREEN test: %d failed" % failures)
	quit(1 if failures else 0)
