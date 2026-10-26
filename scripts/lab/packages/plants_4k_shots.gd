extends SceneTree
## Deterministic app frames using the recorded cameras, with the session paused on load.
var opts := {}
var main
var view
var lines := PackedStringArray()

func _initialize() -> void:
	var args := OS.get_cmdline_user_args()
	for i in range(0, args.size(), 2):
		opts[args[i]] = args[i + 1]
	run.call_deferred()

func until(f: Callable, seconds: float) -> bool:
	var start := Time.get_ticks_msec()
	while not f.call():
		if Time.get_ticks_msec() - start > seconds * 1000.0:
			return false
		await process_frame
	return true

func run() -> void:
	main = load("res://main.tscn").instantiate()
	main.saves_root = opts["--saves"]
	main.settings_path = opts["--cfg"]
	main.autoload = false
	main.quit_hook = func(): pass
	root.add_child(main)
	for i in 3:
		await process_frame
	view = main.world_view
	main.load_slot(opts["--slot"])
	if not await until(func(): return main.has_world(), 600.0):
		quit(1)
		return
	main.session.pause()
	if not await until(func(): return main.busy() == "" and view.frame_free and view.frames_shown > 30 and view.lighting_ready, 600.0):
		quit(2)
		return
	var cameras: Array = JSON.parse_string(FileAccess.get_file_as_string(opts["--cameras"]))
	DirAccess.make_dir_recursive_absolute(opts["--out"])
	for c in cameras:
		var r = view.renderer
		r.free_set_locked(false)
		r.free_set_perspective(c.perspective)
		var now: Dictionary = r.free_camera()
		r.free_orbit(float(c.yaw) - float(now.yaw), float(c.pitch) - float(now.pitch))
		r.free_zoom(float(c.zoom) / float(r.free_camera().zoom))
		r.free_set_focus(Vector3(c.focus[0], c.focus[1], c.focus[2]))
		var shown: int = view.frames_shown
		if not await until(func():
			var d: Dictionary = r.free_camera()
			return view.frames_shown > shown + 12 and absf(float(d.get("drawn_zoom", -1.0)) - float(c.zoom)) < 0.05 and absf(float(d.get("drawn_pitch", -1.0)) - float(c.pitch)) < 0.05 and absf(wrapf(float(d.get("drawn_yaw", -1.0)) - float(c.yaw), -180.0, 180.0)) < 0.05 and Vector3(d.get("drawn_focus", Vector3.ZERO)).distance_to(Vector3(c.focus[0], c.focus[1], c.focus[2])) < 0.05, 120.0):
			push_error("camera did not land: %s %s" % [c, r.free_camera()])
			quit(3)
			return
		var img: Image = view.frame_image()
		if img == null or img.save_png(opts["--out"].path_join(c.name + ".png")) != OK:
			quit(4)
			return
		lines.append("%s %s" % [c.name, r.free_camera()])
	var log := FileAccess.open(opts["--out"].path_join("cameras.txt"), FileAccess.WRITE)
	log.store_string("\n".join(lines) + "\n")
	quit(0)
