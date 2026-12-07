extends SceneTree
## Headless test of the summon page (SUMMON-AGES; mechanisms, no tuned numbers):
##   godot --headless --path game --script res://tests/summon_ages_test.gd
## On a tiny bare world ready for colonists (`fauna.settlement.landing.ready.days=0`,
## `born_share=0`), the menu's Summon colonists opens the summon page in place of the menu
## (never stacked) with Young adults picked and focused and nothing sent; Back (the button, or
## Esc) returns to the menu and summons nobody; picking Mixed ages and Summon sends the summon
## edit with "mixed" and lands the party, closing the page; a page Summon left on Young adults
## sends "young". Prints PASS/FAIL lines, exits 0 only if all passed.

const TIMEOUT_S := 240.0
const TINY := "threads = 1\n[world]\nwidth = 48\nheight = 24\ndepth = 12\nvoxel_m = 0.25\n[world.landform]\npreset = 'default'\n[world.landform.water]\nmin_lake_m2 = 0.0\nmin_tier_pools = 0\n[world.founding]\nwater_preroll = 'simulate'\n"
const READY := ["fauna.settlement.landing.ready.days=0", "fauna.settlement.landing.ready.born_share=0"]

var main
var page
var failures := 0
var started := 0
var saves_dir := ""
var config_path := ""
var emitted: Array = []


func check(ok: bool, what: String) -> void:
	print(("PASS " if ok else "FAIL ") + what)
	if not ok:
		failures += 1


func _initialize() -> void:
	started = Time.get_ticks_msec()
	saves_dir = OS.get_user_data_dir().path_join("summon-ages-saves")
	preload("res://ui/saves.gd").remove_tree(saves_dir)
	DirAccess.remove_absolute(saves_dir + ".cfg")
	config_path = OS.get_user_data_dir().path_join("summon-ages-tiny.toml")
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
	# The loading screen (UI-LOAD) covers the shell and takes every key until the new world's
	# first picture; the page is used as a player would use it, after that.
	return await until(func(): return main.has_world() and main.busy() == "" and not main.loading.visible, 90.0)


## Open the menu, wait for its readiness answer, and press Summon colonists.
func open_page() -> bool:
	main.open_menu()
	await frames(1)
	if not await until(func(): return main._ready_ticket < 0, 10.0):
		return false
	var b: BaseButton = main.menu.buttons["summon"]
	if not (b.visible and not b.disabled):
		print("summon item: visible ", b.visible, " disabled ", b.disabled, " note ", main.menu._summon_note.text)
		return false
	b.pressed.emit()
	await frames(2)
	return true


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
	page = main.summon_page
	page.summon.connect(func(a): emitted.append(a))
	check(not page.visible, "the summon page is hidden at start-up")

	var ok := await found(READY)
	check(ok, "a ready bare tiny world runs (%d s)" % elapsed())
	if not ok:
		await finish()
		return

	# Opening: in place of the menu, Young adults picked and focused, nothing sent.
	check(await open_page(), "the menu offers Summon colonists, unlocked")
	check(page.visible and not main.menu.visible, "Summon colonists opens the summon page in place of the menu")
	check(main.overlay_open(), "the page counts as covering the world")
	check(page.ages == "young" and page.rows["young"].button_pressed and not page.rows["mixed"].button_pressed, "Young adults is picked by default")
	check(page.rows["young"].has_focus(), "and has the focus")
	check(main.summon_sent.is_empty() and main._summon_ticket < 0 and emitted.is_empty(), "opening the page sends nothing")

	# Back (the button) and Back (Esc): the menu again, nobody summoned.
	page.rows["mixed"].pressed.emit()
	check(page.ages == "mixed", "pressing Mixed ages picks it")
	page.back_button.pressed.emit()
	await frames(3)
	check(not page.visible and main.menu.visible, "Back returns to the pause menu")
	check(main.summon_sent.is_empty() and emitted.is_empty() and colonists() == 0, "Back sends nothing and lands nobody")
	check(await open_page(), "Summon colonists again")
	check(page.ages == "young", "the page opens on Young adults again")
	main.escape()
	await frames(3)
	check(not page.visible and main.menu.visible, "Esc on the page returns to the pause menu")
	check(main.summon_sent.is_empty() and colonists() == 0, "and sends nothing")

	# Keyboard: focus moves from Young adults down to Mixed ages; accepting it picks it.
	check(await open_page(), "Summon colonists once more")
	var down: Control = page.rows["young"].find_valid_focus_neighbor(SIDE_BOTTOM)
	check(down == page.rows["mixed"], "Down from Young adults is Mixed ages: %s" % str(down))

	# Mixed ages, Summon: the edit says mixed, the party lands, the page goes.
	page.rows["mixed"].pressed.emit()
	page.summon_button.pressed.emit()
	check(emitted == ["mixed"], "Summon emits the picked ages: %s" % str(emitted))
	check(main.summon_sent == {"colony": {"op": "summon", "ages": "mixed"}}, "the summon edit carries ages mixed: %s" % str(main.summon_sent))
	var landed := await until(func(): return main._summon_ticket < 0 and not page.visible and not main.menu.visible, 10.0)
	check(landed, "a landed summon closes the page and the menu")
	check(await until(func(): return colonists() > 0, 10.0), "the party stands in the world: %d" % colonists())
	check(main.colony.active, "colony mode turns on")

	# Young adults left as picked: the edit says young (a second world, one party a world).
	ok = await found(READY)
	check(ok, "a second ready world runs (%d s)" % elapsed())
	if ok:
		emitted.clear()
		check(await open_page(), "Summon colonists on the second world")
		page.summon_button.pressed.emit()
		check(main.summon_sent == {"colony": {"op": "summon", "ages": "young"}}, "Summon on the default sends ages young: %s" % str(main.summon_sent))
		check(await until(func(): return main._summon_ticket < 0 and colonists() > 0, 10.0), "and lands the party")
	await finish()


func finish() -> void:
	print("SUMMON AGES %s (%d failures)" % ["OK" if failures == 0 else "FAILED", failures])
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
