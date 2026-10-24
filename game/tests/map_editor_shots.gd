extends SceneTree
## UI-only pictures: private Xvfb through scripts/hidden.sh, never the desktop.
## Uses the same explicitly labelled stand-in as the missing-binding preview.
## Checkpoint 2 adds the Water, Life and Checks tabs against the fake session; the
## editor's own _process is held so every picture shows the state it names.

const Dialog := preload("res://ui/dialog.tscn")

class MissingMethods extends RefCounted:
	func query(_name: String, _args) -> Dictionary:
		return preload("res://tests/map_session_fake.gd").new().query("presets", null)

class ShellDouble extends Node:
	var dialog

var out := ""
var failures := 0
var editor
var shell_double: ShellDouble


func _initialize() -> void:
	var args := OS.get_cmdline_user_args()
	for i in args.size() - 1:
		if args[i] == "--out":
			out = args[i + 1]
	run.call_deferred()


func run() -> void:
	if out == "":
		quit(1)
		return
	DirAccess.make_dir_recursive_absolute(out)
	root.size = Vector2i(1920, 1080)
	editor = load("res://ui/map_editor.tscn").instantiate()
	root.add_child(editor)
	editor.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	var view := preload("res://ui/dev/world_view_stub.gd").new()
	root.add_child(view)
	view.set_process(false)
	view.visible = false
	editor.setup(MissingMethods.new(), view)
	editor.open()
	editor.set_process(false)
	editor.seed.text = "41"
	editor.generate()
	editor.session.complete()
	editor.refresh()
	for which in ["terrain", "map", "hidden"]:
		editor.show_tab("Terrain" if which == "terrain" else "Map")
		if which == "map":
			editor.map_name.text = "Map preview"
		if which == "hidden":
			editor.toggle_panel()
		await shot(which)
	editor.toggle_panel()
	var fake = editor.session
	# Water: dry, then live with a spring, a hose stroke, a raised lake and the hose armed.
	editor.show_tab("Water")
	await shot("water-dry")
	editor.add_water()
	fake.advance(0.2)
	editor.refresh()
	await shot("water-preparing")
	fake.complete()
	editor.refresh()
	editor.edit({"op": "spring", "at": [120, 14, 88], "rate_m3_s": 0.01, "supply": "aquifer"})
	editor.edit({"op": "hose", "at": [64, 20, 40], "volume_m3": 2.5, "stroke": 1})
	editor.edit({"op": "water_run", "running": true, "speed": 1.0})
	editor.edit({"op": "raised_lake", "action": "add", "at": [200, 30, 160], "level_y": 34, "sealed": true,
		"feed_m3_per_s": 0.05})
	editor.refresh()
	fake.advance(1.0)
	editor.rebuild_water()
	fake.complete()
	editor.edit({"op": "water_run", "running": true, "speed": 1.0})
	fake.advance(2.0)
	editor.refresh()
	for chip in editor.tool_row.get_children():
		if chip.get_meta("tool", "") == "Hose":
			chip.button_pressed = true
	editor.refresh()
	await shot("water-live")
	var scroll: ScrollContainer = editor.pages["Water"].get_child(0)
	scroll.scroll_vertical = 100000
	await shot("water-live-scrolled")
	scroll.scroll_vertical = 0
	editor.edit({"op": "water_table", "head_m": 3.5})
	editor.refresh()
	await shot("water-stale")
	editor.rebuild_water()
	fake.complete()
	editor.edit({"op": "water_run", "running": true, "speed": 1.0})
	editor.disarm()
	editor.refresh()
	# Life: a running Populate, its result, and the ask before replacing.
	editor.show_tab("Life")
	await shot("life-empty")
	editor.populate()
	fake.advance(0.3)
	editor.refresh()
	await shot("life-populating")
	fake.complete()
	editor.refresh()
	await shot("life-populated")
	shell_double = ShellDouble.new()
	var dialog = Dialog.instantiate()
	dialog.shell = shell_double
	shell_double.dialog = dialog
	root.add_child(shell_double)
	root.add_child(dialog)
	dialog.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	editor.shell = shell_double
	editor.populate()
	await shot("life-replace-ask")
	dialog.cancel()
	# Checks: running, rows, rows out of date after an edit, and the badge with errors.
	editor.show_tab("Checks")
	editor.run_checks()
	fake.advance(0.2)
	editor.refresh()
	await shot("checks-running")
	fake.finish_checks()
	editor.refresh()
	await shot("checks-rows")
	editor.edit({"op": "hose", "at": [64, 20, 40], "volume_m3": 1.0, "stroke": 2})
	editor.refresh()
	await shot("checks-out-of-date")
	editor.toggle_panel()
	editor.add_notice("map_save: sample refusal for the badge")
	editor.refresh()
	await shot("hidden-badge-errors")
	editor.queue_free()
	view.queue_free()
	shell_double.queue_free()
	dialog.queue_free()
	await process_frame
	print("MAP EDITOR SHOTS ", "OK" if failures == 0 else "FAILED")
	quit(0 if failures == 0 else 1)


func shot(which: String) -> void:
	for frame in 4:
		await process_frame
	await RenderingServer.frame_post_draw
	var path := out.path_join("map-editor-" + which + ".png")
	var image := root.get_texture().get_image()
	image.save_png(path)
	var fits: bool = not editor.panel.visible or (editor.panel.position.x + editor.panel.size.x <= 1920
		and editor.panel.position.y + editor.panel.size.y <= editor.bar.position.y)
	for control in editor.bar.find_children("*", "Control", true, false):
		if control.is_visible_in_tree() and control.get_global_rect().end.y > 1080:
			fits = false
	if not fits or image.get_size() != Vector2i(1920, 1080):
		failures += 1
	print("SHOT ", path, " · ", image.get_size(), " · panel fits=", fits,
		" · panel=", editor.panel.get_rect(), " · bar=", editor.bar.get_rect())
