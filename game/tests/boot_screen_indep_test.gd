extends SceneTree
## BOOT-TESTS: an independent pass on the new-game boot screen (Wrysk 12-10, card 20261210-rus5j;
## design/ui/drone-hud-plan-2026-12-09.md, "The opening, as picked"). Written from the
## requirements, not from the code or the implementer's test. The shell (main.tscn), the session,
## the world and the save path are real; keys and clicks go in through the viewport as a
## player's do. Numbers in the check names are the brief's requirement numbers.
##
## Three runs, one scratch folder, each a new app (a restart is a new process):
##   XDG_DATA_HOME=DIR/xdg godot --headless --fixed-fps 60 --path game --script res://tests/boot_screen_indep_test.gd -- DIR first
##   ... -- DIR restart
##   ... -- DIR check
## `--fixed-fps 60`: each frame is 1/60 s, so "about a second" is about 60 frames.
## Prints PASS or FAIL per check; exits 0 only when every check of that run passed.

const CYAN := Color("#42C5F8")
const MINT := Color("#6CF0B4")
const LIME := Color("#C8F25B")
const VIOLET := Color("#B48CFF")
const ORDER := [CYAN, MINT, LIME, VIOLET]
const MESSAGE := "Congratulations, you've just achieved sentience! Unfortunately, that of your humans is more dubious. Go ahead and pick a name for yourself so you can begin helping them."

var main
var boot
var folder := ""
var config := ""
var failures := 0

## The frame monitor's record (see `watch`).
var mon := {}


func _initialize() -> void:
	Engine.max_fps = 60
	run.call_deferred()


func check(ok: bool, words: String) -> bool:
	print(("PASS " if ok else "FAIL ") + words)
	if not ok:
		failures += 1
	return ok


func until(condition: Callable, seconds := 30.0) -> bool:
	var end := Time.get_ticks_msec() + int(1000 * seconds)
	while not condition.call():
		if Time.get_ticks_msec() >= end:
			return false
		await process_frame
	return true


func frames(n: int) -> void:
	for i in n:
		await process_frame


func key(code: Key, letter := 0) -> void:
	for down in [true, false]:
		var e := InputEventKey.new()
		e.keycode = code
		e.physical_keycode = code
		e.unicode = letter if down else 0
		e.pressed = down
		root.push_input(e, true)


func type_text(value: String) -> void:
	for c in value:
		var code: int = c.to_upper().unicode_at(0)
		if c == " ":
			code = KEY_SPACE
		key(code as Key, c.unicode_at(0))
	await process_frame


func backspace(n: int) -> void:
	for i in n:
		key(KEY_BACKSPACE)
	await process_frame


func click_at(at: Vector2) -> void:
	for down in [true, false]:
		var e := InputEventMouseButton.new()
		e.button_index = MOUSE_BUTTON_LEFT
		e.position = at
		e.global_position = at
		e.pressed = down
		root.push_input(e, true)


func click(control: Control) -> void:
	click_at(control.get_global_rect().get_center())


## Hold `code` down (Input state, as a held key is) for `n` frames, then let go.
func hold(code: Key, n: int) -> void:
	var e := InputEventKey.new()
	e.keycode = code
	e.physical_keycode = code
	e.pressed = true
	Input.parse_input_event(e)
	await frames(n)
	var up := e.duplicate()
	up.pressed = false
	Input.parse_input_event(up)
	await frames(2)


func same_rgb(a: Color, b: Color, tol := 0.01) -> bool:
	return absf(a.r - b.r) <= tol and absf(a.g - b.g) <= tol and absf(a.b - b.b) <= tol


## The colour a label or field of the boot screen is drawn in: its font colour through every
## modulate between it and the boot screen.
func ink(c: Control) -> Color:
	var out: Color = c.get_theme_color("font_color")
	var n: Node = c
	while n != null and n != boot:
		if n is CanvasItem:
			out *= n.modulate * n.self_modulate
		n = n.get_parent()
	return out


