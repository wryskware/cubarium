extends SceneTree
## CAM-FOLLOW (Wrysk 12-10, card 20261210-49sdw: "A click only picks"): the real shell and
## inspect panel over session and renderer doubles. A world click opens the panel and leaves
## the camera alone; the panel's Follow and the F key start and stop following, lit while the
## camera follows; a pan stops it; the rail's rows, the log's lines and the Colonists tab's
## Follow still follow. Pass an empty scratch directory after --; with a second directory
## (run with a renderer, through scripts/hidden.sh, --resolution 1920x1080) it also saves
## the panel unlit and lit there.
const DroneTest := preload("res://tests/drone_screen_test.gd")

var failures := 0
var main
var view
var renderer := DroneTest.Renderer.new()


func _initialize() -> void:
	run.call_deferred()


func check(ok: bool, what: String) -> void:
	print(("PASS " if ok else "FAIL ") + what)
	if not ok:
		failures += 1


func key_f() -> void:
	var event := InputEventKey.new()
	event.pressed = true
	event.physical_keycode = KEY_F
	main._input(event)


func tick() -> void:
	main._process(0)


func follow_button() -> BaseButton:
	return main.inspect.get_node("Margin/Stack/Actions/Follow")


func lit() -> bool:
	return follow_button().button_pressed


func shot(dir: String, title: String) -> void:
	await process_frame
	await RenderingServer.frame_post_draw
	var image := root.get_texture().get_image()
	var path := dir.path_join(title + ".png")
	if image == null or image.save_png(path) != OK:
		check(false, "picture " + path)
	else:
		print("SHOT " + path)


func run() -> void:
	var args := OS.get_cmdline_user_args()
	if args.is_empty() or not args[0].is_absolute_path():
		quit(2)
		return
	var pictures: String = args[1] if args.size() > 1 else ""
	root.size = Vector2i(1920, 1080)
	main = preload("res://main.tscn").instantiate()
	main.autoload = false
	main.saves_root = args[0].path_join("saves")
	main.settings_path = args[0].path_join("shell.cfg")
	root.add_child(main)
	var session := DroneTest.Session.new()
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
	main.colony.reply = {"colonists": [{"id": 12, "name": "Rin", "job": "resting"},
			{"id": 14, "name": "Ash", "job": "resting"}]}
	await process_frame
	await process_frame
	var b := follow_button()
	var close: BaseButton = main.inspect.get_node("Margin/Stack/Actions/Close")
	check(b.get_index() == close.get_index() - 1, "Follow sits in the Actions row just before Close")
	check(b.theme_type_variation == close.theme_type_variation, "Follow has Close's button style")
	check(b.get_node("Content/Keycap").text.strip_edges() == "F", "Follow shows the F keycap")

	# A click in the world only picks.
	view.animal_clicked.emit(12)
	tick()
	check(main.inspect.visible and main.inspect.animal_id == 12, "a world click opens the panel on the animal")
	check(view.highlighted == 12, "a world click highlights the animal")
	check(view.following == -1 and not lit(), "a world click leaves the camera's follow off and Follow unlit")
	await process_frame
	var actions: Control = main.inspect.get_node("Margin/Stack/Actions")
	print("SIZE panel %s at %s (min %s); Actions min %s; Follow %s; Close %s" % [main.inspect.size,
			main.inspect.position, main.inspect.get_combined_minimum_size(), actions.get_combined_minimum_size(),
			b.get_combined_minimum_size(), close.get_combined_minimum_size()])
	if pictures != "":
		DirAccess.make_dir_recursive_absolute(pictures)
		await shot(pictures, "inspect-follow-unlit")

	# The button starts and stops following.
	b.pressed.emit()
	tick()
	check(view.following == 12 and lit(), "Follow follows the animal and lights")
	if pictures != "":
		await shot(pictures, "inspect-follow-lit")
	b.pressed.emit()
	tick()
	check(view.following == -1 and not lit(), "Follow again stops following and unlights")

	# The key does the same.
	key_f()
	tick()
	check(view.following == 12 and lit(), "F follows the animal and lights Follow")
	key_f()
	tick()
	check(view.following == -1 and not lit(), "F again stops following and unlights Follow")

	# A pan stops it.
	key_f()
	tick()
	view.pan_by(Vector2(0.1, 0.0))
	tick()
	check(view.following == -1 and not lit(), "a pan stops following and unlights Follow")

	# Opening the panel on another animal stops a follow; the camera stays.
	key_f()
	tick()
	view.animal_clicked.emit(14)
	tick()
	check(main.inspect.animal_id == 14 and view.following == -1 and not lit(),
			"picking another animal in the world stops the follow")
	# Picking the followed animal again keeps the follow.
	key_f()
	tick()
	view.animal_clicked.emit(14)
	tick()
	check(view.following == 14 and lit(), "picking the followed animal again keeps the follow")

	# Closing the panel stops it; F with the panel closed does nothing.
	main.inspect.close()
	tick()
	check(view.following == -1, "closing the panel stops following")
	key_f()
	tick()
	check(view.following == -1, "F with no panel open does nothing")

	# A full-screen page over the panel: F does nothing.
	view.animal_clicked.emit(12)
	main.open_menu()
	tick()
	key_f()
	tick()
	check(view.following == -1, "F under the pause menu does nothing")
	main.close_menu()
	tick()

	# Explicit "go there" actions still follow.
	main.inspect.close()
	main.colony._on_row(14)
	tick()
	check(view.following == 14, "a colonist's row in the rail follows the colonist")
	view.stop_follow()
	main.colony.pick_colonist(-1)
	main.colony._on_log_row({"colonist": 12, "key": "taken"})
	tick()
	check(view.following == 12, "a colonist's log line follows the colonist")
	view.stop_follow()
	main._on_follow_colonist(14)
	tick()
	check(view.following == 14 and main.inspect.animal_id == 14 and lit(),
			"the Colonists tab's Follow follows and opens the panel with Follow lit")

	# An animal that died: following stops and the button unlights.
	main.inspect.dead = true
	tick()
	check(view.following == -1 and not lit(), "a dead animal stops the follow and unlights Follow")
	key_f()
	tick()
	check(view.following == -1, "F does nothing on a dead animal")

	print("INSPECT-FOLLOW test: %d failed" % failures)
	quit(1 if failures else 0)
