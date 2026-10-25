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

## Checkpoint 3: the cursor the brush and the hand tools read (free_pick), and fly-to.
class PickView extends RefCounted:
	var pick := {}
	var tool = null
	var focus = null
	func free_pick() -> Dictionary:
		return pick.duplicate()
	func set_focus(p: Vector3) -> void:
		focus = p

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
	await checkpoint_3(fake)
	editor.queue_free()
	view.queue_free()
	shell_double.queue_free()
	dialog.queue_free()
	await process_frame
	print("MAP EDITOR SHOTS ", "OK" if failures == 0 else "FAILED")
	quit(0 if failures == 0 else 1)


## Checkpoint 3 (map-editor-3 contract §6): the terrain tools, undo, the faded Rebuild prompt,
## the Life tab with placements and its entry list, the new check rows and the top-down view.
func checkpoint_3(fake) -> void:
	editor.toggle_panel()
	editor.seed.text = "42"
	editor.generate()
	fake.complete()
	editor.refresh()
	var cursor := PickView.new()
	editor.view = cursor
	editor.brush.picker = cursor
	fake.heights_size = 160
	fake.heights_shape = "hills"
	# Terrain: Raise armed after two strokes, the brush settings in view.
	editor.show_tab("Terrain")
	editor.refresh()
	editor.strength_choice.index = editor.STRENGTH_SCALES.find(2.0)
	_arm("Raise")
	_stroke(cursor, [Vector3i(60, 20, 60), Vector3i(64, 20, 62)])
	_stroke(cursor, [Vector3i(90, 22, 70)])
	_arm("Raise")
	var scroll: ScrollContainer = editor.pages["Terrain"].get_child(0)
	scroll.scroll_vertical = 100000
	await shot("terrain-raise")
	editor.material_choice.index = editor.MATERIALS.find("rock")
	editor.depth_choice.index = 2
	_arm("Paint")
	_stroke(cursor, [Vector3i(70, 20, 80)])
	_arm("Paint")
	await shot("terrain-paint")
	# A chunked undo at work: progress, no Cancel.
	fake.big_next = true
	_arm("Smooth")
	_stroke(cursor, [Vector3i(40, 20, 40)])
	editor.disarm()
	editor.undo()
	fake.advance(0.4)
	editor.refresh()
	await shot("undo-working")
	fake.finish_undo()
	editor.refresh()
	scroll.scroll_vertical = 0
	# Water, then the fade fallback's prompt.
	editor.add_water()
	fake.complete()
	editor.refresh()
	editor.edit({"op": "brush_water", "mode": "fade"})
	_arm("Lower")
	_stroke(cursor, [Vector3i(100, 20, 100), Vector3i(104, 20, 101), Vector3i(108, 20, 103)])
	editor.disarm()
	editor.show_tab("Water")
	editor.refresh()
	await shot("water-faded")
	editor.rebuild_water()
	fake.complete()
	editor.edit({"op": "brush_water", "mode": "live"})
	editor.refresh()
	# Life: placements, a den, a refusal, a refused entry, a picked entry.
	editor.show_tab("Life")
	editor.refresh()
	var spots := [["Frondgrazer", Vector3i(120, 18, 140)], ["Frondgrazer", Vector3i(126, 18, 141)],
		["Springturf", Vector3i(130, 18, 150)], ["Spiretree", Vector3i(133, 19, 152)], ["Bellwing", Vector3i(140, 19, 150)]]
	_arm("Place")
	for spot in spots:
		editor.picker_choice.index = _picker(spot[0])
		cursor.pick = {"cell": spot[1], "face": 1, "sky": false}
		editor.tool_input(_mouse(true))
		editor.refresh()
	fake.den_expect_next = true
	editor.picker_choice.index = _picker("Veilhound")
	_arm("Den")
	cursor.pick = {"cell": Vector3i(160, 18, 170), "face": 1, "sky": false}
	editor.tool_input(_mouse(true))
	editor.refresh()
	fake.fail_next = "life_place"
	_arm("Place")
	cursor.pick = {"cell": Vector3i(170, 30, 170), "face": 1, "sky": false}
	editor.tool_input(_mouse(true))
	editor.refresh()
	var turf: Array = fake.map_life_entries({"kind": "plant"})["entries"]
	fake.refuse_entry(int(turf[0]["id"]), "no plant site: the face is under water")
	_arm("Move")
	cursor.pick = {"cell": Vector3i(120, 18, 140), "face": 1, "sky": false}
	editor.tool_input(_mouse(true))
	editor.refresh()
	await shot("life-placements")
	var life_scroll: ScrollContainer = editor.pages["Life"].get_child(0)
	life_scroll.scroll_vertical = 100000
	await shot("life-entries")
	life_scroll.scroll_vertical = 0
	editor.disarm()
	# A stroke over a placed entry, and an undo of terrain on wet ground: their rows.
	editor.show_tab("Terrain")
	_arm("Raise")
	_stroke(cursor, [Vector3i(126, 18, 141)])
	editor.disarm()
	_arm("Flatten")
	_stroke(cursor, [Vector3i(20, 18, 20)])
	editor.disarm()
	editor.undo()
	editor.refresh()
	editor.show_tab("Checks")
	editor.refresh()
	await shot("checks-new-rows")
	var checks_scroll: ScrollContainer = editor.check_rows.get_parent()
	checks_scroll.scroll_vertical = 100000
	await shot("checks-new-rows-scrolled")
	checks_scroll.scroll_vertical = 0
	# The top-down view: relief, heatmap, and with the panel hidden.
	editor.show_tab("Terrain")
	editor.topdown_ms = 0
	editor.topdown_box.button_pressed = true
	editor.refresh()
	await shot("topdown-relief")
	editor.heatmap_box.button_pressed = true
	editor.refresh()
	await shot("topdown-heatmap")
	editor.toggle_panel()
	await shot("topdown-hidden-panel")
	editor.toggle_panel()


func _arm(title: String) -> void:
	for chip in editor.tool_row.get_children():
		if chip.get_meta("tool", "") == title and not chip.is_queued_for_deletion():
			chip.button_pressed = false
			chip.button_pressed = true


func _picker(display: String) -> int:
	for i in editor.picker_rows.size():
		if editor.picker_rows[i]["display"] == display:
			return i
	return 0


## A held stroke through `cells`, its replies drained.
func _stroke(cursor: PickView, cells: Array) -> void:
	cursor.pick = {"cell": cells[0], "face": 1, "sky": false}
	editor.tool_input(_mouse(true))
	for cell in cells:
		cursor.pick = {"cell": cell, "face": 1, "sky": false}
		editor.brush_tick(0.1)
		editor.session.advance(0.0)
	editor.tool_input(_mouse(false))
	for i in 6:
		editor.session.advance(0.0)
		editor.brush_tick(0.0)
	editor.refresh()


func _mouse(pressed: bool) -> InputEventMouseButton:
	var e := InputEventMouseButton.new()
	e.button_index = MOUSE_BUTTON_LEFT
	e.pressed = pressed
	return e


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
		if control.is_visible_in_tree() and (control.get_global_rect().end.y > 1080 or control.get_global_rect().end.x > 1920):
			fits = false
	if not fits or image.get_size() != Vector2i(1920, 1080):
		failures += 1
	print("SHOT ", path, " · ", image.get_size(), " · panel fits=", fits,
		" · panel=", editor.panel.get_rect(), " · bar=", editor.bar.get_rect())
