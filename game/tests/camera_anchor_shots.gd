extends SceneTree
## CAM-ANCHOR's pictures for Wrysk, headless (no window): the two glyphs on swatches, then the
## free camera on real terrain mid-orbit and mid-wheel through the view's own input.
##   godot --headless --path game --resolution 1920x1080 --script res://tests/camera_anchor_shots.gd \
##     -- --out DIR [--config config/desktop/terrarium-wide.toml] [--seed 1]
## Headless Godot draws no canvas, so each picture is the renderer's own frame with the glyph
## image put on it where the view draws it: the orbit glyph at the press point (the view's
## `orbit_glyph_at`), the zoom glyph at the pointer (it is a system cursor, never in a frame).
## glyphs.png: per row the orbit then the zoom glyph, at 1x then 4x (nearest), on sand,
## water blue and near black.

const View := preload("res://world/world_view.gd")
const GLYPHS := preload("res://ui/camera_glyphs.gd")
var failures := 0
var out := "/build/scratch/CAM-ANCHOR"
var config := "config/desktop/terrarium-wide.toml"
var seed_arg := "1"
var session
var view


func _initialize() -> void:
	Engine.max_fps = 60
	var args := OS.get_cmdline_user_args()
	for k in ["--out", "--config", "--seed"]:
		var at := args.find(k)
		if at >= 0 and at + 1 < args.size():
			match k:
				"--out": out = args[at + 1]
				"--config": config = args[at + 1]
				"--seed": seed_arg = args[at + 1]
	run.call_deferred()


func check(ok: bool, message: String) -> void:
	print(("PASS " if ok else "FAIL ") + message)
	if not ok:
		failures += 1


func until(condition: Callable, timeout_s := 120.0) -> bool:
	var end := Time.get_ticks_msec() + int(timeout_s * 1000.0)
	while not condition.call():
		if Time.get_ticks_msec() >= end:
			return false
		await process_frame
	return true


func settle() -> void:
	var last: int = view.frames_shown
	var quiet := 0
	var end := Time.get_ticks_msec() + 20000
	while quiet < 8 and Time.get_ticks_msec() < end:
		await process_frame
		if view.frames_shown == last:
			quiet += 1
		else:
			quiet = 0
			last = view.frames_shown


## `glyph` blended onto `image` centred on `at` (image pixels).
func put(image: Image, glyph: Image, at: Vector2) -> void:
	if image.get_format() != Image.FORMAT_RGBA8:
		image.convert(Image.FORMAT_RGBA8)
	glyph.convert(Image.FORMAT_RGBA8)
	var corner := Vector2i((at - Vector2(glyph.get_size()) * 0.5).round())
	image.blend_rect(glyph, Rect2i(Vector2i.ZERO, glyph.get_size()), corner)


func glyph_sheet() -> void:
	var px := GLYPHS.side_px(1.0)
	var swatches := [Color("#d9c08a"), Color("#2f6fa8"), Color("#07060f")]
	var cell := px * 4 + 48
	var sheet := Image.create(cell * 4, cell * 3, false, Image.FORMAT_RGBA8)
	for row in swatches.size():
		sheet.fill_rect(Rect2i(0, row * cell, cell * 4, cell), swatches[row])
		var col := 0
		for kind in ["orbit", "zoom"]:
			var g := GLYPHS.image(kind, px)
			g.convert(Image.FORMAT_RGBA8)
			put(sheet, g, Vector2(col * cell + cell * 0.5, row * cell + cell * 0.5))
			var big := g.duplicate()
			big.resize(px * 4, px * 4, Image.INTERPOLATE_NEAREST)
			put(sheet, big, Vector2((col + 1) * cell + cell * 0.5, row * cell + cell * 0.5))
			col += 2
	sheet.save_png(out.path_join("glyphs.png"))
	print("SHOT %s (glyphs %d px)" % [out.path_join("glyphs.png"), px])


func button(b: MouseButton, pressed: bool, at: Vector2) -> InputEventMouseButton:
	var e := InputEventMouseButton.new()
	e.button_index = b
	e.pressed = pressed
	e.position = at
	e.factor = 1.0
	return e


