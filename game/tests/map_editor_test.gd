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


## EDITOR-PROMPTS: Blank, Generate, Load, Back and Esc ask first while the map is unsaved
## (map_editor_unsaved_prompt_test.gd tests the question); here they are meant to act.
func answer_unsaved() -> void:
	if has_main and main.dialog.is_open() and main.dialog._message.text.begins_with(editor.UNSAVED_FIRST_LINE):
		main.dialog._confirm()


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
			var bounds := Rect2(Vector2.ZERO, Vector2(viewport))
			var panel_rect: Rect2 = editor.panel.get_global_rect()
			var pieces_rect: Rect2 = editor.pieces.get_global_rect()
			var fold_rect: Rect2 = editor.get_node("%FoldFrame").get_global_rect()
			check(bounds.encloses(panel_rect) and bounds.encloses(pieces_rect) and bounds.encloses(fold_rect)
				and not pieces_rect.intersects(fold_rect) and not fold_rect.intersects(panel_rect),
				"floating frames fit and leave the fold control clear at %s" % viewport)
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
	answer_unsaved()
	check(not last("blank")["args"][0].has("ground_m"), "empty ground height leaves the session default optional")
	settle()
	view.frame_generation += 1
	editor.refresh()
	editor.seed.text = "41"
	editor.preset_choice.index = 0
	editor.generate_button.pressed.emit()
	answer_unsaved()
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
		"fold button hides the panel and keeps the floating controls")
	editor.panel_toggle.pressed.emit()
	check(editor.panel.visible and editor.tab == "Map", "panel returns on the same tab")
	# The folded box keeps its count, including zero. A refusal increments it;
	# opening the panel shows the notices and clears it.
	editor.panel_toggle.pressed.emit()
	check(editor.notice_count.is_visible_in_tree() and editor.notice_count.text == "0 warnings" and editor.notices.is_empty(), "the folded box keeps the zero warning count")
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
	check(editor.notice_count.text == "0 warnings", "seen notices do not count again")
	editor.panel_toggle.pressed.emit()
	editor.add_notice("Check: a sample check error", "check")
	check(not editor.notice_badge.visible and editor.notices.is_empty() and editor.unseen_notices() == 0,
		"a notice while the panel is open is shown, not badged, and not kept once seen")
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
	await checkpoint_3()
	if has_main:
		editor.pages["Map"].get_child(-1).pressed.emit()
		answer_unsaved()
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
		answer_unsaved()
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
	editor.blank(true)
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
	check(not editor.rebuild_note.is_visible_in_tree(), "no Rebuild note while the water is live")
	check(editor.get_node("%WorldWater").text == "100" and not editor.books_label.is_visible_in_tree(),
		"the Water panel shows the session total and keeps the ledger in the dev menu")
	for shortcut in [KEY_H, KEY_J, KEY_K]:
		press_key(shortcut)
		var picked: String = editor.TOOLS["Water"][[KEY_H, KEY_J, KEY_K].find(shortcut)]
		check(editor.armed_tool == picked and chips[picked].button_pressed and chips[picked].key == char(shortcut),
			"the visible water keycap arms " + picked)
	press_key(KEY_TAB)
	check(not editor.panel.visible and editor.armed_tool == "Spring", "Tab folds while keeping the armed tool")
	press_key(KEY_QUOTELEFT)
	check(editor.books_label.is_visible_in_tree() and editor.water_tick_label.is_visible_in_tree()
		and not editor.panel.visible, "Backquote opens the water ledger and diagnostics independently of the panel")
	press_key(KEY_QUOTELEFT)
	press_key(KEY_TAB)
	check(editor.panel.visible and editor.tab == "Water", "Tab restores the same page")
	editor.disarm()
	editor.show_tab("Terrain")
	check(not editor.tool_row.get_children().any(func(c): return c.get_meta("tool", "") == "Hose"),
		"the Terrain stage shows its own tools")
	editor.show_tab("Water")
	chips = {}
	for chip in editor.tool_row.get_children():
		chips[chip.get_meta("tool", "")] = chip
	editor.refresh()
	var slider: Control = editor.size_slider
	check(slider.disabled, "the brush-size slider is off on the Water stage (the hose keeps its rate row)")
	# Run and speed.
	editor.speed_choice.index = editor.SPEEDS.find(2.0)
	editor.run_button.pressed.emit()
	check(last("edit")["args"][0] == {"op": "water_run", "running": true, "speed": 2.0}, "Run sends water_run with the speed")
	editor.refresh()
	check(Kit.button_text(editor.run_button).text.contains("Pause") and editor.get_node("%WaterRun").text == "Running 2×",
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
	check(editor.rebuild_note.is_visible_in_tree() and editor.status_label.text.contains("Rebuild"), "the Rebuild note shows while stale")
	check(editor.rebuild_button.theme_type_variation == &"MainButton", "Rebuild keeps its primary button while stale")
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
		and editor.rebuild_button.theme_type_variation == &"MainButton", "Rebuild keeps the authored net and goes live")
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
	check(not editor.populate_button.visible and editor.replace_button.visible and editor.fill_button.visible,
		"with life here the Life tab offers Fill around and Replace instead of Populate")
	editor.replace_button.pressed.emit()
	check(shell_double.dialog.asked.size() == 1 and backend.calls.size() == sent,
		"Replace over existing life asks before replacing")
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
	check(editor.notice_badge.visible and editor.notice_count.text == "1 warning", "the badge counts check errors")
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
	# The rows are fetched only while the Checks page shows (review 2026-11-26, finding 5).
	editor.show_tab("Checks")
	editor.refresh()
	rows = editor.check_rows.get_children().filter(func(c): return c is BaseButton)
	check(rows.all(func(r): return not r.get_meta("current") and Kit.button_text(r).text.begins_with("Out of date")),
		"an edit that bumps a revision marks the rows out of date")
	editor.toggle_panel()
	backend.fail_next = "map_busy: sample refusal"
	editor.add_water()
	editor.rebuild_water()
	settle()
	check(editor.notice_badge.visible and editor.notice_count.text == "2 warnings",
		"the badge adds unseen notices to the check errors")
	editor.toggle_panel()
	check(editor.notice_count.text == "1 warning", "opening the panel clears notices but check errors stay counted")
	editor.shell = shell_before
	shell_double.queue_free()
	await process_frame


