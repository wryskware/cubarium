extends SceneTree
## Run this script in five fresh headless processes sharing one empty scratch directory.
## User arguments after -- are DIR PHASE, then the app's optional CLI override.
##   choose-traced
##   launch-map --sun-shadows map
##   restore-traced
##   launch-traced --sun-shadows traced
##   restore-map
## Only the two Settings clicks may change the preference on disk.

const STOPS := ["map", "traced"]

func _initialize() -> void:
	run.call_deferred()

func run() -> void:
	var args := OS.get_cmdline_user_args()
	if args.size() < 2:
		printerr("Provide the scratch directory and test phase")
		quit(1)
		return
	var expected := ""
	var choose := ""
	match args[1]:
		"choose-traced":
			expected = "map"
			choose = "traced"
		"launch-map", "restore-map":
			expected = "map"
		"restore-traced":
			expected = "traced"
			choose = "map"
		"launch-traced":
			expected = "traced"
		_:
			printerr("Unknown phase ", args[1])
			quit(1)
			return

	var shell = load("res://main.tscn").instantiate()
	# _ready reads the real app arguments and loads Settings. Suppress the
	# world's process callback so the test never opens a graphics device.
	shell.process_mode = Node.PROCESS_MODE_DISABLED
	shell.settings_path = args[0].path_join("sun-test.cfg")
	shell.saves_root = args[0].path_join("saves")
	if args[1] == "choose-traced" and FileAccess.file_exists(shell.settings_path):
		printerr("The initial process needs an unused test directory")
		shell.free()
		quit(1)
		return
	root.add_child(shell)
	shell.open_settings()
	var slider = shell.settings_page.get_node("%SunShadows")
	var shown: String = shell.world_view.sun_shadows()
	var ok: bool = shown == expected and slider.index == STOPS.find(expected)
	print("%s: expected %s, world view %s, slider %s" % [args[1], expected, shown, slider.index])
	if choose != "":
		slider.choose(STOPS.find(choose))
		ok = ok and shell.world_view.sun_shadows() == choose
	# No intervening app frame. Quit after the click. A later process checks
	# that a launch override didn't silently overwrite that choice.
	shell.free()
	print("SUN PREFERENCE ", "PASS" if ok else "FAIL")
	quit(0 if ok else 1)