func run() -> void:
	DirAccess.make_dir_recursive_absolute(out)
	glyph_sheet()
	root.size = Vector2i(1920, 1080)
	session = CubariumSession.new()
	var cfg := ProjectSettings.globalize_path("res://../" + config).simplify_path()
	var refused: String = session.generate_candidates({"config": cfg, "seed": seed_arg}, 1)
	check(refused == "", "candidate accepted: %s" % refused)
	if refused != "":
		return finish()
	var ready := await until(func():
		var list: Array = session.candidates()
		return not list.is_empty() and list[0]["state"] in ["ready", "failed"], 120.0)
	if not ready or session.candidates()[0]["state"] != "ready":
		check(false, "candidate ready")
		return finish()
	view = View.new()
	view.config_path = config
	view.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	root.add_child(view)
	view.set_free_camera(true)
	view.show_view(session.candidate_ref(0))
	if not await until(func(): return view.frame_free and view.frames_shown > 0 and view.lighting_ready, 120.0):
		check(false, "a lit free frame: %s" % view.problem())
		return finish()
	# A closer look than the overview, turned a little, so the ground fills the picture.
	view.renderer.free_orbit(30.0, 0.0)
	view.renderer.free_zoom(0.55)
	await settle()

	# Mid-orbit: pressed right of the middle, the hand dragged away over a few frames.
	var p := Vector2(1150, 600)
	view._mouse = p
	view._gui_input(button(MOUSE_BUTTON_RIGHT, true, p))
	var hand := p
	for i in 12:
		var m := InputEventMouseMotion.new()
		hand += Vector2(9, -3)
		m.position = hand
		m.relative = Vector2(9, -3)
		view._gui_input(m)
		await process_frame
	await settle()
	check(view.orbit_glyph_at() == p and view.pointer_captured(), "mid-orbit the glyph is at the press (%s)" % view.orbit_glyph_at())
	var frame: Image = view.frame_image()
	if frame != null:
		var image: Image = frame.duplicate()
		var k: Vector2 = Vector2(image.get_size()) / view.size
		var px := roundi(GLYPHS.SIZE_PX * k.y)
		put(image, GLYPHS.image("orbit", px), view.orbit_glyph_at() * k)
		image.save_png(out.path_join("orbit.png"))
		print("SHOT %s %dx%d glyph %d px at %s" % [out.path_join("orbit.png"), image.get_width(), image.get_height(), px, p * k])
	else:
		check(false, "a frame mid-orbit")
	view._gui_input(button(MOUSE_BUTTON_RIGHT, false, hand))
	check(not view.pointer_captured() and view.orbit_glyph_at() == Vector2(-1, -1), "the release ends it")
	await settle()

	# Mid-wheel: three notches in at a point left of the middle, the picture taken while easing.
	var w := Vector2(760, 640)
	var mm := InputEventMouseMotion.new()
	mm.position = w
	view._gui_input(mm)
	var t0 := Time.get_ticks_msec()
	for i in 3:
		view._gui_input(button(MOUSE_BUTTON_WHEEL_UP, true, w))
		await process_frame
	await process_frame
	var c: Dictionary = view.renderer.free_camera()
	print("CAMERA mid-wheel zoom %.3f drawn %.3f" % [float(c.get("zoom", -1)), float(c.get("drawn_zoom", -1))])
	check(view.zoom_glyph_shown(), "mid-wheel the zoom cursor is shown")
	frame = view.frame_image()
	if frame != null:
		var image: Image = frame.duplicate()
		var k: Vector2 = Vector2(image.get_size()) / view.size
		var px := roundi(GLYPHS.SIZE_PX * k.y)
		put(image, GLYPHS.image("zoom", px), w * k)
		image.save_png(out.path_join("wheel.png"))
		print("SHOT %s %dx%d glyph %d px at %s" % [out.path_join("wheel.png"), image.get_width(), image.get_height(), px, w * k])
	else:
		check(false, "a frame mid-wheel")
	var gone := await until(func(): return not view.zoom_glyph_shown(), 5.0)
	print("NOTE the zoom cursor went %d ms after the first notch; settled %s" % [Time.get_ticks_msec() - t0, view.zoom_settled()])
	check(gone and view.zoom_settled(), "the zoom cursor goes once the real camera's zoom settles")
	finish()


func finish() -> void:
	if view != null:
		view.queue_free()
	if session != null:
		session.close()
	session = null
	print("RESULT ", "PASS" if failures == 0 else "FAIL %d" % failures)
	quit(1 if failures > 0 else 0)