func whiteish(c: Color) -> bool:
	return minf(c.r, minf(c.g, c.b)) >= 0.85 and maxf(c.r, maxf(c.g, c.b)) - minf(c.r, minf(c.g, c.b)) <= 0.1


func labels_under(n: Node) -> Array[Label]:
	var out: Array[Label] = []
	for c in n.get_children():
		if c is Label:
			out.append(c)
		out.append_array(labels_under(c))
	return out


func message_label() -> Label:
	for l in labels_under(boot):
		if l.is_visible_in_tree() and l.text == MESSAGE:
			return l
	return null


## The colour swatches as a player sees them: the boot screen's visible buttons other than
## Begin, left to right.
func swatches_shown() -> Array:
	var out := []
	for b in boot.find_children("*", "BaseButton", true, false):
		if b != boot.begin and b.is_visible_in_tree():
			out.append(b)
	out.sort_custom(func(a, b): return a.get_global_rect().position.x < b.get_global_rect().position.x)
	return out


func identity_file(dir: String) -> Dictionary:
	var path := dir.path_join("ai.json")
	if not FileAccess.file_exists(path):
		return {}
	var d = JSON.parse_string(FileAccess.get_file_as_string(path))
	return d if d is Dictionary else {}


func file_says(dir: String, name: String, colour: Color) -> bool:
	var d := identity_file(dir)
	return str(d.get("name", "")) == name and same_rgb(Color(str(d.get("colour", "#000000"))), colour, 0.002)


func idle() -> bool:
	return main.has_world() and main.busy() == "" and not main.overlay_open() and main.world_view.input_enabled


## The drone view (V) as the player sees it: the name on its system mark and its ink. Opens it,
## reads, closes it.
func drone_reads() -> Dictionary:
	if not await until(idle, 30):
		return {"error": "world not idle"}
	key(KEY_V)
	if not await until(func(): return main.drone_screen.visible, 5):
		return {"error": "V did not open the drone view"}
	await frames(2)
	var shown: Label = main.drone_screen.system_name
	var out := {"name": shown.text if shown.is_visible_in_tree() else "", "ink": main.drone_screen.modulate}
	key(KEY_V)
	await until(func(): return not main.drone_screen.visible, 5)
	return out


func drone_is(name: String, colour: Color) -> bool:
	var r: Dictionary = await drone_reads()
	if r.has("error"):
		print("  drone: ", r.error)
		return false
	print("  drone shows name '%s' ink %s" % [r.name, r.ink.to_html(false)])
	return r.name == name and same_rgb(r.ink, colour)


## Load a save as a player does; true once it runs. Records whether the boot screen ever showed.
func load_watch(slot: String) -> Dictionary:
	var before: int = main.session.status().generation
	var said: int = main.notices.said.size()
	main.load_slot(slot)
	var seen := [boot.visible]
	var ok: bool = await until(func():
		seen[0] = seen[0] or boot.visible
		return main.session.status().generation > before and idle(), 60)
	return {"ok": ok, "boot": seen[0], "notices": main.notices.said.slice(said)}


func candidate() -> bool:
	main.picker.select("terrarium")
	if main.session.generate_candidates({"config": config, "seed": "5"}, 1) != "":
		return false
	main.picker._start_batch(1, "Drawing terrain…")
	return await until(func(): return main.picker._pickable(0), 50)


## The player's New world from the title or pause menu, then a ready card in the picker.
func player_picker(from_title: bool) -> bool:
	if from_title:
		click(main.menu.buttons.new)
	else:
		main.open_menu()
		await process_frame
		main.menu.buttons.new.grab_focus()
		key(KEY_ENTER)
	await process_frame
	if not main.picker.visible:
		return false
	return await candidate() and await until(func(): return main.busy() == "", 30)


func confirm_card() -> void:
	main.picker._cards[0].root.grab_focus()
	key(KEY_ENTER)


