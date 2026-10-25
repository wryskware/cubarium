extends SceneTree
## LIVE-TESTS (independent pass on LIVE-APP): headless test of the Settings tab's Animal style
## (Skin / Live: how rigged fine animals draw), shaped as particles_setting_test.gd:
##   godot --headless --path game --script res://tests/fine_draw_setting_test.gd
## Requirements (Wrysk 2026-10-24/25, the LIVE-APP brief): the choice sits beside the fine
## switch and detail, is stored under [view] fine_animal_draw, reaches the running renderer at
## once and is handed over again on the next start, like the fine detail setting.
## No default is pinned: the test reads the style in force and moves to the OTHER one, so it
## holds whichever style the config ships. Where a renderer is running (a world in view) its
## own answer is checked too; without one that check is said, not passed silently.
## Prints PASS/FAIL lines, exits 0 only if all passed.

const STOPS := ["skin", "live"]  # the slider's stops, left to right (Skin / Live)

var main
var failures := 0
var cfg_path := ""
var saves_dir := ""


func check(ok: bool, what: String) -> void:
	print(("PASS " if ok else "FAIL ") + what)
	if not ok:
		failures += 1


func _initialize() -> void:
	saves_dir = OS.get_user_data_dir().path_join("fine-draw-setting-saves")
	cfg_path = saves_dir + ".cfg"
	DirAccess.remove_absolute(cfg_path)
	run()


func start() -> void:
	main = load("res://main.tscn").instantiate()
	main.saves_root = saves_dir
	main.settings_path = cfg_path
	main.quit_hook = func(): pass
	root.add_child(main)
	await frames(3)


func open_page():
	main.menu.buttons["settings"].pressed.emit()
	await frames(1)
	return main.settings_page


## The running renderer's own style, or "" when none runs.
func renderer_draw() -> String:
	var r = main.world_view.renderer
	return "" if r == null else String(r.fine_animal_draw())


func check_renderer(want: String, when: String) -> void:
	var got := renderer_draw()
	if got == "":
		print("NOTE no renderer running %s: the renderer's own style is not checked" % when)
	else:
		check(got == want, "the running renderer draws %s %s: %s" % [want, when, got])


func stored() -> String:
	var reread := ConfigFile.new()
	reread.load(cfg_path)
	return str(reread.get_value("view", "fine_animal_draw", ""))


func run() -> void:
	var none := ConfigFile.new()
	none.set_value("view", "zoom_scope", true)
	none.save(cfg_path)

	# First start, nothing stored: the page shows the style in force, whatever it is.
	await start()
	var in_force: String = main.world_view.fine_animal_draw()
	check(in_force in STOPS, "a style is in force: %s" % in_force)
	var other: String = "live" if in_force == "skin" else "skin"
	var page = await open_page()
	check(page.visible and page.fine_draw == in_force and page._fine_draw.index == STOPS.find(in_force),
		"the page shows the style in force: %s (stop %d)" % [page.fine_draw, page._fine_draw.index])
	check(page.get_node_or_null("%FineDraw") != null and page.get_node_or_null("%FineDetail") != null,
		"Animal style sits on the page with Fine detail")

	# Moving the slider: stored under [view] and applied at once.
	page.choose_fine_draw(other)
	await frames(1)
	check(main.world_view.fine_animal_draw() == other, "%s reaches the world view at once: %s" % [other, main.world_view.fine_animal_draw()])
	check_renderer(other, "after the choice")
	check(stored() == other, "%s is stored under [view] fine_animal_draw: %s" % [other, stored()])
	var reread := ConfigFile.new()
	reread.load(cfg_path)
	check(reread.get_value("view", "zoom_scope", null) == true, "the other [view] settings stay")
	page.choose_fine_draw(in_force)
	await frames(1)
	check(stored() == in_force and main.world_view.fine_animal_draw() == in_force,
		"choosing %s back is stored and applied too (%s, %s)" % [in_force, stored(), main.world_view.fine_animal_draw()])
	page.choose_fine_draw(other)
	await frames(1)
	check(stored() == other, "and %s again: %s" % [other, stored()])
	main.queue_free()
	await frames(2)

	# Second start: the stored style is handed over at start-up and shown.
	await start()
	check(main.world_view.fine_animal_draw() == other, "start-up hands the stored %s to the world view: %s" % [other, main.world_view.fine_animal_draw()])
	check_renderer(other, "on the next start")
	page = await open_page()
	check(page.fine_draw == other and page._fine_draw.index == STOPS.find(other),
		"the page shows the stored style: %s (stop %d)" % [page.fine_draw, page._fine_draw.index])
	finish()


func finish() -> void:
	print("FINE DRAW SETTING %s (%d failures)" % ["OK" if failures == 0 else "FAILED", failures])
	DirAccess.remove_absolute(cfg_path)
	preload("res://ui/saves.gd").remove_tree(saves_dir)
	main.queue_free()
	await frames(2)
	quit(0 if failures == 0 else 1)


func frames(n: int) -> void:
	for i in n:
		await process_frame
