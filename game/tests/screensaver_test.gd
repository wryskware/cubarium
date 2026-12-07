extends SceneTree
## SCREENSAVER, independent: the app shell's screensaver mode, headless, against a fake session
## and a fake view (no terrain, no world ticks):
##   godot --headless --path game --script res://tests/screensaver_test.gd
## Each case starts its own main.tscn with `screensaver` / `screensaver_save` set before it
## enters the tree (what `--screensaver [SAVE]` sets) over its own small saves folder.
## Checks: with no SAVE it loads the save the title's Continue loads in the same fixture, with
## no click, and once loaded nothing covers the world and it runs; a slot name loads that slot
## (a manual snapshot with its progress going to its world's autosave); a save folder's path,
## absolute or relative to the launching shell's PWD, makes its parent the run's saves root;
## no save, a missing slot or a failed load stay on the title with a notice; without the mode
## startup waits on the title; quitting (Quit or a window close) asks for the autosave before
## the quit hook runs. Not checked: the cursor hiding (headless Godot keeps the mouse mode at
## VISIBLE whatever is set, so it can't be seen here) and the command-line parsing itself.
## Prints PASS/FAIL lines; exits 0 only if all passed.

const MAIN := preload("res://main.tscn")
const Saves := preload("res://ui/saves.gd")

var failures := 0
var scratch := ""


## The session as far as the shell asks it. Its save listing is the folder it is asked about
## (every sub-folder a loadable slot), so a changed saves root lists that root's slots.
class FakeSession extends RefCounted:
	var live := false
	var paused := true
	var home_path := ""
	var generation := 0
	var notices: Array = []
	var save_notices: Array = []
	## What the next load does: "hold" (installs on `finish_load`) or "fail".
	var load_mode := "hold"
	var held_load := {}
	## Every load asked for, [path, attached home].
	var loads: Array = []
	## The order of autosaves and quits: "autosave:<home>", "quit".
	var events: Array = []

	func status() -> Dictionary:
		return {"running": live, "paused": paused, "saving": false, "loading": false, "generation": generation}
	func founding() -> Dictionary:
		return {"state": "done"}
	func home() -> String:
		return home_path if live else ""
	func attach_home(path: String) -> void:
		home_path = path
	func pause() -> void:
		paused = true
	func resume() -> void:
		paused = false
	func cancel() -> void:
		pass
	func close() -> void:
		live = false
	func query(kind: String, args):
		if kind != "saves":
			return {}
		var rows: Array = []
		var dir: String = args.get("dir", "") if args is Dictionary else ""
		var names := Array(DirAccess.get_directories_at(dir)) if dir != "" and DirAccess.dir_exists_absolute(dir) else []
		names.sort()
		for n in names:
			rows.append({"name": n, "loadable": true})
		return rows
	func query_send(_kind: String, _args) -> int:
		return -1
	func take_reply(_ticket: int):
		return null
	func take_notices() -> Array:
		var result := notices
		notices = []
		return result
	func take_save_notices() -> Array:
		var result := save_notices
		save_notices = []
		return result
	func autosave() -> String:
		events.append("autosave:" + home_path)
		DirAccess.make_dir_recursive_absolute(home_path)
		save_notices.append({"kind": "autosaved", "path": home_path, "requested": true})
		return ""
	func load_with_home(path: String, attached: String) -> void:
		loads.append([path, attached])
		if load_mode == "fail":
			notices.append({"kind": "load_failed", "text": "fixture broken save"})
			return
		held_load = {"home": attached}
	func finish_load() -> void:
		home_path = held_load["home"]
		held_load = {}
		live = true
		generation += 1
		notices.append({"kind": "loaded"})


class FakeView extends Node:
	var frame_generation := 7
	var lighting_ready := false
	var input_enabled := true
	func reset_framing() -> void:
		pass
	func stop_follow() -> void:
		pass
	func set_highlight(_id: int) -> void:
		pass
	func follow(_id: int) -> void:
		pass
	func capture(_size: Vector2i) -> Image:
		return null