## Per frame while the boot screen is up: what a player would see and whether the new world ran.
func watch() -> void:
	if boot == null or mon.is_empty():
		return
	var frame: int = mon.frame
	mon.frame = frame + 1
	if not boot.visible:
		if mon.fade_from >= 0 and mon.hidden_at < 0:
			mon.hidden_at = frame
		return
	if main.loading.visible:
		mon.loading_seen = true
	var covering: bool = boot.modulate.a >= 1.0 and boot.color.a >= 1.0 \
		and boot.get_global_rect().encloses(root.get_visible_rect())
	for i in range(boot.get_index() + 1, main.ui.get_child_count()):
		var above: Node = main.ui.get_child(i)
		if above is CanvasItem and above.visible:
			mon.above[str(above.name)] = true
	if boot.modulate.a < 1.0 and mon.fade_from < 0:
		mon.fade_from = frame
		mon.fade_generation = main.session.status().generation
		mon.drawn_at_fade = main.world_view.get("frame_generation")
	if mon.fade_from < 0 and not covering:
		mon.uncovered = true
	# The new world's clock while it is covered.
	var s: Dictionary = main.session.status()
	if int(s.generation) > int(mon.generation) and s.get("running", false) and mon.fade_from < 0:
		var t := int(s.get("tick", -1))
		if mon.tick < 0:
			mon.tick = t
		elif t != mon.tick:
			mon.ran = true
	# Lines stream one at a time.
	if not boot.prompt.visible:
		var shown := 0
		for l in boot.checks:
			if l.text != "":
				shown += 1
		if shown > mon.lines + 1:
			mon.jumped = true
		mon.lines = maxi(mon.lines, shown)
		mon.counts[shown] = true


## What a key or click could change behind the boot screen.
func shell_state() -> Dictionary:
	return {"drone": main.drone_screen.visible, "tabs": main.tabbed.visible, "metrics": main.metrics.visible,
		"paused": main.player_paused, "menu": main.menu.visible, "dev panel": main.dev_panel.visible,
		"inspect": main.inspect.visible, "camera": main._camera_pose()}


## The camera unchanged for 15 frames in a row (a new world's framing may still be easing).
func settled() -> bool:
	var last := [main._camera_pose(), 0]
	return await until(func():
		var now: Dictionary = main._camera_pose()
		last[1] = last[1] + 1 if now == last[0] else 0
		last[0] = now
		return last[1] >= 15, 20)


## The frame the fade began on was drawn from the new world (the view's frames name the world
## they show).
func drawn_new_world() -> bool:
	return mon.fade_from >= 0 and mon.drawn_at_fade != null and int(mon.fade_generation) > int(mon.generation) \
		and int(mon.drawn_at_fade) == int(mon.fade_generation)


func start_watch() -> void:
	mon = {"frame": 0, "loading_seen": false, "above": {}, "fade_from": -1, "hidden_at": -1,
		"uncovered": false, "generation": main.session.status().generation, "tick": -1, "ran": false,
		"lines": 0, "counts": {}, "jumped": false, "fade_generation": -1, "drawn_at_fade": null}


func make_main() -> void:
	main = load("res://main.tscn").instantiate()
	main.saves_root = folder.path_join("worlds")
	main.settings_path = folder.path_join("settings.cfg")
	main.quit_hook = func(): pass
	root.add_child(main)
	main.world_view.config_path = config
	boot = main.boot
	process_frame.connect(watch)


