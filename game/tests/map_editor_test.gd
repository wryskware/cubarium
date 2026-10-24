extends SceneTree
## UI contract tests, with no terrain generation or GPU renderer. Run headless via labd.
## Without the Rust extension (CubariumSession missing) the shell cannot load, so the editor
## runs on its own and the shell's checks print SKIP; every editor check still runs.

const Fake := preload("res://tests/map_session_fake.gd")
const Kit := preload("res://ui/colony/colony_kit.gd")

class ViewDouble extends RefCounted:
	var frame_generation := 0
	var lighting_ready := true
	var free_camera := false
	var captures := 0
	var resets := 0
	var tool = null
	var pick := {}
	var focus = null
	func free_pick() -> Dictionary:
		return pick.duplicate()
	func set_focus(p: Vector3) -> void:
		focus = p
	func set_free_camera(on: bool) -> void:
		free_camera = on
	func reset_framing() -> void:
		resets += 1
	func capture(size: Vector2i) -> Image:
		captures += 1
		var image := Image.create_empty(size.x, size.y, false, Image.FORMAT_RGBA8)
		image.fill(Color(0.2, 0.4, 0.6))
		return image

class MissingMethods extends RefCounted:
	func query(_name: String, _args) -> Dictionary:
		return Fake.new().query("presets", null)

## A binding with checkpoint 1a's map API only: the checkpoint 2 screen must not use it.
class OnlyCheckpoint1a extends RefCounted:
	func query(_name: String, _args) -> Dictionary:
		return Fake.new().query("presets", null)
	func map_blank(_s): return 1
	func map_generate(_s): return 1
	func map_save(_d, _n, _t): return 1
	func map_load(_d): return 1
	func map_state(): return {}
	func map_info(_d): return {}
	func map_list(_r): return []
	func take_reply(_t): return {}

class DialogDouble extends RefCounted:
	var asked: Array = []
	var on_ok := Callable()
	func ask(message: String, ok_text: String, p_on_ok: Callable, _field := false, _text := "") -> void:
		asked.append([message, ok_text])
		on_ok = p_on_ok
	func confirm() -> void:
		var call := on_ok
		on_ok = Callable()
		call.call("")

class ShellDouble extends Node:
	var dialog := DialogDouble.new()

var failures := 0
var main
var editor
var backend
var view := ViewDouble.new()
var has_main := false


func _initialize() -> void:
	run.call_deferred()


func check(ok: bool, what: String) -> void:
	print(("PASS " if ok else "FAIL ") + what)
	if not ok:
		failures += 1


func skip(what: String) -> void:
	print("SKIP (no extension: the shell cannot load) " + what)


