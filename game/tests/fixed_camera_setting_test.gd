extends SceneTree
## CAM (Wrysk, 2026-12-01: "orbit / free camera should always be the world default. make the
## toggle in settings and not a keybind, and call it something like "Fixed Camera""): the
## Settings page's Fixed Camera, through the app shell, headless and without a graphics device:
## - never chosen, it is off and the live world's camera is free;
## - ticked, the running world's camera is asked locked at once, and [view] fixed_camera is
##   stored true; a shell started afresh on that file starts locked, the box ticked;
## - unticked, the running world's camera is freed at once and false is stored.
##   godot --headless --path game --script res://tests/fixed_camera_setting_test.gd -- DIR
## DIR: an empty scratch directory (the settings file is made there).

var failures := 0


## A running world's renderer, as far as the camera lock goes.
class RendererStub:
	extends RefCounted
	var locked_asked: Array[bool] = []
	func free_set_locked(on: bool) -> void:
		locked_asked.append(on)


func _initialize() -> void:
	run.call_deferred()


func check(ok: bool, message: String) -> void:
	print(("PASS " if ok else "FAIL ") + message)
	if not ok:
		failures += 1


func shell_on(cfg: String, dir: String) -> Node:
	var shell = load("res://main.tscn").instantiate()
	# No world process: the test never opens a graphics device.
	shell.process_mode = Node.PROCESS_MODE_DISABLED
	shell.settings_path = cfg
	shell.saves_root = dir.path_join("saves")
	root.add_child(shell)
	return shell


func stored(cfg: String) -> Variant:
	var f := ConfigFile.new()
	if f.load(cfg) != OK:
		return null
	return f.get_value("view", "fixed_camera", null)


func run() -> void:
	var args := OS.get_cmdline_user_args()
	if args.is_empty():
		printerr("Provide an empty scratch directory")
		quit(1)
		return
	var dir: String = args[0]
	var cfg := dir.path_join("fixed-camera-test.cfg")
	if FileAccess.file_exists(cfg):
		printerr("The test needs an unused scratch directory")
		quit(1)
		return

	var shell := shell_on(cfg, dir)
	shell.open_settings()
	var box = shell.settings_page.get_node("%FixedCamera")
	var view = shell.world_view
	check(not view.camera_locked and not box.button_pressed and stored(cfg) == null,
		"never chosen: Fixed Camera is off and the camera free (locked %s, box %s)" % [view.camera_locked, box.button_pressed])
	# A running world's camera.
	var r := RendererStub.new()
	view.renderer = r
	view.free_camera = true
	shell.settings_page.choose_fixed_camera(true)
	check(view.camera_locked and r.locked_asked == [true], "ticked, the running world's camera is locked at once (%s)" % [r.locked_asked])
	check(stored(cfg) == true, "and [view] fixed_camera = true is stored (%s)" % [stored(cfg)])
	view.renderer = null
	shell.free()

	shell = shell_on(cfg, dir)
	shell.open_settings()
	box = shell.settings_page.get_node("%FixedCamera")
	view = shell.world_view
	check(view.camera_locked and box.button_pressed, "a shell started on that file starts locked, the box ticked (locked %s, box %s)" % [view.camera_locked, box.button_pressed])
	r = RendererStub.new()
	view.renderer = r
	view.free_camera = true
	shell.settings_page.choose_fixed_camera(false)
	check(not view.camera_locked and r.locked_asked == [false], "unticked, it is freed at once (%s)" % [r.locked_asked])
	check(stored(cfg) == false, "and [view] fixed_camera = false is stored (%s)" % [stored(cfg)])
	view.renderer = null
	shell.free()

	print("fixed_camera_setting_test: %d failure(s)" % failures)
	quit(1 if failures > 0 else 0)
