extends SceneTree
## LOAD-HOLD independent shell test (TESTS-SHELL), headless, with the implementer's fake
## session and fake view (tests/load_hold_test.gd):
##   godot --headless --path game --script res://tests/load_hold_indep_test.gd -- DIR
## DIR: a scratch directory (its saves and settings go in a new folder under it).
## From the owner's request and the package's rules, not the implementer's test:
## - a world whose view never draws is held from its install until the shell's time limit,
##   counted from the install (not let go at once), and then let go: never held for ever;
## - a second world opened after that one is held again from its load and let go by its own
##   first frame, and the first world's give-up leaves nothing behind that holds it.
## The time limit is the shell's `loading_draw_wait_s`, set short here (0.4 s): the test
## checks the rule, never the shipped number. Every wait is bounded by frames and a deadline.
## Prints PASS/FAIL lines; exits 0 only if all passed.

const MAIN := preload("res://main.tscn")
const Saves := preload("res://ui/saves.gd")
const Fakes := preload("res://tests/load_hold_test.gd")
const LIMIT_S := 0.4

var failures := 0


func _initialize() -> void:
	run.call_deferred()


func check(ok: bool, what: String) -> void:
	print(("PASS " if ok else "FAIL ") + what)
	if not ok:
		failures += 1


func frames(n: int) -> void:
	for i in n:
		await process_frame


## Frames until `done` holds or `seconds` pass; whether it held.
func within(seconds: float, done: Callable) -> bool:
	var deadline := Time.get_ticks_msec() + int(seconds * 1000.0)
	while not done.call():
		if Time.get_ticks_msec() > deadline:
			return false
		await process_frame
	return true


func run() -> void:
	var args := OS.get_cmdline_user_args()
	if args.is_empty():
		printerr("Provide a scratch directory")
		quit(1)
		return
	var temp: String = args[0].path_join("load-hold-indep-%d" % Time.get_ticks_usec())
	var main = MAIN.instantiate()
	main.saves_root = temp.path_join("saves")
	main.settings_path = temp.path_join("shell.cfg")
	main.quit_hook = func(): pass
	root.add_child(main)
	await frames(2)
	var fake = Fakes.FakeSession.new()
	main.session = fake
	var view = Fakes.FakeView.new()
	main.add_child(view)
	main.world_view = view
	for slot in ["World 1", "World 2"]:
		DirAccess.make_dir_recursive_absolute(main.saves.path_of(slot))
	fake.rows = [{"name": "World 1", "loadable": true}, {"name": "World 2", "loadable": true}]
	main.loading_draw_wait_s = LIMIT_S

	# A world whose view never draws.
	main.load_slot("World 1")
	await frames(3)
	check(fake.held and main.loading.visible, "held while the first world loads")
	# Loading takes a while before the install: the limit counts from the install, not the load.
	var t0 := Time.get_ticks_msec()
	await within(LIMIT_S * 1.5, func(): return Time.get_ticks_msec() - t0 > LIMIT_S * 1500.0)
	check(fake.held and main.loading.visible, "still held while it loads, past the limit, before its install")
	fake.finish_load()
	var installed_ms := Time.get_ticks_msec()
	await frames(2)
	check(fake.held and main.loading.visible, "installed and not drawn: still held, not let go at once")
	var released: bool = await within(LIMIT_S + 5.0, func(): return not fake.held)
	var waited := (Time.get_ticks_msec() - installed_ms) / 1000.0
	check(released and not main.loading.visible, "never drawn, it is let go when the limit runs out (after %.2f s)" % waited)
	check(waited >= LIMIT_S * 0.9, "and not before the limit (%.2f s of %.2f s)" % [waited, LIMIT_S])
	check(main.has_world() and not main.player_paused, "the first world runs, not paused by the hold")

	# A second world: held again from its load, let go by its own first frame.
	main.loading_draw_wait_s = 600.0
	main.load_slot("World 2")
	check(fake.held, "the second world's load holds again at once")
	await frames(3)
	fake.finish_load()
	await frames(3)
	check(fake.held and main.loading.visible, "the second world installed, not drawn: held")
	view.frame_generation += 1
	var let_go: bool = await within(5.0, func(): return not fake.held)
	check(let_go and not main.loading.visible, "its first frame lets it go")
	await frames(5)
	check(not fake.held, "and nothing holds it afterwards")

	main.queue_free()
	await frames(2)
	Saves.remove_tree(temp)
	Saves.remove_tree(temp.path_join("saves") + ".staging")
	print("LOAD HOLD INDEP TEST: %d failures" % failures)
	quit(0 if failures == 0 else 1)