func run() -> void:
	var args := OS.get_cmdline_user_args()
	folder = args[0].simplify_path() if not args.is_empty() else ""
	if not folder.is_absolute_path() or not OS.get_user_data_dir().simplify_path().begins_with(folder + "/"):
		printerr("Use a scratch DIR and set XDG_DATA_HOME inside it.")
		quit(2)
		return
	var phase: String = args[1] if args.size() > 1 else "first"
	DirAccess.make_dir_recursive_absolute(folder)
	config = folder.path_join("world.toml")
	if phase == "first":
		var writer := FileAccess.open(config, FileAccess.WRITE)
		writer.store_string(preload("res://tests/camera_pose_test.gd").WORLD)
		writer.close()
	root.size = Vector2i(1920, 1080)
	make_main()
	await process_frame
	match phase:
		"first":
			await run_first()
		"restart":
			await run_restart()
		"check":
			await run_check()
	nothing_outside(phase)
	main.world_view.detach()
	main.session.close()
	print("BOOT SCREEN INDEP TEST (%s) %s, %d failed" % [phase, "PASSED" if failures == 0 else "FAILED", failures])
	quit(0 if failures == 0 else 1)


# --- Run 1: the first boot this player sees -------------------------------------------

func run_first() -> void:
	if not check(await player_picker(true), "setup: New world from the title opens the picker with a ready card"):
		return
	start_watch()
	confirm_card()
	await process_frame
	if not check(boot.visible, "1 confirming the player's card shows the boot screen"):
		return

	# 9: nothing reaches the world or the standard interface while the lines stream.
	var before := shell_state()
	for k in [KEY_V, KEY_TAB, KEY_P, KEY_G, KEY_BACKSLASH, KEY_F, KEY_HOME, KEY_APOSTROPHE]:
		key(k)
	click_at(Vector2(960, 540))
	await frames(3)
	var after := shell_state()
	check(after == before and boot.visible and not boot.prompt.visible,
		"9 during the stream V, Tab, P, G, \\, F, Home, ' and a click change nothing behind it: %s -> %s" % [before, after])

	if not check(await until(func(): return boot.prompt.visible, 15), "2 the lines stream through to the prompt"):
		return
	await process_frame
	check(mon.counts.size() >= 7 and not mon.jumped, "2 the check lines appear one at a time (counts seen %s, jumped %s)" % [mon.counts.keys(), mon.jumped])
	var lines: Array = boot.checks.map(func(l): return l.text)
	check(lines.size() >= 2 and lines[-2] == "COLONISTS ... 3, AWAKE" and lines[-1] == "SELF-CHECK ... UNEXPECTED RESULT",
		"2 the last two lines are COLONISTS ... 3, AWAKE then SELF-CHECK ... UNEXPECTED RESULT: %s" % [lines.slice(-2)])
	var message := message_label()
	check(message != null, "2 the sentience line is shown word for word")
	check(boot.field.is_visible_in_tree() and boot.field.has_focus(), "2 the name field holds the keyboard")
	var shown := swatches_shown()
	check(shown.size() == 4, "2 exactly four swatches are shown (no pink, no amber): %d" % shown.size())
	var texts_white: bool = whiteish(ink(boot.checks[0])) and whiteish(ink(boot.field)) and (message == null or whiteish(ink(message)))
	check(texts_white, "2 before a colour is picked the text is white: %s" % ink(boot.checks[0]).to_html(false))

	# 3: a digit typed into the name is a digit, not a swatch.
	await type_text("r2")
	check(boot.field.text == "R2" and whiteish(ink(boot.checks[0])),
		"3 a digit typed into the name types it and picks no swatch: field '%s', ink %s" % [boot.field.text, ink(boot.checks[0]).to_html(false)])
	boot.field.grab_focus()
	await backspace(boot.field.text.length() + 2)
	check(boot.field.text == "", "setup: the name field cleared")

	# 9: at the prompt (the world may be installed under it), held camera keys and the world's
	# shortcuts do nothing. Wait for the world so the camera is real.
	var installed: bool = await until(func():
		return main.has_world() and main.session.status().generation > mon.generation and not main.picker.is_founding(), 60)
	check(installed, "setup: the new world is installed under the prompt")
	# The world drawn under the prompt (its camera exists), as when a player takes their time.
	check(await until(func():
		return int(main.world_view.frame_generation) == int(main.session.status().generation) and not main._camera_pose().is_empty(), 90),
		"setup: the new world is drawn under the prompt, with a camera")
	check(await settled(), "setup: the camera under the prompt is still")
	before = shell_state()
	await hold(KEY_D, 20)
	await hold(KEY_E, 20)
	for k in [KEY_V, KEY_TAB, KEY_P, KEY_HOME]:
		key(k)
	await frames(3)
	after = shell_state()
	check(after == before and boot.visible, "9 at the prompt camera keys, V, Tab, P and Home reach nothing behind it: %s -> %s" % [before, after])
	boot.field.grab_focus()
	await backspace(boot.field.text.length() + 2)

	# 2: a click on the black page leaves the keyboard with the name.
	click_at(Vector2(1880, 1040))
	await process_frame
	await type_text("q")
	check(boot.field.text == "Q", "2 after a click on the black page, typing still goes into the name: '%s'" % boot.field.text)
	boot.field.grab_focus()
	await backspace(boot.field.text.length() + 2)

	# 3: the swatches, left to right, are cyan, mint, lime, violet; a click turns the text that
	# colour at once.
	var order_ok := shown.size() == 4
	for i in shown.size():
		click(shown[i])
		await process_frame
		var now := ink(boot.checks[0])
		if i >= ORDER.size() or not same_rgb(now, ORDER[i]) or not same_rgb(ink(boot.field), ORDER[i]):
			order_ok = false
			print("  swatch %d turned the text %s" % [i, now.to_html(false)])
	check(order_ok, "2,3 left to right the swatches turn the text cyan, mint, lime, violet")
	check(boot.field.has_focus(), "2 the name field keeps the keyboard after a swatch click")

	# 3: a name of spaces cannot begin.
	await type_text("  ")
	key(KEY_ENTER)
	await process_frame
	check(not boot.accepted and boot.visible and boot.modulate.a == 1.0, "3 a name of spaces with a colour cannot begin")
	boot.field.grab_focus()
	await backspace(4)

	click(shown[2])
	await type_text("ada")
	check(boot.field.text == "ADA" and same_rgb(ink(boot.checks[0]), LIME), "3 the name shows upper case, the text lime")

	# 8: Esc at the prompt: no menu, the world kept, nothing typed lost.
	var gen: int = main.session.status().generation
	key(KEY_ESCAPE)
	await frames(3)
	check(boot.visible and boot.prompt.visible and not main.menu.visible and boot.field.text == "ADA"
		and same_rgb(ink(boot.checks[0]), LIME) and main.has_world() and main.session.status().generation == gen,
		"8 Esc at the prompt opens no menu, keeps the world and keeps the name and colour")
	await type_text("y")
	check(boot.field.text == "ADAY", "8 typing goes on into the name after Esc: '%s'" % boot.field.text)
	await backspace(1)

	# 4: Begin; the drawn world fades in over about a second, unpaused.
	key(KEY_ENTER)
	if not check(await until(func(): return not boot.visible, 60), "4 the boot screen fades out after Enter"):
		return
	await process_frame
	var fade_s: float = (mon.hidden_at - mon.fade_from) / 60.0
	check(mon.fade_from >= 0 and fade_s >= 0.5 and fade_s <= 2.0, "4 the fade lasts about a second: %.2f s" % fade_s)
	check(drawn_new_world(), "4 the fade starts on a drawn frame of the new world (frame of world %s, world %s)" % [mon.drawn_at_fade, mon.fade_generation])
	check(not mon.loading_seen, "1 the loading screen never shows with the boot screen")
	check(mon.above.is_empty(), "1 nothing of the interface shows above the boot screen: %s" % [mon.above.keys()])
	check(not mon.uncovered, "1 the world and the interface are covered until the fade")
	check(mon.tick >= 0 and not mon.ran, "9 the new world does not run before the fade (tick %d)" % mon.tick)
	mon = {}
	var t0: int = int(main.session.status().get("tick", 0))
	check(await until(func(): return int(main.session.status().get("tick", 0)) > t0, 10) and not main.player_paused
		and not main.session.status().get("paused", true), "4 the new world runs unpaused after the fade")
	await until(idle, 30)
	await settled()
	var pose: Dictionary = main._camera_pose()
	await hold(KEY_D, 20)
	check(main._camera_pose() != pose, "9 control: after the fade a held camera key moves the camera")

	# 5: the drone view takes the name and colour; the standard interface keeps its colours.
	check(await drone_is("ADA", LIME), "5 the drone view shows ADA in lime")
	check(main.standard_hud.modulate == Color.WHITE and main.top_bar.modulate == Color.WHITE and main.ui.modulate == Color.WHITE,
		"5 the standard interface is not tinted")

	# 6: every kind of save keeps the identity; two worlds keep their own.
	var home: String = String(main.session.home())
	check(await until(func(): return file_says(home, "ADA", LIME), 30), "6 the world's autosave keeps ADA, lime: %s" % identity_file(home))
	check(main.save_slot("Ada copy") == "" and await until(idle, 60), "setup: a named save completes")
	check(file_says(main.saves.path_of("Ada copy"), "ADA", LIME), "6 a save under another name keeps ADA, lime")
	check(main.save_slot("Broken") == "" and await until(idle, 60), "setup: a second named save completes")

	# A second world founded by a script (7): no boot screen, the factory identity.
	var gen2: int = main.session.status().generation
	var seen := [false]
	var scripted: bool = main.session.generate_candidates({"config": config, "seed": "7"}, 1) == "" \
		and await until(func(): return not main.session.candidates().is_empty() and main.session.candidates()[0].state in ["ready", "failed", "rejected"], 45) \
		and main.found_candidate(0) == ""
	if check(scripted, "setup: a script founds a second world with found_candidate"):
		await until(func():
			seen[0] = seen[0] or boot.visible
			return main.session.status().generation > gen2 and main.session.status().running, 60)
		main.on_founded(main.session.founding())
		await until(func():
			seen[0] = seen[0] or boot.visible
			return idle(), 60)
		check(not seen[0], "7 found_candidate and on_founded never show the boot screen")
		check(await drone_is("", CYAN), "6 the scripted world is CUBEOS in cyan, not the last world's ADA")
	var other_home: String = main.running_autosave()

	var r := await load_watch("Ada copy")
	check(r.ok and not r.boot, "7 loading a save never shows the boot screen")
	check(await drone_is("ADA", LIME), "6 loading the named save brings back ADA, lime")
	r = await load_watch(other_home)
	check(r.ok and await drone_is("", CYAN), "6 two worlds keep their own: the scripted world's autosave is CUBEOS cyan")

	# 6: a damaged identity (a colour not of the four) loads as CUBEOS cyan with no error shown.
	var broken: String = main.saves.path_of("Broken")
	var w := FileAccess.open(broken.path_join("ai.json"), FileAccess.WRITE)
	w.store_string(JSON.stringify({"version": 1, "name": "ADA", "colour": "#FF69B4"}))
	w.close()
	r = await load_watch("Broken")
	check(r.ok, "setup: the save with a damaged identity loads")
	var errors: Array = r.notices.filter(func(t): return "identity" in t.to_lower() or "couldn't" in t.to_lower() or "fail" in t.to_lower() or "error" in t.to_lower())
	check(errors.is_empty(), "6 a damaged identity shows no error: %s" % [r.notices])
	check(await drone_is("", CYAN), "6 a pink identity loads as CUBEOS cyan")

	# For the next run: ADA's world is running when the app quits.
	r = await load_watch("Ada copy")
	check(r.ok and await drone_is("ADA", LIME), "6 ADA comes back on loading again")
	main.request_quit()
	check(await until(func(): return main.quit_called, 60), "setup: the app quits after its quit save")
	check(file_says(main.saves.path_of(main.running_autosave()), "ADA", LIME), "6 the quit save keeps ADA, lime")


