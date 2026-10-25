extends SceneTree
## Headless test of the Settings tab's Particle effects (FX-SETTING; mechanisms, no tuned
## numbers):
##   godot --headless --path game --script res://tests/particles_setting_test.gd
## With no level stored the page shows the level in force (the shell's `current_particle_level`);
## moving the slider stores [view] particles and reaches the world view at once; a second
## start with that settings file hands the stored level to the world view before anything
## is drawn and the page shows it. Prints PASS/FAIL lines, exits 0 only if all passed.

const TIMEOUT_S := 60.0

var main
var failures := 0
var cfg_path := ""
var saves_dir := ""


func check(ok: bool, what: String) -> void:
	print(("PASS " if ok else "FAIL ") + what)
	if not ok:
		failures += 1


func _initialize() -> void:
	saves_dir = OS.get_user_data_dir().path_join("particles-setting-saves")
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


func run() -> void:
	# First start: nothing stored, so the config's [particles] stand.
	var none := ConfigFile.new()
	none.set_value("view", "zoom_scope", true)
	none.save(cfg_path)
	await start()
	check(main.world_view.particles == "", "nothing stored: no level is asked of the renderer (%s asked)" % main.world_view.particles)
	var page = await open_page()
	var in_force: String = main.current_particle_level()
	check(page.visible and page.particle_level == in_force, "the page shows the level in force: %s (in force %s)" % [page.particle_level, in_force])
	# A level other than the one in force, so moving the slider is a change.
	var pick := "low" if in_force != "low" else "medium"
	page.choose_particles(pick)
	await frames(1)
	check(main.world_view.particle_level() == pick, "%s reaches the world view at once: %s" % [pick, main.world_view.particle_level()])
	var reread := ConfigFile.new()
	reread.load(cfg_path)
	check(reread.get_value("view", "particles", "") == pick, "%s is stored under [view]: %s" % [pick, reread.get_value("view", "particles", "")])
	check(reread.get_value("view", "zoom_scope", null) == true, "the other [view] settings stay")
	page.choose_particles("high")
	await frames(1)
	reread.load(cfg_path)
	check(reread.get_value("view", "particles", "") == "high", "High replaces it: %s" % reread.get_value("view", "particles", ""))
	main.queue_free()
	await frames(2)

	# Second start: the stored level is handed over at start-up and shown.
	await start()
	check(main.world_view.particle_level() == "high", "start-up hands the stored level to the world view: %s" % main.world_view.particle_level())
	page = await open_page()
	check(page.particle_level == "high" and page._particles.index == 3, "the page shows the stored level: %s (stop %d)" % [page.particle_level, page._particles.index])
	page.choose_particles("off")
	await frames(1)
	reread.load(cfg_path)
	check(reread.get_value("view", "particles", "") == "off" and main.world_view.particle_level() == "off",
		"Off is stored and reaches the view too (a picked Off still wins over the config)")
	finish()


func finish() -> void:
	print("PARTICLES SETTING %s (%d failures)" % ["OK" if failures == 0 else "FAILED", failures])
	DirAccess.remove_absolute(cfg_path)
	preload("res://ui/saves.gd").remove_tree(saves_dir)
	main.queue_free()
	await frames(2)
	quit(0 if failures == 0 else 1)


func frames(n: int) -> void:
	for i in n:
		await process_frame