func run() -> void:
	root.size = Vector2i(1920, 1080)
	has_main = ClassDB.class_exists("CubariumSession")
	backend = Fake.new()
	if has_main:
		main = load("res://main.tscn").instantiate()
		main.settings_path = "/tmp/map-ui-1-test-shell.cfg"
		main.saves_root = "/tmp/map-ui-1-test-world-saves"
		main.quit_hook = func(): pass
		root.add_child(main)
		# Disable before the first process frame: this test never starts the Rust renderer.
		main.world_view.set_process(false)
		editor = main.map_editor
	else:
		editor = load("res://ui/map_editor.tscn").instantiate()
		root.add_child(editor)
		editor.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	editor.maps_root = "/tmp/map-ui-1-test-maps"
	editor.setup(backend, view)
	check(not editor.using_fake and editor.session == backend, "a complete map API is used directly")
	if has_main:
		check(main.menu.buttons.has("map") and main.menu.buttons["map"].visible,
			"title hub offers Map editor")
		main.menu.buttons["map"].pressed.emit()
		check(editor.visible and main.editor_mode and not main.menu.visible and view.free_camera,
			"hub item opens editor with the free camera")
		check(not main.has_world() and not main.colony_mode(), "editor is separate from living-world controls")
		await process_frame
		for viewport in [Vector2i(1920, 1080), Vector2i(1000, 760)]:
			root.size = viewport
			await process_frame
			check(main.world_view.get_global_rect() == Rect2(Vector2.ZERO, Vector2(viewport)),
				"editor world view fills viewport %s" % viewport)
		root.size = Vector2i(1920, 1080)
		await process_frame
	else:
		skip("title hub offers Map editor; hub opens it; separate from living world; view fills viewport")
		editor.open()
		check(editor.visible and view.free_camera, "the editor opens with the free camera")
	# The editor's _process must not pour or tick on its own during the test's frames.
	editor.set_process(false)
	# Choose a catalog entry explicitly; no test depends on the UI's current default.
	editor.size_choice.index = 0
	var size_id: String = editor.sizes[0]["id"]
	editor.ground.text = "3.25"
	editor.blank_button.pressed.emit()
	check(last("blank")["args"] == [{"size": size_id, "kind": "flat", "ground_m": 3.25}],
		"Blank sends catalog size, flat kind and optional ground height")
	check(editor.progress.visible and editor.blank_button.disabled and editor.generate_button.disabled,
		"Blank shows map_state progress and holds competing operations")
	var sent: int = backend.calls.size()
	editor.generate()
	check(backend.calls.size() == sent, "a pending ticket prevents duplicate operations")
	backend.advance(0.125)
	editor.refresh()
	check(editor.progress.value > 0.0 and editor.progress.value < 1.0, "progress follows map_state")
	settle()
	check(not editor.progress.visible and view.resets == 1 and editor.save_button.disabled,
		"ready resets framing and Save waits for the replacement frame")
	view.frame_generation += 1
	editor.refresh()
	check(not editor.save_button.disabled, "Save becomes available on the new map frame")
	editor.ground.text = ""
	editor.blank()
	check(not last("blank")["args"][0].has("ground_m"), "empty ground height leaves the session default optional")
	settle()
	view.frame_generation += 1
	editor.refresh()
	editor.seed.text = "41"
	editor.preset_choice.index = 0
	editor.generate_button.pressed.emit()
	check(last("generate")["args"] == [{"size": size_id, "preset": editor.terrains[0]["name"], "seed": 41}],
		"Generate sends catalog size, terrain preset id and integer seed")
	check(editor.progress.visible and editor.status_label.text.contains("generate"), "Generate shows working progress")
	settle()
	view.frame_generation += 1
	editor.refresh()
	sent = backend.calls.size()
	editor.seed.text = "-1"
	editor.generate()
	check(backend.calls.size() == sent and editor.status_label.text.contains("Seed must"), "invalid seed is refused before sending")
	editor.show_tab("Map")
	editor.map_name.text = "UI test map"
	editor.save_button.pressed.emit()
	var save := last("save")
	var image := Image.new()
	var decoded := image.load_png_from_buffer(save["args"][2])
	check(save["args"][0] == editor.maps_root.path_join("UI test map") and save["args"][1] == "UI test map",
		"Save sends an absolute map directory and the name")
	check(view.captures == 1 and decoded == OK and image.get_size() == editor.THUMB,
		"Save passes a PNG captured from the map view")
	check(editor.progress.visible and editor.save_button.disabled, "Save also shows progress")
	settle()
	check(not backend.map_state()["dirty"] and editor.status_label.text == "Saved.", "save result is reported")
	editor.list_maps()
	check(last("list")["args"] == [editor.maps_root] and editor.load_rows.get_child_count() == 1,
		"Load lists user maps through map_list")
	backend.saved[editor.maps_root.path_join("Broken")] = {"name": "Broken", "error": "Unsupported map format"}
	editor.list_maps()
	check(editor.load_rows.get_child(1).disabled and editor.load_rows.get_child(1).tooltip_text.contains("Unsupported"),
		"unreadable maps are listed with the refusal and cannot be loaded")
	editor.load_rows.get_child(0).pressed.emit()
	check(last("load")["args"] == [editor.maps_root.path_join("UI test map")] and editor.progress.visible,
		"selecting a listed map calls map_load and shows progress")
	settle()
	view.frame_generation += 1
	editor.refresh()
	check(editor.map_name.text == "UI test map", "Load restores the returned map name")
	editor.map_name.text = "../invalid"
	var capture_count: int = view.captures
	editor.save_map()
	check(view.captures == capture_count and editor.status_label.text.contains("name"), "invalid map names never capture or save")
	for title in ["Water", "Life", "Checks"]:
		editor.tabs[title].pressed.emit()
		var coming: Array = editor.pages[title].find_children("*", "Label", true, false).filter(
			func(l): return l.text.to_lower().contains("coming"))
		check(editor.pages[title].visible and coming.is_empty(), title + " tab is built, no longer marked coming")
	editor.show_tab("Map")
	editor.panel_toggle.pressed.emit()
	check(not editor.panel.visible and editor.visible and Kit.button_text(editor.panel_toggle).text.contains("Show"),
		"right end button hides the panel and keeps the bottom bar")
	editor.panel_toggle.pressed.emit()
	check(editor.panel.visible and editor.tab == "Map", "panel returns on the same tab")
	# Notices badge: never without notices; a refusal while hidden shows it with a count;
	# opening the panel shows the notices and clears it.
	editor.panel_toggle.pressed.emit()
	check(not editor.notice_badge.visible and editor.notices.is_empty(), "no badge without notices")
	backend.fail_next = "map_load: unsupported format"
	editor._begin("map_load", [editor.maps_root.path_join("Missing")], "load")
	settle()
	check(editor.notice_badge.is_visible_in_tree() and editor.notice_count.text.contains("1"),
		"a refusal while the panel is hidden shows the badge with a count of 1")
	backend.fail_next = "map_preset: unknown terrain preset"
	editor.seed.text = "5"
	editor.generate()
	settle()
	check(editor.notice_badge.visible and editor.notice_count.text.contains("2") and not editor.notice_count.text.contains("1"),
		"a second refusal counts 2")
	editor.panel_toggle.pressed.emit()
	check(editor.panel.visible and not editor.notice_badge.visible and editor.unseen_notices() == 0,
		"opening the panel clears the badge")
	check(editor.status_label.text.contains("unsupported format") and editor.status_label.text.contains("unknown terrain"),
		"opening the panel shows the notices it held")
	editor.panel_toggle.pressed.emit()
	check(not editor.notice_badge.visible, "seen notices do not bring the badge back")
	editor.panel_toggle.pressed.emit()
	editor.add_notice("Check: a sample check error", "check")
	check(not editor.notice_badge.visible and editor.notices.size() == 3,
		"a notice while the panel is open is shown, not badged; checks append to the same list")
	backend.fail_next = "Unsupported map capability"
	editor.blank()
	settle()
	check(editor.status_label.text == "Unsupported map capability" and not editor.blank_button.disabled,
		"session refusals are shown and release the form")
	backend.lose_next = "replaced"
	editor.blank()
	settle()
	check(editor.status_label.text.contains("replaced") and editor.ticket == -1, "lost tickets are reported without blocking")
	await checkpoint_2()
	if has_main:
		editor.pages["Map"].get_child(-1).pressed.emit()
		check(not main.editor_mode and not editor.visible and main.menu.visible and main.menu.startup,
			"Back to title closes the editor without offering a living-world save")
	else:
		skip("Back to title closes the editor")
	# Exercise the missing-method selector separately from the complete contract double.
	editor.setup(OnlyCheckpoint1a.new(), view)
	check(editor.using_fake and editor.session.get_script() == Fake,
		"a binding with only checkpoint 1a's map API selects the development fake")
	editor.setup(MissingMethods.new(), main.world_view if has_main else view)
	check(editor.using_fake and editor.session.get_script() == Fake, "missing real methods select the development fake")
	if has_main:
		main.menu.buttons["map"].pressed.emit()
		editor.blank()
		main.escape()
		check(editor.session.map_state()["state"] == "none" and main.menu.visible,
			"leaving during an operation closes the fake and returns to title")
	else:
		editor.open()
		editor.blank()
		editor.leave()
		check(editor.session.map_state()["state"] == "none" and not editor.visible,
			"leaving during an operation closes the fake")
	print("MAP EDITOR %s (%d failures)" % ["OK" if failures == 0 else "FAILED", failures])
	(main if has_main else editor).queue_free()
	await process_frame
	quit(0 if failures == 0 else 1)