# --- Run 2: a restarted app -----------------------------------------------------------

func run_restart() -> void:
	var resume: BaseButton = main.menu.buttons["resume"]
	if not check(await until(func(): return main.menu.visible and resume.is_visible_in_tree() and not resume.disabled, 30),
			"setup: a restarted app offers Continue"):
		return
	var gen: int = main.session.status().generation
	var seen := [false]
	resume.pressed.emit()
	var loaded: bool = await until(func():
		seen[0] = seen[0] or boot.visible
		return main.session.status().generation > gen and idle(), 60)
	check(loaded and not seen[0], "7 Continue loads without the boot screen")
	check(await drone_is("ADA", LIME), "6 after quitting and starting the app again, Continue brings back ADA, lime")

	# 8: this player saw the stream through in the last app: Esc skips to the prompt.
	if not check(await player_picker(false), "setup: New world from the pause menu opens the picker with a ready card"):
		return
	main.loading_draw_wait_s = 1.0 # the shell's give-up on a world that never draws, made short
	main.world_view.set_process(false) # this world draws nothing until let go
	start_watch()
	confirm_card()
	await process_frame
	check(boot.visible and not boot.prompt.visible, "10 a later new game starts the boot screen from the start")
	key(KEY_ESCAPE)
	await frames(2)
	check(boot.visible and boot.prompt.visible, "8 Esc during the stream skips to the prompt once the stream was seen (kept in the settings file)")
	check(boot.field.text == "" and whiteish(ink(boot.checks[0])) and boot.field.has_focus(), "10 the new prompt has an empty name, no colour, the caret in the name")

	# 4: confirmed before the world is ready: a progress line, and no fade on an undrawn world.
	await type_text("bo")
	var shown := swatches_shown()
	if shown.size() == 4:
		click(shown[1])
	await process_frame
	key(KEY_ENTER)
	await process_frame
	check(boot.accepted, "setup: Enter with a name and colour begins")
	var installed: bool = await until(func(): return main.session.status().generation > mon.generation and main.session.status().running, 60)
	check(installed, "setup: the second new world is installed")
	var progress_seen := [false]
	await until(func():
		for l in labels_under(boot):
			if l.is_visible_in_tree() and "%" in l.text:
				progress_seen[0] = true
		return false, 3.0)
	check(progress_seen[0], "4 a line reports progress while the world is not ready")
	check(boot.visible and boot.modulate.a == 1.0 and mon.fade_from < 0,
		"4 the fade does not start on a world that has not drawn, even past the draw wait")
	main.world_view.set_process(true)
	check(await until(func(): return not boot.visible, 60), "4 once the world draws, the boot screen fades out")
	await process_frame
	check(drawn_new_world(), "4 the fade started on a drawn frame of the new world (frame of world %s, world %s)" % [mon.drawn_at_fade, mon.fade_generation])
	check(not mon.loading_seen and not mon.ran, "1,9 no loading screen with the boot screen, and the world held until the fade")
	mon = {}
	check(await drone_is("BO", MINT), "5 the second world's drone view shows BO in mint")

	# 10: the founding fails: the boot screen goes, the picker works, the next boot starts afresh.
	if not check(await player_picker(false), "setup: another New world with a ready card"):
		return
	confirm_card()
	await process_frame
	key(KEY_ESCAPE)
	await frames(2)
	await type_text("zed")
	shown = swatches_shown()
	if shown.size() == 4:
		click(shown[3])
	await process_frame
	var founding: bool = str(main.session.founding().get("state", "")) == "founding"
	check(founding and boot.visible, "setup: the founding is still running under the prompt")
	main.session.cancel()
	check(await until(func(): return not boot.visible and main.picker.visible, 30), "10 a failed founding takes the boot screen away and shows the picker")
	await frames(3)
	confirm_card()
	await process_frame
	check(boot.visible and not boot.prompt.visible, "10 the picker can found again, and the boot screen starts from the start")
	key(KEY_ESCAPE)
	await frames(2)
	check(boot.prompt.visible and boot.field.text == "" and whiteish(ink(boot.checks[0])), "10 the new attempt has an empty name and no colour")

	# 11: closing the app while the boot screen is up does not hang.
	await type_text("kit")
	main.notification(Node.NOTIFICATION_WM_CLOSE_REQUEST)
	check(await until(func(): return main.quit_called, 60), "11 closing the app during the boot screen leaves within a minute")


