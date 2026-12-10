extends SceneTree
## Four whole-viewport pictures in a disposable, founded terrarium. Run on a private
## display with --resolution 1920x1080 --script res://tests/drone_screen_shots.gd -- DIR.
const CONFIG := "config/desktop/terrarium.toml"
var main
var view
var hud
var out := ""
var deadline := 0
var failed := false

func _initialize() -> void:
	run.call_deferred()

func until(condition: Callable, what: String, seconds := 30) -> bool:
	var end := mini(deadline, Time.get_ticks_msec() + seconds * 1000)
	while not condition.call():
		if Time.get_ticks_msec() >= end:
			printerr("FAIL " + what)
			quit(1)
			return false
		await process_frame
	print("PASS " + what)
	return true

func shot(title: String) -> void:
	await RenderingServer.frame_post_draw
	var image := root.get_texture().get_image()
	var path := out.path_join(title + ".png")
	if image.get_size() != Vector2i(1920, 1080) or image.save_png(path) != OK:
		printerr("FAIL " + path)
		failed = true
	else:
		print("SHOT " + path)

func run() -> void:
	var args := OS.get_cmdline_user_args()
	if args.is_empty() or not args[0].is_absolute_path():
		printerr("Pass a scratch output directory after --")
		quit(1)
		return
	out = args[0]
	DirAccess.make_dir_recursive_absolute(out)
	deadline = Time.get_ticks_msec() + 155000
	main = preload("res://main.tscn").instantiate()
	main.autoload = false
	main.settings_path = out.path_join("shell.cfg")
	main.saves_root = out.path_join("saves")
	root.add_child(main)
	view = main.world_view
	hud = main.drone_screen
	view.config_path = CONFIG
	view.set_antialiasing("four_samples")
	var session = main.session
	var cfg := ProjectSettings.globalize_path("res://../" + CONFIG).simplify_path()
	if session.generate_candidates({"config": cfg, "seed": "5"}, 1) != "":
		quit(1)
		return
	if not await until(func(): return session.candidates().size() and session.candidates()[0].state == "ready", "candidate ready"):
		return
	if session.promote(0) != "":
		quit(1)
		return
	if not await until(main.has_world, "small terrarium founded"):
		return
	main.close_menu()
	view.set_free_camera(true)
	if not await until(func(): return view.frame_free and view.lighting_ready, "world drawn and lit", 80):
		return
	# This founding starts with burrow colonies. Place one above-ground grazer
	# through the session's existing fixture command so the shot can pick its body.
	root.warp_mouse(Vector2(960, 540))
	session.command("g 128 24")
	if not await until(func(): return session.query("animals", null).any(
			func(a): return a.species == "frondgrazer"), "above-ground animal in the founded world", 8):
		return
	session.pause()
	if not await until(func(): return session.status().get("paused", false), "framing a still world"):
		return
	var animals: Array = session.query("animals", null)
	var id := int(animals.filter(func(a): return a.species == "frondgrazer")[0].id)
	var body: Dictionary = session.query("animal", {"id": id}).animal
	var centre := Vector3(body.x_m, body.y_m, body.z_m) / 0.125 + Vector3.UP
	view.set_focus(centre)
	var camera: Dictionary = view.renderer.free_camera()
	view.renderer.free_zoom(25.0 / float(camera.zoom))
	if not await until(func():
		var r: Rect2 = view.renderer.free_animal_bounds(id)
		return r.has_area() and r.get_center().distance_to(view.size / 2) < 250 and r.size.y > 45,
		"live body framed in the picture", 6):
		print("AIM last ", view.renderer.free_camera(), " bounds ", view.renderer.free_animal_bounds(id), " size ", view.size)
		return
	if not view.set_drone(true):
		printerr("FAIL drone refused")
		quit(1)
		return
	if not await until(func(): return hud.visible and not hud.hints.visible, "rest HUD after hints expire"):
		return
	await shot("rest")
	view.set_drone(false)
	view.set_drone(true)
	# Fly sideways briefly, leaving the animal in the picture.
	var move := InputEventKey.new()
	move.keycode = KEY_D
	move.physical_keycode = KEY_D
	move.pressed = true
	Input.parse_input_event(move)
	if not await until(func(): return view.drone_velocity.length() > 3, "drone moving"):
		return
	await shot("flying")
	move.pressed = false
	Input.parse_input_event(move)
	if not await until(func(): return view.drone_velocity == Vector3.ZERO, "drone coasts to rest"):
		return
	# Pick through the normal input path using a body pixel verified by the renderer.
	var at: Vector2 = view.animal_screen(id)
	view._mouse = at
	view.hold_pick(view.picture_at(at))
	if not await until(func(): return view.free_pick().get("animal", -1) == id, "renderer picks the framed animal", 5):
		return
	main.notices.add("World founded.")
	if not await until(func(): return hud.notice.visible and hud.notice.modulate.a >= 0.99, "notice at full strength"):
		return
	for title in ["picked", "opened"]:
		for down in [true, false]:
			var event := InputEventMouseButton.new()
			event.position = at
			event.pressed = down
			event.button_index = MOUSE_BUTTON_LEFT
			view._gui_input(event)
		if not await until(func(): return hud.tag.visible and hud.opened == (title == "opened"), title + " read-out"):
			return
		await shot(title)
	view.hold_pick(Vector2(-1, -1))
	quit(1 if failed else 0)
