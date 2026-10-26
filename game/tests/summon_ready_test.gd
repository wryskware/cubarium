extends SceneTree
## Headless test of the pause menu's Summon colonists (SUMMON-READY; mechanisms, no tuned
## numbers):
##   godot --headless --path game --script res://tests/summon_ready_test.gd
## On a tiny bare world (no plants, no animals) the readiness check fails, so the item shows
## disabled with the check's words (prey) under it, and a summon sent anyway is refused and
## lands nobody. On the same bare world with the check asking for no days of food
## (`fauna.settlement.landing.ready.days=0`) the item is unlocked; pressing it lands the
## summon page, whose Summon lands the landing party, closes the menu and turns colony mode on; with colonists in the world the
## item is gone. Prints PASS/FAIL lines, exits 0 only if all passed.

const TIMEOUT_S := 240.0
const TINY := "threads = 1\n[world]\nwidth = 48\nheight = 24\ndepth = 12\nvoxel_m = 0.25\n[world.landform]\npreset = 'default'\n[world.landform.water]\nmin_lake_m2 = 0.0\nmin_tier_pools = 0\n[world.founding]\nwater_preroll = 'simulate'\n"

var main
var failures := 0
var started := 0
var saves_dir := ""
var config_path := ""


func check(ok: bool, what: String) -> void:
	print(("PASS " if ok else "FAIL ") + what)
	if not ok:
		failures += 1


func _initialize() -> void:
	started = Time.get_ticks_msec()
	saves_dir = OS.get_user_data_dir().path_join("summon-ready-saves")
	preload("res://ui/saves.gd").remove_tree(saves_dir)
	DirAccess.remove_absolute(saves_dir + ".cfg")
	config_path = OS.get_user_data_dir().path_join("summon-ready-tiny.toml")
	var f := FileAccess.open(config_path, FileAccess.WRITE)
	f.store_string(TINY)
	f.close()
	run()


## Found a tiny bare world with registry `sets` and run it in the shell; whether it runs.
func found(sets: Array) -> bool:
	var refused: String = main.session.generate_candidates({"config": config_path, "seed": "5", "empty": true, "sets": sets}, 1)
	if refused != "":
		print("candidate refused: ", refused)
		return false
	if not await until(func(): return main.session.candidates().size() == 1 and str(main.session.candidates()[0]["state"]) in ["ready", "failed", "rejected"], 90.0):
		return false
	if main.session.candidates()[0]["state"] != "ready":
		print("candidate: ", main.session.candidates()[0])
		return false
	var generation := int(main.session.status().get("generation", 0))
	var problem: String = main.found_candidate(0)
	if problem != "":
		print("found: ", problem)
		return false
	var done := await until(func():
		var st: Dictionary = main.session.status()
		return main.session.founding()["state"] != "founding" and int(st.get("generation", 0)) > generation and st.get("running", false), 120.0)
	if not done:
		print("founding: ", main.session.founding())
		return false
	main.on_founded(main.session.founding())
	return await until(func(): return main.has_world() and main.busy() == "", 30.0)


## Open the menu and wait for its readiness answer.
func menu_with_answer() -> bool:
	main.open_menu()
	await frames(1)
	return await until(func(): return main._ready_ticket < 0, 10.0)


func colonists() -> int:
	var pops = main.session.query("populations", null)
	if pops is Dictionary:
		for a in pops.get("animals", []):
			if a is Dictionary and str(a.get("species", "")) == "colonist":
				return int(a.get("alive", 0))
	return 0


func run() -> void:
	main = load("res://main.tscn").instantiate()
	main.saves_root = saves_dir
	main.settings_path = saves_dir + ".cfg"
	main.autoload = false
	main.quit_hook = func(): pass
	root.add_child(main)
	await frames(3)
	var summon: BaseButton = main.menu.buttons["summon"]
	var note: Label = main.menu._summon_note
	check(not summon.visible, "the title hub has no Summon colonists")

	# Locked: a bare world has no prey and no fruit.
	var ok := await found([])
	check(ok, "a bare tiny world runs (%d s)" % elapsed())
	if not ok:
		await finish()
		return
	check(await menu_with_answer(), "the menu has the readiness answer")
	check(summon.visible and summon.disabled, "on a world that is not ready Summon colonists shows, disabled")
	check(note.visible and note.text.contains("prey"), "and says why under it: %s" % note.text)
	var said := note.text
	main.summon_colonists()
	await until(func(): return main._summon_ticket < 0, 10.0)
	await frames(2)
	check(colonists() == 0 and not main.colony.active, "a summon sent anyway is refused and lands nobody")
	check(main.notices.said.size() > 0 and main.notices.said[-1].contains("prey"), "the refusal is said as a notice in the check's words: %s" % str(main.notices.said.slice(-1)))
	check(note.text == said and summon.disabled, "the item stays locked with the same words")
	main.close_menu()
	await frames(1)

	# Unlocked: the same bare world asking for no days of food or births.
	ok = await found(["fauna.settlement.landing.ready.days=0", "fauna.settlement.landing.ready.born_share=0"])
	check(ok, "the bare world with ready.days=0 and ready.born_share=0 runs (%d s)" % elapsed())
	if not ok:
		await finish()
		return
	check(await menu_with_answer(), "the menu has the readiness answer again")
	check(summon.visible and not summon.disabled, "on a ready world Summon colonists is unlocked")
	check(not note.visible, "with nothing said under it")
	summon.pressed.emit()
	await frames(1)
	check(main.summon_page.visible and not main.menu.visible, "pressing it opens the summon page in place of the menu (SUMMON-AGES)")
	main.summon_page.summon_button.pressed.emit()
	var landed := await until(func(): return main._summon_ticket < 0 and not main.menu.visible and not main.summon_page.visible, 10.0)
	check(landed, "summoning from the page closes it and the menu")
	check(main.colony.active, "colony mode turns on")
	var arrived := await until(func(): return colonists() > 0, 10.0)
	var party := int(main.session.query("colony", null).get("colonists", []).size())
	check(arrived and party == 3, "the landing party stands in the world: %d colonists (the party knob's 3)" % party)
	var stores: Array = main.session.query("colony", null).get("stores", [])
	check(stores.size() == 1 and str(stores[0].get("lots", [])).contains("meat"), "with its store and its provisions: %s" % str(stores))
	await frames(int(main.COLONY_CHECK_S * 60.0) + 30)
	check(main.colony.active, "colony mode stays on past the next populations check")
	check(await menu_with_answer(), "the menu answers with colonists in the world")
	check(not summon.visible and not note.visible, "with colonists in the world Summon colonists is gone")
	main.close_menu()
	await finish()


func finish() -> void:
	print("SUMMON READY %s (%d failures)" % ["OK" if failures == 0 else "FAILED", failures])
	main.queue_free()
	await frames(2)
	preload("res://ui/saves.gd").remove_tree(saves_dir)
	DirAccess.remove_absolute(saves_dir + ".cfg")
	DirAccess.remove_absolute(config_path)
	quit(0 if failures == 0 else 1)


func elapsed() -> int:
	return (Time.get_ticks_msec() - started) / 1000


func frames(n: int) -> void:
	for i in n:
		await process_frame


## Wait until `cond` holds, up to `timeout_s`; whether it did.
func until(cond: Callable, timeout_s: float) -> bool:
	var deadline := Time.get_ticks_msec() + int(timeout_s * 1000.0)
	while not cond.call():
		if Time.get_ticks_msec() > deadline or elapsed() > TIMEOUT_S:
			return false
		await process_frame
	return true