## Checkpoint 3 (map-editor-3 contract §6, "UI's own checks"): the terrain brushes against the
## fake, one step in flight with coalesced samples, stroke numbering, the dt_s cap, undo and
## redo with labels and keys, the chunked undo, the catalog's display names, hand placement,
## dens, the entry list, Fill around and Replace, the faded Rebuild prompt and the heatmap.
func checkpoint_3() -> void:
	var shell_double := ShellDouble.new()
	root.add_child(shell_double)
	var shell_before = editor.shell
	editor.shell = shell_double
	if not editor.panel.visible:
		editor.toggle_panel()
	editor.size_choice.index = 0
	editor.blank(true)
	check(not editor.stage_tools_enabled("Terrain"), "no tool acts while Blank works")
	settle()
	editor.show_tab("Terrain")
	editor.refresh()
	var chips := tool_chips()
	check(chips.keys() == ["Raise", "Lower", "Flatten", "Smooth", "Paint"],
		"the Terrain stage's tool row holds raise, lower, flatten, smooth and paint")
	check(chips.values().all(func(c): return not c.disabled), "terrain tools act on a dry map")
	check(not editor.stage_tools_enabled("Life") and not editor.stage_tools_enabled("Water"),
		"life and water tools wait for water on a dry map")
	check(not editor.size_slider.disabled, "the brush-size slider is live for the terrain brushes")
	check(editor.undo_button.disabled and editor.undo_note.text.contains("history cleared by Blank"),
		"a fresh blank has no history and says why")
	# One step in flight; samples coalesce while waiting; dt_s measured and capped.
	view.pick = {"cell": Vector3i(10, 5, 20), "face": 1, "sky": false}
	chips["Raise"].button_pressed = true
	check(editor.armed_tool == "Raise" and view.tool == editor, "pressing the Raise chip arms it")
	var stroke_before: int = editor.stroke
	editor.tool_input(mouse(true))
	editor.brush_tick(0.1)
	var steps := edits("sculpt")
	var step: Dictionary = steps[-1] if not steps.is_empty() else {}
	var limits: Dictionary = backend.map_state()["sculpt"]["limits"]
	check(steps.size() == 1 and step.get("kind") == "raise" and step.get("samples") == [[10, 5, 20]]
		and step.get("stroke") == stroke_before + 1 and step.get("radius") == editor.brush_radius()
		and is_equal_approx(float(step.get("dt_s", -1.0)), 0.1)
		and is_equal_approx(float(step.get("strength", 0.0)), float(limits["strength_cells_s"]) * editor.STRENGTH_SCALES[editor.strength_choice.index]),
		"the first poll sends one raise step: the press's cell, the stroke, radius, strength and dt_s since the press")
	view.pick = {"cell": Vector3i(11, 5, 20), "face": 1, "sky": false}
	editor.brush_tick(0.1)
	view.pick = {"cell": Vector3i(11, 6, 20), "face": 1, "sky": false}
	editor.brush_tick(0.1)
	view.pick = {"cell": Vector3i(12, 5, 21), "face": 1, "sky": false}
	editor.brush_tick(0.1)
	check(edits("sculpt").size() == 1 and editor.brush.in_flight(), "no second step while the first waits for its reply")
	backend.advance(0.0)
	editor.brush_tick(0.0)
	step = edits("sculpt")[-1]
	check(edits("sculpt").size() == 2 and step.get("samples") == [[11, 6, 20], [12, 5, 21]],
		"the next step carries the samples taken while waiting, each column once, the latest cell kept")
	check(float(step["dt_s"]) <= editor.brush.max_dt_s + 1e-6 and is_equal_approx(float(step["dt_s"]), minf(0.3, editor.brush.max_dt_s)),
		"dt_s is the time since the last send, capped at max_dt_s")
	backend.lag_steps = 2
	backend.advance(0.0)
	editor.brush_tick(5.0)
	check(edits("sculpt").size() == 3 and float(edits("sculpt")[-1]["dt_s"]) <= editor.brush.max_dt_s + 1e-6,
		"a stall never lands as a step longer than max_dt_s")
	backend.advance(0.0)
	editor.brush_tick(0.0)
	backend.advance(0.0)
	editor.brush_tick(0.0)
	check(edits("sculpt").size() == 3, "a held reply (lag_steps) holds the next step")
	backend.lag_steps = 0
	backend.advance(0.0)
	editor.brush_tick(0.0)
	check(edits("sculpt").size() == 4, "the lagged reply lands after its advances and the next step goes")
	var t_before: int = backend.map_state()["revisions"]["t"]
	backend.advance(0.0)
	editor.brush_tick(0.0)
	editor.tool_input(mouse(false))
	check(not edits("sculpt")[-1].get("end", false), "the release waits for the step in flight")
	drain()
	step = edits("sculpt")[-1]
	check(step.get("end", false) and step.get("stroke") == stroke_before + 1 and edits("sculpt").size() == 6,
		"the release's last step carries end: true")
	check(backend.map_state()["revisions"]["t"] > t_before and not editor.undo_button.disabled
		and editor.undo_note.text.contains("Undo raise") and editor.undo_button.tooltip_text.contains("raise"),
		"a closed stroke is one transaction: Undo is offered with its label")
	# stroke rises per press; a release with no new samples sends stroke_end.
	editor.tool_input(mouse(true))
	editor.brush_tick(0.05)
	check(edits("sculpt")[-1]["stroke"] == stroke_before + 2, "stroke rises per press")
	view.pick = {"sky": true, "at": Vector2i(1, 1)}
	backend.advance(0.0)
	editor.brush_tick(0.05)
	var sent: int = edits("sculpt").size()
	editor.tool_input(mouse(false))
	editor.brush_tick(0.0)
	check(edits("sculpt").size() == sent and last("edit")["args"][0] == {"op": "stroke_end", "stroke": stroke_before + 2},
		"a release with no new samples sends stroke_end")
	drain()
	# A refused step ends the stroke and is shown by name.
	view.pick = {"cell": Vector3i(30, 5, 30), "face": 1, "sky": false}
	editor.tool_input(mouse(true))
	editor.brush.radius = 999
	editor.brush_tick(0.05)
	backend.advance(0.0)
	editor.brush_tick(0.05)
	editor.refresh()
	sent = edits("sculpt").size()
	editor.brush_tick(0.05)
	check(editor.status_label.text.contains("map_brush_size") and not editor.brush.held and edits("sculpt").size() == sent,
		"a refused step (map_brush_size) is shown and the stroke stops sending")
	editor.tool_input(mouse(false))
	drain()
	# Paint: material and depth.
	chips["Paint"].button_pressed = true
	editor.material_choice.index = editor.MATERIALS.find("rock")
	editor.depth_choice.index = 2
	view.pick = {"cell": Vector3i(32, 5, 30), "face": 1, "sky": false}
	editor.tool_input(mouse(true))
	editor.brush_tick(0.05)
	var paint: Array = edits("paint")
	check(paint.size() == 1 and paint[0]["material"] == "rock" and paint[0]["depth"] == 3 and not paint[0].has("strength"),
		"Paint sends its material and depth")
	editor.tool_input(mouse(false))
	drain()
	editor.disarm()
	editor.refresh()
	check(editor.undo_note.text.contains("Undo paint rock"), "the undo label names the last stroke")
	# Undo and redo by key; labels follow.
	editor.history_key(key(true, false))
	check(last("edit")["args"][0] == {"op": "undo"}, "Ctrl+Z sends undo")
	editor.refresh()
	check(not editor.redo_button.disabled and editor.undo_note.text.contains("redo paint rock"), "after an undo, Redo is offered with its label")
	editor.history_key(key(true, true))
	check(last("edit")["args"][0] == {"op": "redo"}, "Ctrl+Shift+Z sends redo")
	editor.refresh()
	check(editor.redo_button.disabled and editor.status_label.text.contains("Redid paint rock"), "redo lands and Redo is spent")
	check(not editor.history_key(key(false, false)), "plain Z is not an undo key")
	# Chunked undo: progress without Cancel; cancel() does not stop it.
	backend.big_next = true
	chips["Raise"].button_pressed = true
	stroke_at(Vector3i(40, 5, 40))
	editor.disarm()
	editor.refresh()
	editor.undo_button.pressed.emit()
	backend.advance(0.2)
	editor.refresh()
	check(editor.progress.visible and editor.progress.value > 0.0 and editor.progress.value < 1.0 and not editor.cancel_button.visible
		and editor.undo_note.text.contains("Undoing") and editor.undo_button.disabled,
		"a chunked undo shows progress and no Cancel")
	check(not editor.stage_tools_enabled("Terrain"), "tools wait while a chunked undo works")
	editor.cancel_operation()
	backend.advance(0.2)
	editor.refresh()
	check(backend.map_state()["undo"]["working"] and editor.progress.visible, "cancel() does not stop a chunked undo")
	backend.advance(2.0)
	editor.refresh()
	check(not editor.progress.visible and editor.status_label.text.contains("Undid raise"), "the chunked undo's reply lands at its end")
	# Water, then life by hand.
	editor.add_water()
	settle()
	editor.show_tab("Life")
	editor.refresh()
	chips = tool_chips()
	check(chips.keys() == ["Place", "Move", "Remove", "Den", "Cover"] and chips.values().all(func(c): return not c.disabled),
		"the Life stage's tools act once the map has water")
	var code: String = backend.CATALOG["lineages"][0]["code"]
	var options: Array = Array(editor.picker_choice.options)
	check(options.any(func(o): return o.contains("Veilhound")) and options.any(func(o): return o.contains("Frondgrazer"))
		and options.any(func(o): return o.contains("Springturf")), "the picker lists the catalog's display names")
	editor.picker_choice.index = picker_index("Frondgrazer")
	chips["Place"].button_pressed = true
	var mode_before: String = backend.map_state()["life"]["mode"]
	for i in 3:
		view.pick = {"cell": Vector3i(50 + i, 7, 60), "face": 1, "sky": false}
		editor.tool_input(mouse(true))
		editor.tool_input(mouse(false))
		editor.refresh()
	var place: Dictionary = last("edit")["args"][0]
	check(place == {"op": "life_place", "kind": "animal", "code": "frondgrazer", "at": {"face": [52, 7, 60]}},
		"Place sends the picked species' code and kind at the picked face")
	check(mode_before == "none" and editor.life_stage_label.text.contains("authored") and editor.status_label.text.contains("Frondgrazer"),
		"the first hand placement switches the mode to authored and says so")
	editor.show_tab("Checks")
	editor.refresh()
	var rows := check_texts()
	check(rows.any(func(t): return t.contains("off its lineage's founding faces")), "a placement's expectation row appears as it lands")
	editor.show_tab("Life")
	backend.fail_next = "life_place"
	view.pick = {"cell": Vector3i(70, 7, 70), "face": 1, "sky": false}
	editor.tool_input(mouse(true))
	editor.refresh()
	check(editor.status_label.text.contains("map_place_refused") and backend.map_checks()["rows"].any(
		func(r): return r["check"] == "place" and r["group"] == "errors"), "a refused placement shows its reason and an error row")
	# Move: pick, then place; Remove by pick.
	chips["Move"].button_pressed = true
	view.pick = {"cell": Vector3i(50, 7, 60), "face": 1, "sky": false}
	editor.tool_input(mouse(true))
	var moved_id: int = editor.selected.get("id", -1)
	check(moved_id > 0 and editor.selected.get("display") == "Frondgrazer", "Move's first click picks the entry by map_life_pick")
	view.pick = {"cell": Vector3i(55, 8, 61), "face": 1, "sky": false}
	editor.tool_input(mouse(true))
	check(last("edit")["args"][0] == {"op": "life_move", "id": moved_id, "at": {"face": [55, 8, 61]}}, "Move's next click sends life_move")
	editor.refresh()
	check(editor.selected.is_empty() and editor.status_label.text.contains("Moved #%d" % moved_id), "the move lands and clears the pick")
	chips["Remove"].button_pressed = true
	view.pick = {"cell": Vector3i(51, 7, 60), "face": 1, "sky": false}
	editor.tool_input(mouse(true))
	var removed_id: int = last("edit")["args"][0].get("id", -1)
	editor.refresh()
	check(last("edit")["args"][0]["op"] == "life_remove" and removed_id > 0 and editor.status_label.text.contains("Removed #%d" % removed_id),
		"Remove sends life_remove for the picked entry")
	view.pick = {"cell": Vector3i(99, 7, 99), "face": 1, "sky": false}
	sent = backend.calls.size()
	editor.tool_input(mouse(true))
	check(backend.calls.filter(func(c): return c["method"] == "edit").size() == backend.calls.slice(0, sent).filter(
		func(c): return c["method"] == "edit").size() and editor._message.contains("Nothing placed"),
		"Remove on bare ground sends nothing")
	editor.edit({"op": "life_remove", "id": 9999})
	editor.refresh()
	check(editor.status_label.text.contains("map_life_id"), "an unknown ID is refused by name")
	# Den: designate (with an expectation row), pick it, move it.
	editor.picker_choice.index = picker_index("Springturf")
	chips["Den"].button_pressed = true
	backend.den_expect_next = true
	view.pick = {"cell": Vector3i(80, 9, 80), "face": 1, "sky": false}
	editor.tool_input(mouse(true))
	var den: Dictionary = last("edit")["args"][0]
	check(den == {"op": "life_den", "code": code, "face": [80, 9, 80]},
		"Den designates a den for the pack lineage at the picked face")
	editor.refresh()
	var den_id: int = backend.map_state()["life"]["dens"][0]["id"]
	check(backend.map_state()["life"]["dens"][0]["members"] == 4 and editor.status_label.text.contains("4 members"),
		"the den lands with its members")
	check(backend.map_checks()["rows"].any(func(r): return r["check"] == "den" and r["group"] == "expectations"),
		"a den's expectation row appears")
	editor.tool_input(mouse(true))
	check(editor.selected.get("id") == den_id, "a click on a den picks it")
	view.pick = {"cell": Vector3i(84, 9, 82), "face": 1, "sky": false}
	editor.tool_input(mouse(true))
	check(last("edit")["args"][0] == {"op": "life_den", "pack": den_id, "face": [84, 9, 82]}, "the next click moves the den")
	editor.refresh()
	# Cover brush.
	editor.picker_choice.index = picker_index("Springturf")
	chips["Cover"].button_pressed = true
	editor.cover_clear_box.button_pressed = false
	stroke_at(Vector3i(86, 9, 86))
	var cover: Array = edits("life_cover")
	check(cover.size() == 2 and cover[0]["code"] == "springturf" and cover[0]["clear"] == false
		and cover[0]["radius"] == editor.brush_radius() and cover[-1].get("end", false),
		"Cover paints with the picked plant through the brush")
	editor.disarm()
	editor.refresh()
	# The catalog's code identifier never reaches the screen.
	var shown := screen_texts()
	check(shown.any(func(t): return t.contains("Veilhound")) and not shown.any(func(t): return t.contains(code)),
		"display names only: the pack lineage's code is on no label, option or row")
	# Removed by a brush, listed, and back on undo.
	var before_count: int = editor.entry_count()
	editor.show_tab("Terrain")
	tool_chips()["Lower"].button_pressed = true
	var size_before: int = editor.size_slider.index
	editor.size_slider.index = 0
	stroke_at(Vector3i(55, 8, 61))
	editor.size_slider.index = size_before
	editor.disarm()
	editor.refresh()
	check(editor.entry_count() == before_count - 1 and editor.status_label.text.contains("removed 1")
		and backend.map_checks()["rows"].any(func(r): return r["id"].begins_with("removed_by_edit:txn")),
		"a stroke over a placed entry removes it, says so and adds a removed-by-edit row")
	editor.undo()
	editor.refresh()
	check(editor.entry_count() == before_count and not backend.map_checks()["rows"].any(func(r): return r["id"].begins_with("removed_by_edit:txn"))
		and backend.map_checks()["rows"].any(func(r): return r["check"] == "undo_water"),
		"undo brings the entry back, drops its removed row and adds the undo-water row")
	# Fill around, Replace and the entry list.
	editor.show_tab("Life")
	editor.refresh()
	check(not editor.populate_button.visible and editor.fill_button.visible and editor.replace_button.visible,
		"with entries the Life tab offers Fill around and Replace")
	sent = backend.calls.size()
	editor.fill_button.pressed.emit()
	check(last("populate")["args"] == [{"fill": true}] and shell_double.dialog.asked.is_empty(), "Fill around sends fill: true without asking")
	settle()
	check(editor.entry_count() == before_count + 187 and editor.status_label.text.begins_with("Filled around"),
		"Fill around keeps the hand entries and adds the table's")
	check(editor.undo_button.disabled and editor.undo_note.text.contains("history cleared by Populate"), "a Populate clears the history")
	var listed: Array = editor.entry_rows.get_children().filter(func(c): return c is BaseButton)
	check(listed.size() == editor.LIFE_PAGE and editor.entry_page_label.text == "1–%d of %d" % [editor.LIFE_PAGE, editor.entry_count()],
		"the entry list shows one page of map_life_entries")
	editor.entry_next.pressed.emit()
	listed = editor.entry_rows.get_children().filter(func(c): return c is BaseButton)
	check(last("life_entries")["args"][0]["offset"] == editor.LIFE_PAGE and listed[0].get_meta("entry_id") > 0,
		"Next pages the entry list")
	var first_id: int = listed[0].get_meta("entry_id")
	backend.refuse_entry(first_id, "no headroom for the body")
	editor.refresh()
	listed = editor.entry_rows.get_children().filter(func(c): return c is BaseButton)
	check(Kit.button_text(listed[0]).text.contains("REFUSED: no headroom for the body"), "a refused entry shows its reason")
	listed[0].pressed.emit()
	var face: Array = backend.map_life_entries({"offset": editor.LIFE_PAGE, "limit": 1})["entries"][0]["face"]
	check(view.focus == Vector3(face[0], face[1], face[2]) and editor.selected.get("id") == first_id,
		"a row flies the camera to its entry and picks it")
	editor.entry_kind_choice.choose(editor.LIFE_KINDS.map(func(k): return k[0]).find("den"))
	check(last("life_entries")["args"][0].get("kind") == "den" and editor.entry_total == 2, "the kind filter narrows the list")
	editor.entry_kind_choice.choose(0)
	editor.replace_button.pressed.emit()
	check(shell_double.dialog.asked.size() == 1, "Replace asks first")
	shell_double.dialog.confirm()
	check(last("populate")["args"] == [{"replace": true}], "confirming Replace sends replace: true")
	settle()
	# The faded Rebuild prompt.
	editor.edit({"op": "brush_water", "mode": "fade"})
	editor.show_tab("Terrain")
	tool_chips()["Smooth"].button_pressed = true
	stroke_at(Vector3i(200, 8, 200))
	editor.disarm()
	editor.show_tab("Water")
	editor.refresh()
	check(editor.water_stage_label.text.contains("stale")
		and editor.rebuild_note.is_visible_in_tree() and editor.rebuild_note.text.contains("faded")
		and editor.rebuild_note.text.contains(editor._m3(backend.map_state()["sculpt"]["faded_m3"])),
		"a faded stroke shows the Rebuild note with the faded volume")
	check(not editor.brush_water_label.is_visible_in_tree() and not editor.water_tick_label.is_visible_in_tree(), "the dev lines are hidden by default")
	editor.set_dev_lines(true)
	check(editor.brush_water_label.is_visible_in_tree() and editor.brush_water_label.text.contains("fade") and editor.water_tick_label.is_visible_in_tree(),
		"the dev key shows the brush-water mode and the water's tick")
	editor.set_dev_lines(false)
	check(not editor.brush_water_label.is_visible_in_tree(), "the dev key hides them again")
	check(backend.map_checks()["rows"].any(func(r): return r["check"] == "water_faded"), "the water_faded row appears")
	editor.rebuild_water()
	settle()
	check(not editor.rebuild_note.is_visible_in_tree() and editor.water_stage_label.text.contains("live"), "Rebuild clears the faded prompt")
	# The top-down view and its heatmap.
	editor.show_tab("Terrain")
	editor.topdown_ms = 0
	var fetches := func(): return backend.calls.filter(func(c): return c["method"] == "heightmap").size()
	check(fetches.call() == 0 and not editor.topdown.visible, "the heightmap is not fetched while the view is off")
	editor.topdown_box.button_pressed = true
	editor.refresh()
	check(editor.topdown.visible and editor.topdown_image != null and editor.topdown_image.get_size() == Vector2i(8, 8),
		"the top-down image has one pixel per column")
	var px: Color = editor.topdown_image.get_pixel(3, 2)
	check(int(round(px.r * 255.0)) + 256 * int(round(px.g * 255.0)) == 5, "each pixel holds its column's top (u16)")
	editor.refresh()
	check(fetches.call() == 1, "no refetch while t stands")
	editor.topdown_ms = 1000000
	editor._topdown_next_ms = Time.get_ticks_msec() + 1000000
	tool_chips()["Raise"].button_pressed = true
	stroke_at(Vector3i(3, 5, 3))
	editor.disarm()
	editor.refresh()
	check(fetches.call() == 1, "a change of t waits for the fetch interval")
	editor._topdown_next_ms = 0
	editor.refresh()
	check(fetches.call() == 2, "a change of t refetches the heightmap")
	editor.heatmap_box.button_pressed = true
	check((editor.topdown_rect.material as ShaderMaterial).get_shader_parameter("heatmap") == true, "the heatmap toggle switches the picture")
	editor.topdown_box.button_pressed = false
	editor.refresh()
	editor.edit({"op": "brush_water", "mode": "live"})
	editor.refresh()
	editor.shell = shell_before
	shell_double.queue_free()
	await process_frame