## Checkpoint 2 (map-editor-2 contract §3): the Water, Life and Checks tabs, the bar's
## water tools, the books, Populate and checks with progress and Cancel, out-of-date rows,
## fly-to and the badge. Expectations come from the contract and the fake's stated numbers.
func checkpoint_2() -> void:
	var shell_double := ShellDouble.new()
	root.add_child(shell_double)
	var shell_before = editor.shell
	editor.shell = shell_double
	if not editor.panel.visible:
		editor.toggle_panel()
	editor.size_choice.index = 0
	editor.ground.text = ""
	editor.blank()
	settle()
	view.frame_generation += 1
	editor.show_tab("Water")
	editor.refresh()
	var chips := {}
	for chip in editor.tool_row.get_children():
		chips[chip.get_meta("tool", "")] = chip
	check(chips.has("Hose") and chips.has("Drain") and chips.has("Spring") and chips.size() == 3,
		"the Water stage's tool row holds Hose, Drain and Spring")
	check(chips.values().all(func(c): return c.disabled), "water tools are disabled while the map is dry")
	check(not editor.add_water_button.disabled and editor.rebuild_button.disabled and editor.run_button.disabled,
		"a dry map offers Add water, not Rebuild or Run")
	check(editor.water_stage_label.text.contains("dry") and editor.books_label.text == "No water yet.",
		"the Water tab names the dry stage")
	editor.edit({"op": "water_run", "running": true})
	editor.refresh()
	check(editor.status_label.text.contains("map_dry"), "water_run before Add water shows the map_dry refusal")
	# Add water, cancelled, then completed.
	editor.add_water_button.pressed.emit()
	check(last("add_water")["args"] == [{}] and editor.progress.visible and editor.cancel_button.visible,
		"Add water sends {} and shows progress with Cancel")
	backend.advance(0.2)
	editor.refresh()
	check(editor.status_label.text == "Charging the stores" or editor.status_label.text == "Settling the water",
		"Add water's progress shows the session's label")
	check(chips["Hose"].disabled and editor.rebuild_button.disabled, "tools stay disabled while water is prepared")
	editor.cancel_button.pressed.emit()
	editor.refresh()
	check(last("cancel") != {} and editor.status_label.text.contains("map_cancelled") and not editor.progress.visible,
		"Cancel stops the operation and shows map_cancelled")
	check(editor.water_stage_label.text.contains("dry"), "a cancelled Add water leaves the map dry")
	editor.add_water()
	settle()
	check(editor.status_label.text == "Water added." and editor.water_stage_label.text.contains("live"),
		"Add water completes to stage live")
	check(editor.books_label.text.contains("Total 100.000 m³") and editor.books_label.text.contains("authored net +0.000 m³")
		and editor.books_label.text.contains("Residual +0.000 m³") and editor.books_label.text.contains("displaced out 0.000 m³"),
		"the books show total, authored net, residual and displaced_out")
	check(chips.values().all(func(c): return not c.disabled) and editor.add_water_button.disabled
		and not editor.rebuild_button.disabled, "live water enables the tools and Rebuild, not Add water")
	check(editor.rebuild_button.theme_type_variation == &"SecondaryButton" and not editor.rebuild_note.visible,
		"Rebuild is not prominent while the water is live")
	editor.show_tab("Terrain")
	check(not editor.tool_row.get_children().any(func(c): return c.get_meta("tool", "") == "Hose"),
		"the Terrain stage shows its own tools")
	editor.show_tab("Water")
	chips = {}
	for chip in editor.tool_row.get_children():
		chips[chip.get_meta("tool", "")] = chip
	editor.refresh()
	var slider: Control = editor.bar.find_children("*", "Control", true, false).filter(
		func(c): return c.get_script() == Kit.DotSlider)[0]
	check(slider.disabled, "the brush-size slider stays disabled")
	# Run and speed.
	editor.speed_choice.index = editor.SPEEDS.find(2.0)
	editor.run_button.pressed.emit()
	check(last("edit")["args"][0] == {"op": "water_run", "running": true, "speed": 2.0}, "Run sends water_run with the speed")
	editor.refresh()
	check(Kit.button_text(editor.run_button).text.contains("Pause") and editor.water_stage_label.text.contains("running 2×"),
		"running water offers Pause")
	editor.speed_choice.choose(editor.SPEEDS.find(4.0))
	check(last("edit")["args"][0] == {"op": "water_run", "running": true, "speed": 4.0}, "changing speed while running resends it")
	editor.run_button.pressed.emit()
	check(last("edit")["args"][0]["running"] == false, "Pause sends water_run running false")
	editor.refresh()
	# Hose: armed from the chip, poured at the void cell over the picked face.
	view.pick = {"cell": Vector3i(10, 5, 20), "face": 1, "sky": false}
	chips["Hose"].button_pressed = true
	check(editor.armed_tool == "Hose" and view.tool == editor, "pressing the Hose chip arms it and takes the view's tool slot")
	check(editor.tool_input(mouse(true)) and editor.pouring, "the armed hose takes the left button")
	var sent: int = backend.calls.size()
	editor.pour(2.0)
	var hose: Dictionary = last("edit")["args"][0]
	check(backend.calls.size() == sent + 1 and hose["op"] == "hose" and hose["at"] == [10, 6, 20]
		and is_equal_approx(hose["volume_m3"], 0.5 * 2.0) and hose["stroke"] == editor.stroke,
		"each poll sends hose_m3_s × seconds at the picked cell plus its face normal")
	editor.refresh()
	check(editor.books_label.text.contains("Total 101.000 m³") and editor.books_label.text.contains("authored net +1.000 m³"),
		"the books follow the hose")
	check(editor.books_label.text.contains("Last hose") and editor.books_label.text.contains("closed"),
		"the books show the last action's closure")
	view.pick = {"cell": Vector3i(3, 2, 1), "face": 4, "sky": false}
	editor.hose_choice.choose(editor.HOSE_SCALES.find(2.0))
	editor.pour(1.0)
	hose = last("edit")["args"][0]
	check(hose["at"] == [4, 2, 1] and is_equal_approx(hose["volume_m3"], 1.0), "a hose multiple scales the rate; side faces offset sideways")
	view.pick = {"sky": true, "at": Vector2i(1, 1)}
	sent = backend.calls.size()
	editor.pour(1.0)
	check(backend.calls.size() == sent, "nothing is poured at the sky")
	view.pick = {"cell": Vector3i(10, 5, 20), "face": 1, "sky": false}
	editor.tool_input(mouse(false))
	sent = backend.calls.size()
	editor.pour(1.0)
	check(not editor.pouring and backend.calls.size() == sent, "releasing the button stops the hose")
	editor.hose_choice.choose(editor.HOSE_SCALES.find(1.0))
	# MAP-2-FIX: one send in flight; the next poll waits for its reply, the volume accruing.
	editor.refresh()
	editor.tool_input(mouse(true))
	sent = backend.calls.size()
	editor.pour(1.0)
	editor.pour(1.0)
	check(backend.calls.size() == sent + 1 and editor.pour_in_flight(), "a hose send waits for its reply before the next")
	editor.refresh()
	editor.pour(1.0)
	check(backend.calls.size() == sent + 2 and is_equal_approx(last("edit")["args"][0]["volume_m3"], 0.5 * 2.0),
		"the next send carries the volume accrued while it waited")
	editor.tool_input(mouse(false))
	editor.refresh()
	# Drain.
	chips["Drain"].button_pressed = true
	check(editor.armed_tool == "Drain" and not chips["Hose"].button_pressed, "arming Drain releases Hose")
	editor.tool_input(mouse(true))
	editor.pour(1.0)
	var drain: Dictionary = last("edit")["args"][0]
	editor.tool_input(mouse(false))
	editor.refresh()
	check(drain["op"] == "drain" and drain["at"] == [10, 6, 20] and is_equal_approx(drain["volume_m3"], 0.5),
		"the drain sends its volume at the picked void cell")
	# 100 + 1 + 1 (the hose) + 0.5 + 1 (the hose in flight, MAP-2-FIX) − 0.5 (the drain).
	check(editor.books_label.text.contains("Total 103.000 m³") and editor.books_label.text.contains("Last drain"),
		"the books follow the drain")
	# Spring.
	chips["Spring"].button_pressed = true
	editor.spring_rate.text = "0.02"
	editor.tool_input(mouse(true))
	editor.tool_input(mouse(false))
	var spring: Dictionary = last("edit")["args"][0]
	check(spring == {"op": "spring", "at": [10, 6, 20], "rate_m3_s": 0.02, "supply": "aquifer"},
		"the Spring tool places at the pick with the rate and supply fields")
	editor.refresh()
	check(editor.spring_label.text.contains("0.02 m³/s") and editor.spring_label.text.contains("aquifer")
		and editor.spring_label.text.contains("Supply left 50.000 m³") and editor.spring_label.text.contains("stream 0.02"),
		"the spring readout shows rate, supply, supply left, seep and stream")
	editor.edit({"op": "water_run", "running": true})
	editor.refresh()
	backend.advance(1000.0)
	editor.refresh()
	check(editor.spring_label.text.contains("Supply left 30.000 m³"), "running water draws the spring's supply down")
	backend.advance(2000.0)
	editor.refresh()
	check(editor.spring_label.text.contains("EMPTY") and editor.spring_label.text.contains("stream 0 m³/s"),
		"an exhausted spring reads empty with no stream")
	editor.supply_choice.index = editor.SUPPLIES.find("core")
	editor.spring_set_button.pressed.emit()
	editor.refresh()
	check(last("edit")["args"][0]["supply"] == "core" and editor.status_label.text.contains("map_supply"),
		"a refused supply is shown by name")
	editor.supply_choice.index = 0
	editor.disarm()
	check(view.tool == null and not chips["Spring"].button_pressed, "disarming frees the view's tool slot")
	editor.outlet_box.button_pressed = false
	check(last("edit")["args"][0] == {"op": "outlet", "open": false}, "the outlet box sends outlet open false")
	editor.refresh()
	sent = backend.calls.size()
	editor.set_outlet(false)
	check(backend.calls.size() == sent, "an outlet already closed sends nothing (MAP-2-FIX)")
	# Inputs that need a Rebuild.
	editor.table_field.text = "3.5"
	editor.table_button.pressed.emit()
	editor.refresh()
	check(last("edit")["args"][0] == {"op": "water_table", "head_m": 3.5} and editor.water_stage_label.text.contains("stale"),
		"setting the water table makes the water stale")
	check(editor.rebuild_button.theme_type_variation == &"MainButton" and editor.rebuild_note.visible
		and editor.status_label.text.contains("Rebuild"), "Rebuild is prominent while stale")
	editor.lake_field.text = ""
	editor.lake_button.pressed.emit()
	check(last("edit")["args"][0] == {"op": "lake_level", "y": null}, "an empty lake level sends null")
	editor.lake_at.text = "8, 4, 9"
	editor.lake_level.text = "-1"
	editor.lake_add_button.pressed.emit()
	editor.refresh()
	check(editor.status_label.text.contains("map_raised_lake: level"), "a refused raised lake is shown by name")
	editor.lake_level.text = "6"
	editor.lake_feed.text = "0.1"
	editor.lake_sealed.button_pressed = true
	editor.lake_add_button.pressed.emit()
	check(last("edit")["args"][0] == {"op": "raised_lake", "action": "add", "at": [8, 4, 9], "level_y": 6, "sealed": true,
		"feed_m3_per_s": 0.1}, "Add raised lake sends its cell, level, seal and feed")
	editor.refresh()
	var lake_row = editor.lake_rows.get_child(0)
	check(editor.lake_rows.get_child_count() == 1 and Kit.button_text(lake_row).text.contains("valid"),
		"the raised-lake list shows each lake's validity")
	lake_row.pressed.emit()
	check(last("edit")["args"][0] == {"op": "raised_lake", "action": "remove", "at": [8, 4, 9]}, "a lake row removes that lake")
	editor.rebuild_button.pressed.emit()
	check(last("rebuild_water") != {} and editor.progress.visible, "Rebuild runs with progress")
	settle()
	check(editor.water_stage_label.text.contains("live") and editor.books_label.text.contains("Total 103.000 m³")
		and editor.rebuild_button.theme_type_variation == &"SecondaryButton", "Rebuild keeps the authored net and goes live")
	# Life.
	editor.show_tab("Life")
	check(editor.life_label.text.contains("Plants 0") and editor.life_stage_label.text.contains("none")
		and not editor.populate_button.disabled, "the Life tab shows mode none and no entries")
	editor.mode_choice.choose(editor.MODES.find("automatic"))
	check(last("edit")["args"][0] == {"op": "life_mode", "mode": "automatic"}, "the mode control sends life_mode")
	editor.refresh()
	editor.populate_button.pressed.emit()
	check(last("populate")["args"] == [{}] and shell_double.dialog.asked.is_empty() and editor.cancel_button.visible,
		"Populate on a lifeless map sends no replace and asks nothing")
	editor.cancel_button.pressed.emit()
	editor.refresh()
	check(editor.status_label.text.contains("map_cancelled") and editor.life_label.text.contains("Plants 0"),
		"Populate cancels like any map operation")
	backend.fail_next = "map_refused: the founding refused this map"
	editor.populate()
	settle()
	check(editor.status_label.text.contains("map_refused") and editor.status_label.text.contains("Veilhound den"),
		"a refused Populate shows the error and its refused reasons")
	editor.populate()
	backend.advance(0.3)
	editor.refresh()
	check(editor.progress.visible and editor.progress.value > 0.0 and editor.progress.value < 1.0
		and editor.status_label.text != "", "Populate shows progress with the founding's label")
	settle()
	check(editor.life_label.text.contains("Plants 120") and editor.life_label.text.contains("animals 24")
		and editor.life_label.text.contains("Refused 0 · approximate 0") and editor.life_stage_label.text.contains("authored"),
		"Populate fills the entry counts and sets mode authored")
	sent = backend.calls.size()
	editor.populate_button.pressed.emit()
	check(shell_double.dialog.asked.size() == 1 and backend.calls.size() == sent,
		"Populate over existing life asks before replacing")
	shell_double.dialog.confirm()
	check(last("populate")["args"] == [{"replace": true}], "confirming sends replace true")
	settle()
	# Checks.
	editor.show_tab("Checks")
	editor.refresh()
	check(editor.check_rows.get_child_count() == 3 and not editor.checks_progress.visible,
		"no rows before a run: three empty group headers")
	editor.checks_run_button.pressed.emit()
	check(last("checks_run") != {}, "Run checks calls map_checks_run")
	backend.advance(0.2)
	editor.refresh()
	check(editor.checks_progress.visible and editor.checks_progress.value > 0.0 and editor.checks_progress.value < 1.0
		and not editor.checks_cancel_button.disabled, "a running check shows progress and Cancel")
	editor.checks_cancel_button.pressed.emit()
	editor.refresh()
	check(last("checks_cancel") != {} and editor.checks_label.text.contains("cancelled") and not editor.checks_progress.visible,
		"Cancel checks stops the run")
	editor.run_checks()
	backend.finish_checks()
	editor.refresh()
	var rows: Array = editor.check_rows.get_children().filter(func(c): return c is BaseButton)
	var headers: Array = editor.check_rows.get_children().filter(func(c): return c is Label).map(func(l): return l.text)
	check(rows.size() == 3 and headers == ["Errors · 1", "Expectations · 1", "Removed by edits · 1"],
		"rows are grouped as errors, expectations and removed by edits")
	var fresh := func(r): return r.get_meta("current") and not Kit.button_text(r).text.contains("Out of date") and Kit.button_text(r).text.contains("as of tick")
	check(rows.all(fresh), "fresh rows are current and say as of tick N")
	rows[0].pressed.emit()
	check(view.focus == Vector3(40, 12, 30), "an error row with a place flies the camera there")
	check(editor.notice_badge.visible and editor.notice_count.text == "! 1", "the badge counts check errors")
	# A revision bump marks the rows out of date.
	editor.show_tab("Water")
	chips = {}
	for chip in editor.tool_row.get_children():
		chips[chip.get_meta("tool", "")] = chip
	chips["Hose"].button_pressed = true
	editor.tool_input(mouse(true))
	editor.pour(1.0)
	editor.tool_input(mouse(false))
	editor.disarm()
	editor.refresh()
	rows = editor.check_rows.get_children().filter(func(c): return c is BaseButton)
	check(rows.all(func(r): return not r.get_meta("current") and Kit.button_text(r).text.begins_with("Out of date")),
		"an edit that bumps a revision marks the rows out of date")
	editor.toggle_panel()
	backend.fail_next = "map_busy: sample refusal"
	editor.add_water()
	editor.rebuild_water()
	settle()
	check(editor.notice_badge.visible and editor.notice_count.text == "! 2",
		"the badge adds unseen notices to the check errors")
	editor.toggle_panel()
	check(editor.notice_count.text == "! 1", "opening the panel clears notices but check errors stay counted")
	editor.shell = shell_before
	shell_double.queue_free()
	await process_frame


func mouse(pressed: bool) -> InputEventMouseButton:
	var e := InputEventMouseButton.new()
	e.button_index = MOUSE_BUTTON_LEFT
	e.pressed = pressed
	e.position = Vector2(300, 300)
	return e


func settle() -> void:
	backend.complete()
	editor.refresh()


func last(method: String) -> Dictionary:
	for i in range(backend.calls.size() - 1, -1, -1):
		if backend.calls[i]["method"] == method:
			return backend.calls[i]
	return {}