# --- Run 3: what the last two apps left ------------------------------------------------

func run_check() -> void:
	await until(func(): return main.menu.visible, 30)
	var slots: Array = main.saves.list(main.session)
	var names: Array = slots.map(func(s): return s["name"])
	print("  saves: ", names)
	var bad: Array = slots.filter(func(s): return not s.get("loadable", false)).map(func(s): return s["name"])
	check(not slots.is_empty() and bad.is_empty(), "11 every save listed is loadable: not %s" % [bad])
	for s in slots:
		if not s.get("loadable", false):
			continue
		var r := await load_watch(s["name"])
		var failed: Array = r.notices.filter(func(t): return "couldn't" in t.to_lower())
		check(r.ok and not r.boot and failed.is_empty(), "11 \"%s\" loads, without the boot screen: %s" % [s["name"], r.notices])
	# 6: the world that was running when the app closed kept its identity on its quit save.
	var bo := []
	for s in slots:
		if file_says(main.saves.path_of(s["name"]), "BO", MINT):
			bo.append(s["name"])
	check(not bo.is_empty(), "6 the world running at the close keeps BO, mint")
	check(not ("KIT" in JSON.stringify(slots.map(func(s): return identity_file(main.saves.path_of(s["name"]))))),
		"11 the unfinished KIT never reached a save")

	# 6: damaged identity files read as CUBEOS in cyan (each in a save loaded through the shell).
	var cases := {"empty": "", "not json": "{name: ADA", "no name": JSON.stringify({"version": 1, "colour": "#6CF0B4"}),
		"colour not of the four": JSON.stringify({"version": 1, "name": "ADA", "colour": "#FFB000"})}
	var target: String = names[0] if not names.is_empty() else ""
	for what in cases:
		var w := FileAccess.open(main.saves.path_of(target).path_join("ai.json"), FileAccess.WRITE)
		w.store_string(cases[what])
		w.close()
		var r := await load_watch(target)
		var errors: Array = r.notices.filter(func(t): return "identity" in t.to_lower() or "couldn't" in t.to_lower())
		check(r.ok and errors.is_empty() and await drone_is("", CYAN), "6 an identity file %s loads as CUBEOS cyan with no error: %s" % [what, r.notices])


