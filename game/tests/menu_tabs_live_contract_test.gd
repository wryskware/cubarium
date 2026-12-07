extends SceneTree
## Headless integration of the production shell with a short, real world and a private save.
## Run with LIBGL_ALWAYS_SOFTWARE=1 and MESA_VK_DEVICE_SELECT=10de:2b85!.

const Main := preload("res://main.tscn")
const Saves := preload("res://ui/saves.gd")

var main
var session
var scratch: String
var failures := 0
var passed := 0
var failed := 0


func _initialize() -> void:
	run.call_deferred()


func run() -> void:
	var worktree := ProjectSettings.globalize_path("res://../").simplify_path()
	scratch = worktree.path_join(".menu-tabs-live-%d-%d" % [OS.get_process_id(), Time.get_ticks_usec()])
	if DirAccess.make_dir_absolute(scratch) != OK:
		print("SETUP FAILED: could not create private test directory")
		quit(1)
		return

	# The extension uses Godot's data directory for emergency saves on process signals.
	# Give that path the same isolation as the shell's explicit saves_root.
	OS.set_environment("XDG_DATA_HOME", scratch.path_join("userdata"))
	if not OS.get_user_data_dir().begins_with(scratch + "/"):
		await finish("Godot's user data directory is outside the test directory")
		return
	create_timer(90.0).timeout.connect(func(): finish("test timed out"))

	var config := worktree.path_join("config/desktop/terrarium.toml")
	var contents := FileAccess.get_file_as_string(config)
	var day_length := RegEx.create_from_string("(?m)^length_min[ \t]*=[^\n]*")
	var config_path := scratch.path_join("world.toml")
	var local_config := FileAccess.open(config_path, FileAccess.WRITE)
	if day_length.search(contents) == null or local_config == null:
		await finish("could not prepare the short-day fixture")
		return
	# A short day lets the charts gain history after only a few seconds of simulation.
	local_config.store_string(day_length.sub(contents, "length_min = 1.0"))
	local_config.close()

	main = Main.instantiate()
	main.saves_root = scratch.path_join("saves")
	main.settings_path = scratch.path_join("shell.cfg")
	root.add_child(main)
	session = main.session
	# The test owns the session commands and save notices for this fixture.
	main.set_process(false)
	var error: String = session.generate_candidates({"config": config_path, "seed": "5"}, 1)
	if error != "":
		await finish("candidate request: " + error)
		return
	await create_timer(8.0).timeout
	var candidates: Array = session.candidates()
	if candidates.is_empty() or candidates[0].get("state") != "ready":
		await finish("candidate did not become ready: %s" % [candidates.map(func(c): return c.get("state"))])
		return
	error = session.promote(0)
	if error != "":
		await finish("promote: " + error)
		return
	await create_timer(16.0).timeout
	if not main.has_world() or session.query("populations", null) is not Dictionary:
		await finish("world did not publish: %s" % [session.founding()])
		return

	await test_populations_in_a_running_world_and_after_load()
	await test_hud_opens_and_follows_the_requested_colonist()
	await finish()


func check(ok: bool, detail: String) -> void:
	if not ok:
		failures += 1
		print("  FAIL " + detail)


func verdict(before: int, test_name: String) -> void:
	var ok := before == failures
	passed += int(ok)
	failed += int(not ok)
	print(("%s " % ("PASS" if ok else "FAIL")) + test_name)


