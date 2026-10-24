extends SceneTree
## UI contract tests, with no terrain generation or GPU renderer. Run headless via labd.

const Fake := preload("res://tests/map_session_fake.gd")
const Kit := preload("res://ui/colony/colony_kit.gd")

class ViewDouble extends RefCounted:
	var frame_generation := 0
	var lighting_ready := true
	var free_camera := false
	var captures := 0
	var resets := 0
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

var failures := 0
var main
var editor
var backend
var view := ViewDouble.new()


func _initialize() -> void:
	run.call_deferred()


func check(ok: bool, what: String) -> void:
	print(("PASS " if ok else "FAIL ") + what)
	if not ok:
		failures += 1


func run() -> void:
	root.size = Vector2i(1920, 1080)
	main = load("res://main.tscn").instantiate()
	main.settings_path = "/tmp/map-ui-1-test-shell.cfg"
	main.saves_root = "/tmp/map-ui-1-test-world-saves"
	main.quit_hook = func(): pass
	root.add_child(main)
	# Disable before the first process frame: this test never starts the Rust renderer.
	main.world_view.set_process(false)
	editor = main.map_editor
	backend = Fake.new()
	editor.maps_root = "/tmp/map-ui-1-test-maps"
	editor.setup(backend, view)
	check(not editor.using_fake and editor.session == backend, "a complete map API is used directly")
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
		check(editor.pages[title].visible and editor.pages[title].get_child(0).text.contains("coming"), title + " tab is marked coming")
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
	editor.pages["Map"].get_child(-1).pressed.emit()
	check(not main.editor_mode and not editor.visible and main.menu.visible and main.menu.startup,
		"Back to title closes the editor without offering a living-world save")
	# Exercise the missing-method selector separately from the complete contract double.
	editor.setup(MissingMethods.new(), main.world_view)
	check(editor.using_fake and editor.session.get_script() == Fake, "missing real methods select the development fake")
	main.menu.buttons["map"].pressed.emit()
	editor.blank()
	main.escape()
	check(editor.session.map_state()["state"] == "none" and main.menu.visible,
		"leaving during an operation closes the fake and returns to title")
	print("MAP EDITOR %s (%d failures)" % ["OK" if failures == 0 else "FAILED", failures])
	main.queue_free()
	await process_frame
	quit(0 if failures == 0 else 1)


func settle() -> void:
	backend.complete()
	editor.refresh()


func last(method: String) -> Dictionary:
	for i in range(backend.calls.size() - 1, -1, -1):
		if backend.calls[i]["method"] == method:
			return backend.calls[i]
	return {}

