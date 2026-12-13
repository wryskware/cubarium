extends SceneTree
## AA-SETTINGS, the independent pass: the launch flags `--antialiasing off|smooth|four_samples`
## and `--render-scale 100|67|50` against the stored settings. A flag overrides the stored choice
## for this launch only (main.gd's header); the two settings stand apart, so a flag for one
## leaves the stored other in force, Off included; the settings file is not rewritten by a flag.
## One case per process (the flags are the process's): after -- pass DIR CASE then the flags.
##   keep-scale    a new file (marked) with 4 samples at 67 %, `--antialiasing off`: Off at 67 %.
##   both          a new file with Smooth at 67 %, `--antialiasing off --render-scale 50`: Off at 50 %.
##   old-four      an old file (no mark) with 4 samples at 67 %, `--antialiasing off`: the file is
##                 still upgraded on load (4 samples at 100 %, stored so), so Off at 100 %.
## Rejects: a launch "off" refused or turned into Smooth; a flag for the mode that drops the
## stored scale (or the reverse); a flag written into the settings file; an upgrade skipped
## because a flag was given. The scale row is never disabled. Own scratch folder only.

func _initialize() -> void:
	run.call_deferred()


func run() -> void:
	var args := OS.get_cmdline_user_args()
	if args.size() < 2:
		printerr("pass DIR CASE [flags] after --")
		quit(2)
		return
	var dir: String = args[0]
	var case: String = args[1]
	DirAccess.make_dir_recursive_absolute(dir)
	var path := dir.path_join(case + ".cfg")
	var file := ConfigFile.new()
	file.set_value("view", "sun_shadows", "map")
	# What the file holds before, the launch's expected (mode, percent), the file after.
	var expected := []
	var stored_after := []
	match case:
		"keep-scale":
			file.set_value("view", "antialiasing", "four_samples")
			file.set_value("view", "render_scale", 67)
			file.set_value("view", "sampling", 2)
			expected = ["off", 67]
			stored_after = ["four_samples", 67]
		"both":
			file.set_value("view", "antialiasing", "smooth")
			file.set_value("view", "render_scale", 67)
			file.set_value("view", "sampling", 2)
			expected = ["off", 50]
			stored_after = ["smooth", 67]
		"old-four":
			file.set_value("view", "antialiasing", "four_samples")
			file.set_value("view", "render_scale", 67)
			expected = ["off", 100]
			stored_after = ["four_samples", 100]
		_:
			printerr("unknown case " + case)
			quit(2)
			return
	if file.save(path) != OK:
		printerr("could not write " + path)
		quit(1)
		return
	var shell = load("res://main.tscn").instantiate()
	shell.process_mode = Node.PROCESS_MODE_DISABLED
	shell.settings_path = path
	shell.saves_root = dir.path_join("saves-" + case)
	root.add_child(shell)
	shell.open_settings()
	var page = shell.settings_page
	var aa = page.get_node("%Antialiasing")
	var scale = page.get_node("%RenderScale")
	var failures := 0
	var got := [shell.current_antialiasing(), shell.current_render_scale()]
	if got != expected:
		print("FAIL %s: this launch draws %s (expected %s)" % [case, got, expected])
		failures += 1
	if aa.index != page.ANTIALIASING.find(expected[0]) or scale.index != page.RENDER_SCALES.find(expected[1]):
		print("FAIL %s: the page shows rows %d, %d for %s" % [case, aa.index, scale.index, expected])
		failures += 1
	if scale.disabled:
		print("FAIL %s: the Render scale row is disabled" % case)
		failures += 1
	shell.free()
	var after := ConfigFile.new()
	if after.load(path) != OK:
		print("FAIL %s: the settings file could not be read back" % case)
		failures += 1
	else:
		var kept := [after.get_value("view", "antialiasing", ""), after.get_value("view", "render_scale", 0)]
		if kept != stored_after:
			print("FAIL %s: the file holds %s after the launch (expected %s)" % [case, kept, stored_after])
			failures += 1
	print("AA LAUNCH FLAGS ", case, " ", "PASS" if failures == 0 else "FAIL")
	quit(0 if failures == 0 else 1)
