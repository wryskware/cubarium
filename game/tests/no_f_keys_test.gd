extends SceneTree
## No F keys (Wrysk 2026-11-26, design/ui/design-language.md, "Layout notes"): fails if any F1–F12 key is
## bound in the app's input map (project.godot plus the shell's actions, main.gd _actions),
## in the colony binding tables (ui/colony/colony_bindings.gd) or named as a KEY_F code in
## any app script outside tests/.
##   godot --headless --path game --script res://tests/no_f_keys_test.gd
## Prints PASS/FAIL lines, exits 0 only if all passed.

const Bindings := preload("res://ui/colony/colony_bindings.gd")

var failures := 0


func check(ok: bool, what: String) -> void:
	print(("PASS " if ok else "FAIL ") + what)
	if not ok:
		failures += 1


static func is_f_key(code: int) -> bool:
	return code >= KEY_F1 and code <= KEY_F12


## The F keys an action's events bind.
static func f_events(action: StringName) -> Array:
	var found := []
	for e in InputMap.action_get_events(action):
		if e is InputEventKey and (is_f_key(e.keycode) or is_f_key(e.physical_keycode)):
			found.append(OS.get_keycode_string(e.keycode if e.keycode != 0 else e.physical_keycode))
	return found


func _initialize() -> void:
	# The detector itself: an action bound to F4 is caught.
	var probe := InputEventKey.new()
	probe.physical_keycode = KEY_F4
	InputMap.add_action("no_f_keys_probe")
	InputMap.action_add_event("no_f_keys_probe", probe)
	check(not f_events("no_f_keys_probe").is_empty(), "the check catches an action bound to F4")
	InputMap.erase_action("no_f_keys_probe")

	# The shell adds its actions at startup; add them the same way.
	var main: Node = load("res://main.gd").new()
	main.call("_actions")
	main.free()
	check(InputMap.has_action("shell_metrics"), "the shell's actions are in the input map")
	var bad := []
	for a in InputMap.get_actions():
		var f := f_events(a)
		if not f.is_empty():
			bad.append("%s: %s" % [a, ", ".join(f)])
	check(bad.is_empty(), "no input map action is bound to F1–F12 %s" % str(bad))

	bad = []
	for action in Bindings.KEYS:
		for k in Bindings.KEYS[action]:
			if is_f_key(int(k)):
				bad.append(action)
	for tab in Bindings.PLAN_KEYS:
		for tool in Bindings.PLAN_KEYS[tab]:
			if is_f_key(int(Bindings.PLAN_KEYS[tab][tool])):
				bad.append("%s/%s" % [tab, tool])
	check(bad.is_empty(), "no colony binding is an F key %s" % str(bad))

	var re := RegEx.create_from_string("\\bKEY_F([1-9]|1[0-2])\\b")
	bad = []
	for path in _scripts("res://"):
		var text := FileAccess.get_file_as_string(path)
		for m in re.search_all(text):
			bad.append("%s: %s" % [path, m.get_string()])
	check(bad.is_empty(), "no app script names an F1–F12 key code %s" % str(bad))

	quit(0 if failures == 0 else 1)


## Every .gd under `dir`, skipping tests/, addons/ and dot directories.
func _scripts(dir: String) -> Array:
	var out := []
	var d := DirAccess.open(dir)
	if d == null:
		return out
	for sub in d.get_directories():
		if sub.begins_with(".") or (dir == "res://" and sub in ["tests", "addons", "bin"]):
			continue
		out.append_array(_scripts(dir.path_join(sub)))
	for f in d.get_files():
		if f.ends_with(".gd"):
			out.append(dir.path_join(f))
	return out
