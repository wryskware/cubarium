extends SceneTree
## DOT-FONT: the dot-font switch (ui/neon/dot_font.gd) on the title screen, in pictures:
## - a missing font file leaves the six roles on Gridlite;
## - after a switch the dot fields (NeonDotField) shape their text in the font in force;
## - "ours" changes the picture of a screen already showing, "gridlite" brings back the very
##   picture it started with, and "ours" again gives the same picture as the first time;
## - our file is read again once it has changed on disk, and not before.
## It needs fonts/cubarium-dots.ttf (scripts/install-dot-font.sh). It changes only this run's
## in-memory font resources. No world and no card: software GL on a private display, never
## on Wrysk's screen:
##   LIBGL_ALWAYS_SOFTWARE=1 scripts/hidden.sh godot --path game --rendering-method gl_compatibility \
##       --resolution 1920x1080 --script res://tests/dot_font_switch_test.gd -- DIR
## DIR: a scratch directory; the pictures (gridlite.png, ours.png, back.png) go there.

const DotFont := preload("res://ui/neon/dot_font.gd")
var failures := 0
var out := ""


func check(ok: bool, name: String) -> void:
	print(("PASS " if ok else "FAIL ") + name)
	if not ok:
		failures += 1


func _initialize() -> void:
	var args := OS.get_cmdline_user_args()
	if args.is_empty():
		printerr("dot_font_switch_test: give a scratch directory")
		quit(1)
		return
	out = args[0]
	DirAccess.make_dir_recursive_absolute(out)
	run()


func shot(name: String) -> Image:
	for i in 12:
		await process_frame
	await RenderingServer.frame_post_draw
	var img := root.get_texture().get_image()
	img.save_png(out.path_join(name + ".png"))
	return img


func roles() -> Array:
	var res := []
	for r in DotFont.ROLES:
		res.append(load("res://ui/neon/fonts/%s.tres" % r))
	return res


func indices(glyphs: Array) -> Array:
	return glyphs.map(func(g): return g.index)


func all_on(font: Font) -> bool:
	for fv in roles():
		if fv.base_font != font:
			return false
	return true


func run() -> void:
	var gridlite: Font = roles()[0].base_font
	check(gridlite != null and all_on(gridlite), "fixture: the six roles start on one font, Gridlite")
	check(DotFont.in_force == "gridlite", "Gridlite is in force before anything is chosen")
	check(DotFont.use("ours", "res://fonts/no-such-font.ttf") == "gridlite" and all_on(gridlite),
		"ours with its file missing leaves the roles on Gridlite")
	if not DotFont.available():
		printerr("dot_font_switch_test: %s is missing (scripts/install-dot-font.sh)" % DotFont.OURS_PATH)
		quit(1)
		return
	var scene: Node = (load("res://ui/main_screen.tscn") as PackedScene).instantiate()
	root.add_child(scene)
	var role: Font = roles()[0]
	var a := await shot("gridlite")
	var gridlite_shape := indices(NeonDotField._glyphs(role, 91, "Cubarium"))
	check(DotFont.use("ours") == "ours" and DotFont.in_force == "ours", "ours is in force when its file is there")
	var ours: Font = roles()[0].base_font
	check(ours != gridlite and all_on(ours), "the six roles are on our font")
	var b := await shot("ours")
	var kept := indices(NeonDotField._glyphs(role, 91, "Cubarium"))
	check(kept == indices(NeonDotField._shape(role, 91, "Cubarium")) and kept != gridlite_shape,
		"the dot fields' kept shapings are our font's glyphs, not Gridlite's (%s, were %s)" % [kept, gridlite_shape])
	check(a.get_data() != b.get_data(), "a screen already showing changes picture")
	check(DotFont.use("gridlite") == "gridlite" and all_on(gridlite), "gridlite puts the roles back on Gridlite's own font")
	var c := await shot("back")
	check(a.get_data() == c.get_data(), "and the screen is the very picture it started with")
	DotFont.use("ours")
	check(roles()[0].base_font == ours, "ours again uses the font already read (the file has not changed)")
	var d := await shot("ours-again")
	check(b.get_data() == d.get_data(), "and gives the same picture as the first time")
	# a rebuilt file: a copy with a later time stamp is read afresh
	var copy := out.path_join("copy.ttf")
	DirAccess.copy_absolute(ProjectSettings.globalize_path(DotFont.OURS_PATH), copy)
	DotFont.use("ours", copy)
	var first: Font = roles()[0].base_font
	DotFont.use("gridlite")
	DotFont.use("ours", copy)
	check(roles()[0].base_font == first, "fixture: the copy is not read twice while unchanged")
	OS.execute("touch", ["-d", "2031-01-01 00:00:00", copy])
	DotFont.use("gridlite")
	DotFont.use("ours", copy)
	check(roles()[0].base_font != first and DotFont.in_force == "ours", "a file changed on disk is read again")
	DotFont.use("gridlite")
	print("dot_font_switch_test: %d failed" % failures)
	quit(1 if failures > 0 else 0)