func test_populations_in_a_running_world_and_after_load() -> void:
	var before := failures
	main.set_player_paused(true)
	await create_timer(0.5).timeout
	main.open_tabbed("populations")
	var pop = main.tabbed.populations
	pop._span_buttons[1].pressed.emit()
	var census: Dictionary = session.query("populations", null)
	var expected := {"latticevine": int(census["vines"]["vines"])}
	var chart_species := ""
	for animal in census["animals"]:
		if animal["species"] != "colonist":
			expected[animal["species"]] = int(animal["alive"])
			if animal["alive"] > 0 and chart_species.is_empty():
				chart_species = animal["species"]
	for plant in census["plants"]:
		expected[plant["species"]] = int(plant["stands"])
	check(not chart_species.is_empty() and not census["plants"].is_empty(), "fixture has a living animal and plant species")
	for id in expected:
		var row: BaseButton = pop.row(id)
		check(row != null, "the world species %s (count %d) is missing a row" % [id, expected[id]])
		if row != null:
			var shown: String = row.get_node("Content/Count").text
			check(shown.is_valid_int() and int(shown) == expected[id],
				"%s live count is %s, census says %d" % [id, shown, expected[id]])
	check(pop.row("colonist") == null, "the population page excludes colonists")

	var picked: BaseButton = pop.row(chart_species)
	if picked != null:
		picked.pressed.emit()
	var chart_before: int = filled_bars(pop._bars) if picked != null else 0
	var start: Dictionary = session.query("counts", null)
	var start_tick: int = session.status()["tick"]
	session.step(100)
	await create_timer(5.0).timeout
	var advanced: Dictionary = session.query("counts", null)
	var new_tick: int = session.status()["tick"]
	check(new_tick > start_tick and advanced["samples"].size() > start["samples"].size(),
		"stepping advanced the world and added samples (%d to %d at ticks %d to %d)"
		% [start["samples"].size(), advanced["samples"].size(), start_tick, new_tick])
	if picked != null:
		var mini: NeonBarChart = picked.get_node("Content/Spark")
		check(filled_bars(pop._bars) > chart_before and filled_bars(mini) > 1,
			"the running world fills more detail and row bars (detail %d to %d, row now %d)"
			% [chart_before, filled_bars(pop._bars), filled_bars(mini)])

	# Load a save at the current tick. A backwards clock alone cannot hide retained history.
	var save := scratch.path_join("checkpoint")
	session.save(save)
	await create_timer(3.0).timeout
	if FileAccess.file_exists(save.path_join("meta.json")):
		var generation: int = session.status()["generation"]
		session.load(save)
		await create_timer(5.0).timeout
		var reloaded: Dictionary = session.query("counts", null)
		check(session.status()["generation"] > generation, "the checkpoint was installed")
		var samples: Array = reloaded["samples"]
		check(not samples.is_empty() and samples.all(func(s): return int(s["tick"]) >= new_tick),
			"loaded history has no sample older than the save tick %d (first %s)"
			% [new_tick, str(samples[0]["tick"]) if not samples.is_empty() else "none"])
	else:
		check(false, "checkpoint save did not complete")
	main.tabbed.close()
	verdict(before, "real census counts, chart growth, and no count history surviving a load")


func filled_bars(chart: NeonBarChart) -> int:
	var total := 0
	for value in chart.values:
		total += int(value > chart.baseline + 0.0001)
	return total


func test_hud_opens_and_follows_the_requested_colonist() -> void:
	var before := failures
	# Animals arrive by capacity (09076d528), so none may be founded yet: the fixture introduces
	# its own frondgrazer through the console's `g X Z` and lands the colonists where it stands.
	var landing: Dictionary = await introduce_grazer()
	if landing.is_empty():
		check(false, "fixture has a grazer to identify a landable surface")
		verdict(before, "HUD opens on the requested colonist and Follow tracks that colonist")
		return
	var at := [landing["x_m"], landing["y_m"], landing["z_m"]]
	var spawned: Dictionary = session.edit({"colony": {"op": "spawn", "at": at, "n": 2}})
	var colony: Dictionary = session.query("colony", null)
	var roster: Array = colony.get("colonists", [])
	check(spawned["ok"] and roster.size() >= 2, "two colonists landed: %s" % [spawned])
	if roster.size() >= 2:
		var requested: int = roster[-1]["id"]
		main.colony_forced = true
		main._sync_colony_mode()
		main.colony.colonists_page_requested.emit(requested)
		var col = main.tabbed.colonists
		await create_timer(1.0).timeout
		check(main.tabbed.visible and main.tabbed.tab == "colonists" and col.visible
			and col.selected == requested and not col._follow.disabled
			and str(requested) in col._name.title, "HUD opens Colonists on the requested worker")
		col._follow.pressed.emit()
		check(not main.tabbed.visible and main.world_view.following == requested,
			"Follow closes the page and tracks %d (actual %d)" % [requested, main.world_view.following])

		main.colony.colonists_page_requested.emit(-1)
		check(main.tabbed.visible and main.tabbed.tab == "colonists" and col.selected == -1
			and col._follow.disabled and "no colonist picked" in col._doing.text.to_lower(),
			"HUD can open Colonists with no worker selected")
	verdict(before, "HUD opens on the requested colonist and Follow tracks that colonist")


## A frondgrazer the fixture introduced with the console's `g X Z` (the first of a few columns
## across the terrarium that takes one), as its `animals` row; {} when none took.
func introduce_grazer() -> Dictionary:
	var known := {}
	for body in session.query("animals", null):
		known[int(body["id"])] = true
	for column in [[128, 24], [64, 24], [192, 24], [32, 12], [224, 36]]:
		session.command("g %d %d" % column)
		for i in 30:
			await create_timer(0.1).timeout
			for body in session.query("animals", null):
				if body["species"] == "frondgrazer" and not known.has(int(body["id"])):
					return body
	return {}


func finish(setup_error := "") -> void:
	if main != null:
		main.queue_free()
	if session != null:
		session.close()
		session = null
	await process_frame
	Saves.remove_tree(scratch)
	if setup_error != "":
		print("SETUP FAILED: " + setup_error)
	print("LIVE MENU TAB CONTRACTS %d passed, %d failed" % [passed, failed])
	quit(int(failures > 0 or setup_error != ""))