func _initialize() -> void:
	run.call_deferred()


func check(ok: bool, what: String) -> void:
	print(("PASS " if ok else "FAIL ") + what)
	if not ok:
		failures += 1


func frames(n: int) -> void:
	for i in n:
		await process_frame


## A saves folder at `dir` holding `slots` (empty folders; the fake lists them). `homes`: a
## manual snapshot's attached autosave, {snapshot: autosave}.
func make_saves(dir: String, slots: Array, homes := {}) -> void:
	DirAccess.make_dir_recursive_absolute(dir)
	for s in slots:
		DirAccess.make_dir_recursive_absolute(dir.path_join(s))
	for s in homes:
		var f := FileAccess.open(dir.path_join(s).path_join(Saves.HOME), FileAccess.WRITE)
		f.store_string(homes[s])
		f.close()


func write_last_slot(cfg: String, slot: String) -> void:
	var c := ConfigFile.new()
	c.set_value("shell", "last_slot", slot)
	c.save(cfg)


## A main.tscn over case folder `dir` (saves root `dir/saves` unless `saves_root` says),
## with the fake session and view swapped in before its deferred start-up runs.
func start(dir: String, on: bool, save := "", saves_root := "", fake: FakeSession = null) -> Dictionary:
	if fake == null:
		fake = FakeSession.new()
	var main = MAIN.instantiate()
	main.saves_root = saves_root if saves_root != "" else dir.path_join("saves")
	main.settings_path = dir.path_join("shell.cfg")
	main.quit_hook = func(): fake.events.append("quit")
	main.screensaver = on
	main.screensaver_save = save
	root.add_child(main)
	# No await between entering the tree and the swap: the screensaver's start is deferred
	# past this, so it already talks to the fake.
	main.session = fake
	var view := FakeView.new()
	main.add_child(view)
	main.world_view = view
	await frames(3)
	return {"main": main, "fake": fake, "view": view}


## Finish the held load and let the view draw the new world.
func finish(c: Dictionary) -> void:
	c["fake"].finish_load()
	await frames(3)
	c["view"].frame_generation += 1
	await frames(3)


func stop(c: Dictionary) -> void:
	c["main"].queue_free()
	await frames(2)


func said_any(main, pred: Callable) -> bool:
	return main.notices.said.any(pred)