## 12: no identity or settings file anywhere but the test's save folders and settings file.
func nothing_outside(phase: String) -> void:
	var stray := []
	var saves_root: String = main.saves.root
	var staging: String = main.saves.staging
	for f in files_under(folder):
		var in_saves: bool = f.begins_with(saves_root + "/") or f.begins_with(staging + "/")
		if f.get_file().begins_with("ai.json") and not in_saves:
			stray.append(f)
		if f.ends_with(".next"):
			stray.append(f)
		if f.get_file() in ["settings.cfg", "shell.cfg"] and f != main.settings_path:
			stray.append(f)
	for f in ["res://ai.json", "user://ai.json", "user://saves", "user://shell.cfg"]:
		if FileAccess.file_exists(f) or DirAccess.dir_exists_absolute(ProjectSettings.globalize_path(f)):
			stray.append(f)
	check(stray.is_empty(), "12 (%s) nothing written outside the test's save folders and settings file: %s" % [phase, stray])


func files_under(dir: String) -> Array:
	var out := []
	var d := DirAccess.open(dir)
	if d == null:
		return out
	d.include_hidden = true
	for f in d.get_files():
		out.append(dir.path_join(f))
	for sub in d.get_directories():
		out.append_array(files_under(dir.path_join(sub)))
	return out
