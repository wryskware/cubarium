extends SceneTree
## UI-only pictures: private Xvfb through scripts/hidden.sh, never the desktop.
## Uses the same explicitly labelled stand-in as the missing-binding preview.

class MissingMethods extends RefCounted:
	func query(_name: String, _args) -> Dictionary:
		return preload("res://tests/map_session_fake.gd").new().query("presets", null)

var out := ""
var failures := 0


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
	var editor = load("res://ui/map_editor.tscn").instantiate()
	root.add_child(editor)
	editor.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	var view := preload("res://ui/dev/world_view_stub.gd").new()
	root.add_child(view)
	view.set_process(false)
	view.visible = false
	editor.setup(MissingMethods.new(), view)
	editor.open()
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
		for frame in 4:
			await process_frame
		await RenderingServer.frame_post_draw
		var path := out.path_join("map-editor-" + which + ".png")
		var image := root.get_texture().get_image()
		image.save_png(path)
		var fits: bool = editor.panel.position.x + editor.panel.size.x <= 1920 \
			and editor.panel.position.y + editor.panel.size.y <= editor.bar.position.y
		for control in editor.bar.find_children("*", "Control", true, false):
			if control.is_visible_in_tree() and control.get_global_rect().end.y > 1080:
				fits = false
		if not fits or image.get_size() != Vector2i(1920, 1080):
			failures += 1
		print("SHOT ", path, " · ", image.get_size(), " · panel fits=", fits,
			" · panel=", editor.panel.get_rect(), " · bar=", editor.bar.get_rect())
	editor.queue_free()
	view.queue_free()
	await process_frame
	print("MAP EDITOR SHOTS ", "OK" if failures == 0 else "FAILED")
	quit(0 if failures == 0 else 1)