func run() -> void:
	scratch = OS.get_user_data_dir().path_join("screensaver-test-%d" % Time.get_ticks_usec())
	DirAccess.make_dir_recursive_absolute(scratch)
	var slots := ["World 1 (autosave)", "World 2 (autosave)", "World 2 snap"]
	var homes := {"World 2 snap": "World 2 (autosave)"}
	var c: Dictionary
	var main

	# The reference: what Continue loads in this fixture, from the title, with a click.
	var ref_dir := scratch.path_join("continue")
	make_saves(ref_dir.path_join("saves"), slots, homes)
	write_last_slot(ref_dir.path_join("shell.cfg"), "World 2 snap")
	c = await start(ref_dir, false)
	main = c["main"]
	# Continue opens the save its card shows (REV-TABS 18, cfb049bdd). The title card was filled
	# at start-up from the real session, before the fake was swapped in; fill it again the way
	# the shell does, from the fixture's saves list.
	main.menu.open(false, main._continue_save())
	await frames(1)
	main.menu.chosen.emit("resume")
	await frames(2)
	var continue_load: Array = c["fake"].loads[0] if c["fake"].loads.size() > 0 else []
	check(continue_load.size() == 2, "reference: Continue starts a load: %s" % [c["fake"].loads])
	# The fixture is only telling if Continue's pick is not merely the first listed slot.
	check(continue_load.size() == 2 and continue_load[0].get_file() != slots[0],
		"reference: the fixture's last slot steers Continue away from the first slot: %s" % [continue_load])
	await stop(c)

	# 1. Screensaver, no SAVE, same fixture: that same load, with no click; then the world runs.
	var ss_dir := scratch.path_join("continue-ss")
	make_saves(ss_dir.path_join("saves"), slots, homes)
	write_last_slot(ss_dir.path_join("shell.cfg"), "World 2 snap")
	c = await start(ss_dir, true)
	main = c["main"]
	var fake: FakeSession = c["fake"]
	var expect_ss: Array = [ss_dir.path_join("saves").path_join(continue_load[0].get_file()),
		ss_dir.path_join("saves").path_join(continue_load[1].get_file())] if continue_load.size() == 2 else []
	check(fake.loads == [expect_ss], "screensaver with no SAVE loads what Continue loads, once, unclicked: %s vs %s" % [fake.loads, expect_ss])
	check(main.loading.visible, "its loading screen is up while the load is pending")
	await finish(c)
	check(not main.menu.visible, "loaded: the title menu is not visible")
	check(not main.overlay_open() and not main.loading.visible, "loaded: nothing covers the world")
	check(main.has_world() and not fake.paused and not main.player_paused, "loaded: the world runs (not paused)")

	# 7. Quitting saves first: the menu's Quit, then a window close.
	main.open_menu()
	main.menu.chosen.emit("quit")
	for i in 8:
		await process_frame
		if "quit" in fake.events:
			break
	var home: String = expect_ss[1] if expect_ss.size() == 2 else "?"
	check(fake.events == ["autosave:" + home, "quit"], "Quit asks for the autosave (into the world's own) before quitting: %s" % [fake.events])
	fake.events.clear()
	main.notification(Node.NOTIFICATION_WM_CLOSE_REQUEST)
	for i in 8:
		await process_frame
		if "quit" in fake.events:
			break
	check(fake.events == ["autosave:" + home, "quit"], "a window close asks for the autosave before quitting: %s" % [fake.events])
	await stop(c)

	# 2. SAVE = a slot name: that slot, not the last one.
	var named_dir := scratch.path_join("named")
	var named_saves := named_dir.path_join("saves")
	make_saves(named_saves, slots, homes)
	write_last_slot(named_dir.path_join("shell.cfg"), "World 2 (autosave)")
	c = await start(named_dir, true, "World 1 (autosave)")
	check(c["fake"].loads == [[named_saves.path_join("World 1 (autosave)"), named_saves.path_join("World 1 (autosave)")]],
		"SAVE \"World 1 (autosave)\" loads that slot, not the last one: %s" % [c["fake"].loads])
	await stop(c)
	# A manual snapshot named: it loads, attached to its world's autosave (where progress goes).
	c = await start(named_dir, true, "World 2 snap")
	check(c["fake"].loads == [[named_saves.path_join("World 2 snap"), named_saves.path_join("World 2 (autosave)")]],
		"SAVE naming a snapshot loads it, attached to its world's autosave: %s" % [c["fake"].loads])
	await stop(c)

	# 3. SAVE = an absolute save folder elsewhere: its parent is the run's saves root (over the
	# one given), its name the slot.
	var abs_dir := scratch.path_join("absolute")
	var elsewhere := abs_dir.path_join("elsewhere")
	make_saves(elsewhere, ["My World (autosave)", "Other (autosave)"])
	make_saves(abs_dir.path_join("saves"), ["My World (autosave)"])  # a decoy of the same name
	c = await start(abs_dir, true, elsewhere.path_join("My World (autosave)"))
	main = c["main"]
	check(main.saves.root == elsewhere, "an absolute SAVE's parent becomes the saves root: \"%s\"" % main.saves.root)
	check(c["fake"].loads == [[elsewhere.path_join("My World (autosave)"), elsewhere.path_join("My World (autosave)")]],
		"an absolute SAVE loads that folder: %s" % [c["fake"].loads])
	await stop(c)

	# 3b. A relative SAVE resolves against the launching shell's PWD, not Godot's cwd (game/).
	var rel_dir := scratch.path_join("relative")
	make_saves(rel_dir.path_join("shell-here").path_join("rel saves"), ["Rel World (autosave)"])
	var old_pwd := OS.get_environment("PWD")
	OS.set_environment("PWD", rel_dir.path_join("shell-here"))
	# Godot's working directory (game/, from --path) must not hold the same relative path, or
	# resolving against it could pass too.
	var under_cwd := ProjectSettings.globalize_path("res://").path_join("rel saves")
	var cwd_has := DirAccess.dir_exists_absolute(under_cwd)
	c = await start(rel_dir, true, "rel saves/Rel World (autosave)")
	OS.set_environment("PWD", old_pwd)
	main = c["main"]
	var rel_root := rel_dir.path_join("shell-here").path_join("rel saves")
	check(not cwd_has, "fixture: game/ holds no \"rel saves\" folder")
	check(main.saves.root == rel_root, "a relative SAVE's parent is under the shell's PWD: \"%s\"" % main.saves.root)
	# A wrong resolution makes its saves root under game/: don't leave it there.
	if not cwd_has:
		for d in [under_cwd + ".staging", under_cwd]:
			if DirAccess.dir_exists_absolute(d):
				Saves.remove_tree(d)
	check(c["fake"].loads == [[rel_root.path_join("Rel World (autosave)"), rel_root.path_join("Rel World (autosave)")]],
		"a relative SAVE loads that folder: %s" % [c["fake"].loads])
	await stop(c)

	# 4. No save at all: the title, a notice, no load.
	var none_dir := scratch.path_join("none")
	make_saves(none_dir.path_join("saves"), [])
	c = await start(none_dir, true)
	main = c["main"]
	await frames(3)
	check(main.menu.visible and not main.loading.visible and c["fake"].loads.is_empty(),
		"no save: stays on the title, no load asked: %s" % [c["fake"].loads])
	check(said_any(main, func(t): return t.to_lower().contains("no save")),
		"no save: a notice says there is none to resume: %s" % [main.notices.said])
	await stop(c)

	# 5a. A named slot that doesn't exist.
	var missing_dir := scratch.path_join("missing")
	make_saves(missing_dir.path_join("saves"), ["World 1 (autosave)"])
	c = await start(missing_dir, true, "Nowhere (autosave)")
	main = c["main"]
	await frames(3)
	check(main.menu.visible and not main.loading.visible and c["fake"].loads.is_empty(),
		"a missing slot: stays on the title, no load asked: %s" % [c["fake"].loads])
	check(said_any(main, func(t): return t.contains("Nowhere (autosave)")),
		"a missing slot: the notice names it: %s" % [main.notices.said])
	await stop(c)

	# 5b. A load that fails.
	var fail_dir := scratch.path_join("fail")
	make_saves(fail_dir.path_join("saves"), ["World 1 (autosave)"])
	var failing := FakeSession.new()
	failing.load_mode = "fail"
	c = await start(fail_dir, true, "", "", failing)
	main = c["main"]
	await frames(3)
	check(failing.loads.size() == 1, "a failing load was asked once: %s" % [failing.loads])
	check(main.menu.visible and not main.loading.visible and not main.has_world(),
		"a failed load: back on the title, the loading screen cleared")
	check(said_any(main, func(t): return t.contains("World 1 (autosave)") and t.contains("fixture broken save")),
		"a failed load: the notice names the save and the problem: %s" % [main.notices.said])
	await stop(c)

	# 6. Without screensaver: the title waits, no load, even with a last slot and saves.
	var off_dir := scratch.path_join("off")
	make_saves(off_dir.path_join("saves"), slots, homes)
	write_last_slot(off_dir.path_join("shell.cfg"), "World 2 snap")
	c = await start(off_dir, false)
	main = c["main"]
	await frames(5)
	check(main.menu.visible and not main.loading.visible and c["fake"].loads.is_empty(),
		"without screensaver: the title waits, no load: %s" % [c["fake"].loads])
	await stop(c)

	Saves.remove_tree(scratch)
	print("SCREENSAVER TEST: %d failures" % failures)
	quit(0 if failures == 0 else 1)