## One short stroke at `cell`: press, a step, release, and the replies drained.
func stroke_at(cell: Vector3i) -> void:
	view.pick = {"cell": cell, "face": 1, "sky": false}
	editor.tool_input(mouse(true))
	editor.brush_tick(0.05)
	editor.tool_input(mouse(false))
	drain()


## Let the fake's command point answer whatever the brush has in flight (bounded).
func drain() -> void:
	for i in 6:
		backend.advance(0.0)
		editor.brush_tick(0.0)
	editor.refresh()


func tool_chips() -> Dictionary:
	var chips := {}
	for chip in editor.tool_row.get_children():
		if not chip.is_queued_for_deletion():
			chips[chip.get_meta("tool", "")] = chip
	return chips


func picker_index(display: String) -> int:
	for i in editor.picker_rows.size():
		if editor.picker_rows[i]["display"] == display:
			return i
	return -1


## The map_edit commands sent with this op, oldest first.
func edits(op: String) -> Array:
	return backend.calls.filter(func(c): return c["method"] == "edit" and c["args"][0].get("op") == op).map(
		func(c): return c["args"][0])


func check_texts() -> Array:
	return editor.check_rows.get_children().filter(func(c): return c is BaseButton).map(
		func(r): return Kit.button_text(r).text)


## Every text the editor can put on screen: labels, arrows options and their tooltips.
func screen_texts() -> Array:
	var out: Array = []
	for node in editor.find_children("*", "Control", true, false):
		if node is Label:
			out.append(node.text)
		if node.get_script() == preload("res://ui/neon/neon_arrows.gd"):
			out.append_array(Array(node.options))
		if node is Control and node.tooltip_text != "":
			out.append(node.tooltip_text)
	return out


func press_key(code: Key) -> void:
	var event := InputEventKey.new()
	event.keycode = code
	event.physical_keycode = code
	event.pressed = true
	root.push_input(event, true)


func key(ctrl: bool, shift: bool) -> InputEventKey:
	var e := InputEventKey.new()
	e.keycode = KEY_Z
	e.pressed = true
	e.ctrl_pressed = ctrl
	e.shift_pressed = shift
	return e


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

