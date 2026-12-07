extends SceneTree
## SUMMON-AGES-TESTS: the independent pass over the summon page, end to end (mechanisms, no
## tuned numbers):
##   godot --headless --path game --script res://tests/summon_ages_indep_test.gd
## Requirements (Wrysk 2026-10-25): the menu's Summon colonists opens a page in place of the
## menu (never stacked on it), with Young adults selected by default and the focus on the page;
## Back and Esc return to the menu and summon nobody; Summon sends the choice and the sim lands
## the party at those ages. The ages are read back from the sim (`query("animal")`'s drawn
## `lifespan_s`, the remaining life at arrival), not from the page or the shell's own record.
##
## The life law is set here and tight: draws in [0.9, 1.1] medians, age at maturity m = 0.1, a
## colonist median of 3600 s (game). A young adult has (L - m) medians left, 2880..3600 s
## (game); a mixed arrival has (L - m)·U, under 2880 s with odds ~0.89 each, so a party of 4
## mixed arrivals all looking young has odds ~1e-4. Prints PASS/FAIL lines, exits 0 only if all
## passed.

const TIMEOUT_S := 240.0
const TINY := "threads = 1\n[world]\nwidth = 48\nheight = 24\ndepth = 12\nvoxel_m = 0.25\n[world.landform]\npreset = 'default'\n[world.landform.water]\nmin_lake_m2 = 0.0\nmin_tier_pools = 0\n[world.founding]\nwater_preroll = 'simulate'\n"
const LO := 0.9
const HI := 1.1
const M := 0.1
const MEDIAN_S := 3600.0
const PARTY := 4
## Slack on the bounds, seconds (game): far above a tick's rounding, far below the 720 s
## (game) gap the law leaves between the young floor and the median.
const SLACK_S := 1.0
const SETS := [
	"fauna.settlement.landing.ready.days=0",
	"fauna.settlement.landing.ready.born_share=0",
	"fauna.settlement.landing.party=4",
	"fauna.life.lifespan_shape=6",
	"fauna.life.lifespan_draw_min=0.9",
	"fauna.life.lifespan_draw_max=1.1",
	"fauna.life.arriving_age_min=0.1",
	"fauna.founders.colonist.core.lifespan_median_s=3600",
]

var main
var page
var failures := 0
var started := 0
var saves_dir := ""
var config_path := ""
var summoned: Array = []


func check(ok: bool, what: String) -> void:
	print(("PASS " if ok else "FAIL ") + what)
	if not ok:
		failures += 1


func _initialize() -> void:
	started = Time.get_ticks_msec()
	saves_dir = OS.get_user_data_dir().path_join("summon-ages-indep-saves")
	preload("res://ui/saves.gd").remove_tree(saves_dir)
	DirAccess.remove_absolute(saves_dir + ".cfg")
	config_path = OS.get_user_data_dir().path_join("summon-ages-indep-tiny.toml")
	var f := FileAccess.open(config_path, FileAccess.WRITE)
	f.store_string(TINY)
	f.close()
	run()


## Found a tiny bare world with `SETS` and run it in the shell; whether it runs.
func found() -> bool:
	var refused: String = main.session.generate_candidates({"config": config_path, "seed": "7", "empty": true, "sets": SETS}, 1)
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


## Open the pause menu, wait for its readiness answer, and choose Summon colonists.
func open_page() -> bool:
	main.open_menu()
	await frames(1)
	if not await until(func(): return main._ready_ticket < 0, 10.0):
		return false
	var b: BaseButton = main.menu.buttons["summon"]
	if not (b.visible and not b.disabled):
		print("summon item: visible ", b.visible, " disabled ", b.disabled)
		return false
	b.pressed.emit()
	await frames(2)
	return true


func colonist_ids() -> Array:
	var ids := []
	var c = main.session.query("colony", null)
	if c is Dictionary:
		for row in c.get("colonists", []):
			ids.append(int(row["id"]))
	return ids


## Each colonist's drawn lifespan (its remaining life at arrival), seconds (game), once the
## published snapshot has them all; [] if it never does.
func lifespans() -> Array:
	var out := []
	var ids := colonist_ids()
	var all := func() -> bool:
		out.clear()
		for id in ids:
			var q = main.session.query("animal", {"id": id})
			if not (q is Dictionary and q.get("animal") is Dictionary):
				return false
			out.append(float(q["animal"]["lifespan_s"]))
		return not ids.is_empty()
	if not await until(all, 15.0):
		return []
	return out.duplicate()


func focus_on_page() -> bool:
	var owner := root.gui_get_focus_owner()
	return owner != null and page.is_ancestor_of(owner)


## No summon in flight and nobody landed, after the menu's next readiness round trip.
func nobody_summoned(what: String) -> void:
	check(main._summon_ticket < 0 and summoned.is_empty(), what + ": no summon sent")
	await until(func(): return main._ready_ticket < 0, 10.0)
	check(colonist_ids().is_empty(), what + ": nobody landed")


