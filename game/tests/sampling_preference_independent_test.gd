extends SceneTree
## RESOLVE-TESTS: the shell's preference file for Antialiasing and Render scale, edge cases the
## first pass did not write. After -- pass DIR (a scratch folder). One shell per case, each
## reading its own file; no world, no renderer (the shell's own fallbacks answer).
## Requirements: a file that never chose takes the default (Smooth, 100 %); a value the shell
## does not know (a typo, or a stop from a future version) counts as never chosen; each key
## stands alone (one missing leaves the other's choice in force); the scale row is never
## disabled (AA-SETTINGS, 2026-12-13: it applies under Off, Smooth and 4 samples alike; it was
## disabled while 4 samples was chosen), and the kept scale is the one shown. A file from before
## that change (no [view] `sampling` mark) holding 4 samples beside a scale below 100 loads as 4
## samples at 100 %, its old picture; a marked file keeps its scale.

var failures := 0


func _initialize() -> void:
	run.call_deferred()


func check(ok: bool, what: String) -> void:
	print(("PASS " if ok else "FAIL ") + what)
	if not ok:
		failures += 1


func shell_with(dir: String, name: String, values: Dictionary) -> Node:
	var path := dir.path_join(name + ".cfg")
	var file := ConfigFile.new()
	file.set_value("view", "sun_shadows", "map")
	for key in values:
		file.set_value("view", key, values[key])
	if file.save(path) != OK:
		return null
	var shell = load("res://main.tscn").instantiate()
	shell.process_mode = Node.PROCESS_MODE_DISABLED
	shell.settings_path = path
	shell.saves_root = dir.path_join("saves-" + name)
	root.add_child(shell)
	shell.open_settings()
	return shell


func expect(dir: String, name: String, values: Dictionary, mode: String, percent: int) -> void:
	var shell := shell_with(dir, name, values)
	if shell == null:
		check(false, name + ": the preference file was written")
		return
	var page = shell.settings_page
	var aa = page.get_node("%Antialiasing")
	var scale = page.get_node("%RenderScale")
	var got_mode: String = shell.current_antialiasing()
	var got_percent: int = shell.current_render_scale()
	check(got_mode == mode, "%s: antialiasing %s (expected %s)" % [name, got_mode, mode])
	check(got_percent == percent, "%s: render scale %d (expected %d)" % [name, got_percent, percent])
	check(aa.index == ["off", "smooth", "four_samples"].find(mode), "%s: the Antialiasing row shows %s (index %d)" % [name, mode, aa.index])
	check(scale.index == [100, 67, 50].find(percent), "%s: the Render scale row shows %d %% (index %d)" % [name, percent, scale.index])
	check(not scale.disabled, "%s: the Render scale row is never disabled (disabled %s)" % [name, scale.disabled])
	shell.free()


func run() -> void:
	var args := OS.get_cmdline_user_args()
	if args.is_empty():
		printerr("pass a scratch DIR after --")
		quit(2)
		return
	var dir: String = args[0]
	DirAccess.make_dir_recursive_absolute(dir)
	# Values the shell does not know: a typo'd mode and a scale stop no version offers.
	expect(dir, "unknown", {"antialiasing": "taa_ultra", "render_scale": 75}, "smooth", 100)
	# A future version's stops: a new mode name and a 33 % scale.
	expect(dir, "future", {"antialiasing": "fsr", "render_scale": 33}, "smooth", 100)
	# One key alone: the other takes its default, the stored one stays.
	expect(dir, "scale-only", {"render_scale": 50}, "smooth", 50)
	expect(dir, "two-thirds-only", {"render_scale": 67}, "smooth", 67)
	expect(dir, "full-only", {"render_scale": 100}, "smooth", 100)
	expect(dir, "four-only", {"antialiasing": "four_samples"}, "four_samples", 100)
	# An unknown mode beside a known scale: the scale still applies.
	expect(dir, "unknown-mode-known-scale", {"antialiasing": "taa_ultra", "render_scale": 50}, "smooth", 50)
	# A known mode beside an unknown scale: four samples, the default scale kept underneath.
	expect(dir, "four-unknown-scale", {"antialiasing": "four_samples", "render_scale": 75}, "four_samples", 100)
	# Off is a choice, at every scale.
	expect(dir, "off-only", {"antialiasing": "off"}, "off", 100)
	expect(dir, "off-half", {"antialiasing": "off", "render_scale": 50, "sampling": 2}, "off", 50)
	# A file from before the scale stood alone: 4 samples beside 67 % or 50 % drew at 100 %.
	expect(dir, "old-four-two-thirds", {"antialiasing": "four_samples", "render_scale": 67}, "four_samples", 100)
	expect(dir, "old-four-half", {"antialiasing": "four_samples", "render_scale": 50}, "four_samples", 100)
	# An old file under Smooth keeps its scale (it applied there already).
	expect(dir, "old-smooth-half", {"antialiasing": "smooth", "render_scale": 50}, "smooth", 50)
	# A file written since keeps 4 samples at its scale.
	expect(dir, "new-four-two-thirds", {"antialiasing": "four_samples", "render_scale": 67, "sampling": 2}, "four_samples", 67)
	print("SAMPLING PREFERENCE INDEPENDENT ", "PASS" if failures == 0 else "FAIL (%d)" % failures)
	quit(0 if failures == 0 else 1)