func run() -> void:
	main = load("res://main.tscn").instantiate()
	main.saves_root = saves_dir
	main.settings_path = saves_dir + ".cfg"
	main.autoload = false
	main.quit_hook = func(): pass
	root.add_child(main)
	await frames(3)
	page = main.summon_page
	page.summon.connect(func(a): summoned.append(a))

	var ok := await found()
	check(ok, "a ready tiny world runs (%d s real)" % elapsed())
	if not ok:
		await finish()
		return

	# World 1. The page replaces the menu, Young adults picked, the focus on the page.
	check(await open_page(), "the menu offers Summon colonists, unlocked")
	check(page.visible and not main.menu.visible, "Summon colonists shows the page in place of the menu (menu hidden)")
	check(page.rows["young"].button_pressed and not page.rows["mixed"].button_pressed, "Young adults is selected when the page first opens")
	check(focus_on_page(), "the keyboard focus is on the page: %s" % [root.gui_get_focus_owner()])

	# Back (the button): the menu again, nothing summoned.
	page.back_button.pressed.emit()
	await frames(2)
	check(not page.visible and main.menu.visible, "Back returns to the pause menu")
	await nobody_summoned("Back")

	# Esc (a real key press through the viewport): the menu again, nothing summoned.
	check(await open_page(), "Summon colonists again")
	await key(KEY_ESCAPE)
	await frames(2)
	check(not page.visible and main.menu.visible, "Esc on the page returns to the pause menu (not to the world)")
	await nobody_summoned("Esc")

	# Summon left on the default: the sim lands young adults.
	check(await open_page(), "Summon colonists a third time")
	page.summon_button.pressed.emit()
	var landed := await until(func(): return main._summon_ticket < 0 and colonist_ids().size() > 0, 15.0)
	check(landed, "Summon on the default lands the party")
	check(not page.visible and not main.menu.visible, "and the page and the menu go")
	var young := await lifespans()
	check(young.size() == PARTY, "the party of %d stands in the world: %s" % [PARTY, young])
	var floor_s := (LO - M) * MEDIAN_S
	var roof_s := (HI - M) * MEDIAN_S
	var all_young := not young.is_empty()
	for l in young:
		all_young = all_young and l >= floor_s - SLACK_S and l <= roof_s + SLACK_S
	check(all_young, "every default-summoned colonist has a young adult's %d..%d s (game) left: %s" % [floor_s, roof_s, young])

	# World 2. Mixed ages picked by keyboard (Down, Enter); the sim lands mixed ages.
	ok = await found()
	check(ok, "a second ready world runs (%d s real)" % elapsed())
	if ok:
		summoned.clear()
		check(await open_page(), "Summon colonists on the second world")
		# The spec doesn't say whether the page remembers the last world's choice; reported only.
		print("INFO second world's page opens on young=%s mixed=%s" % [page.rows["young"].button_pressed, page.rows["mixed"].button_pressed])
		page.rows["young"].grab_focus()
		await key(KEY_DOWN)
		await key(KEY_ENTER)
		await frames(1)
		check(page.visible and page.rows["mixed"].button_pressed and not page.rows["young"].button_pressed,
			"Down and Enter from Young adults select Mixed ages (focus %s)" % [root.gui_get_focus_owner()])
		page.summon_button.pressed.emit()
		check(await until(func(): return main._summon_ticket < 0 and colonist_ids().size() > 0, 15.0), "Summon on Mixed ages lands the party")
		var mixed := await lifespans()
		check(mixed.size() == PARTY, "the party of %d stands in the world: %s" % [PARTY, mixed])
		var short := 0
		var over := 0
		for l in mixed:
			if l < floor_s - SLACK_S:
				short += 1
			if l > roof_s + SLACK_S:
				over += 1
		check(short > 0, "a mixed party has someone with under a young adult's %d s (game) left: %s" % [floor_s, mixed])
		check(over == 0, "and nobody past (L - m) medians: %s" % [mixed])
	await finish()


func finish() -> void:
	print("SUMMON AGES INDEP %s (%d failures)" % ["OK" if failures == 0 else "FAILED", failures])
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


func key(k: Key) -> void:
	for pressed in [true, false]:
		var e := InputEventKey.new()
		e.keycode = k
		e.physical_keycode = k
		e.pressed = pressed
		root.push_input(e)
		await process_frame


## Wait until `cond` holds, up to `timeout_s` (real); whether it did.
func until(cond: Callable, timeout_s: float) -> bool:
	var deadline := Time.get_ticks_msec() + int(timeout_s * 1000.0)
	while not cond.call():
		if Time.get_ticks_msec() > deadline or elapsed() > TIMEOUT_S:
			return false
		await process_frame
	return true
