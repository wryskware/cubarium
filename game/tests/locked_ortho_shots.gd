extends SceneTree
## APP-LOCKED-ORTHO end to end (the app shell, its real session and renderer; never a window
## on the screen): with Settings' Fixed Camera on (CAM: the free camera is the world default),
## a live world opens in the render core, locked orthographic, and steers.
##
##   CUBARIUM_GODOT_GPU=1 scripts/hidden.sh scripts/run-game.sh --resolution 1920x1080 \
##       --script res://tests/locked_ortho_shots.gd -- --out DIR --saves DIR --cfg FILE \
##       [--found-torus NAME | --load NAME] [--ring] [--mp4] [--timing S] [--fixed-ref]
##
## Opens the world (Continue the saves' latest; `--load` a slot; `--found-torus` founds a
## w512 torus from the picker and saves it as NAME), times its first render-core frame, then
## takes stills of the locked orientations (a torus's sides 0–3 by E; with `--ring`, a ring's
## two long sides 0 and 2, APP-LOCKED-ORTHO-2; top by T), one after a pan
## (D held) and one after a wheel zoom, then Fixed Camera off (free) and a pan. Each step checks the camera
## asked moved as asked and the picture changed (the FREE-STUCK bug: a free camera that never
## moved). `--mp4` keeps every frame of one E snap in memory, written as DIR/snap/*.png for
## ffmpeg. `--timing S` instead sits locked for S seconds with a snap every few seconds (the
## frame log, `CUBARIUM_FRAME_LOG`, is the measurement). Log: DIR/shots.log; exit 0 only if
## every check passed. The stills are evidence for Wrysk, never a look decision.
## `--fixed-ref` ends with the old fixed view of the same world as it opens (reference only:
## the renderer's core-only switch turned off, the fixed view's own framing), DIR/fixed-reference.png.

var out := ""
var saves := ""
var cfg := ""
var found := ""
var load_name := ""
var mp4 := false
var timing_s := 0.0
var ring := false
var fixed_ref := false
var main
var view
var failures := 0
var lines := PackedStringArray()
var t0 := 0


func say(s: String) -> void:
	print(s)
	lines.append(s)


func check(ok: bool, what: String) -> void:
	say(("PASS " if ok else "FAIL ") + what)
	if not ok:
		failures += 1


func _initialize() -> void:
	var args := OS.get_cmdline_user_args()
	for i in args.size():
		var next: String = args[i + 1] if i + 1 < args.size() else ""
		match args[i]:
			"--out": out = next
			"--saves": saves = next
			"--cfg": cfg = next
			"--found-torus": found = next
			"--load": load_name = next
			"--mp4": mp4 = true
			"--timing": timing_s = float(next)
			"--ring": ring = true
			"--fixed-ref": fixed_ref = true
	DirAccess.make_dir_recursive_absolute(out)
	Engine.max_fps = 60
	run.call_deferred()


func frames(n: int) -> void:
	for i in n:
		await process_frame


func until(f: Callable, timeout_s: float) -> bool:
	var start := Time.get_ticks_msec()
	while not f.call():
		if Time.get_ticks_msec() - start > timeout_s * 1000.0:
			return false
		await process_frame
	return true


func secs() -> float:
	return (Time.get_ticks_msec() - t0) / 1000.0


func key(k: Key, pressed: bool) -> void:
	var e := InputEventKey.new()
	e.keycode = k
	e.physical_keycode = k
	e.pressed = pressed
	Input.parse_input_event(e)
	Input.flush_buffered_events()


func tap(k: Key) -> void:
	key(k, true)
	await frames(1)
	key(k, false)


func cam() -> Dictionary:
	return view.renderer.free_camera() if view.renderer != null else {}


func picture_hash() -> int:
	var img: Image = view.frame_image()
	return hash(img.get_data()) if img != null else 0


func state(tag: String) -> void:
	var r = view.renderer
	var st: Dictionary = r.stats() if r != null else {}
	say("%s t=%.1f free_camera=%s frame_free=%s free_only=%s locked=%s shown=%d raster=%s path=%s handoff=%s free_frames=%s err='%s' cam=%s" % [
		tag, secs(), view.free_camera, view.frame_free, view.free_only(), view.locked_view(),
		view.frames_shown, view.raster_size, view.last_frame_path, view.handoff_state,
		st.get("pass_free_n"), r.error() if r != null else "", cam()])


## Let the drawn camera land (the rig eases over ~0.1 s; a few frames more for the picture).
func settle() -> void:
	await frames(60)


func still(name: String) -> void:
	var img: Image = view.frame_image()
	if img == null:
		say("STILL %s: no picture" % name)
		failures += 1
		return
	var path := out.path_join(name + ".png")
	img.save_png(path)
	say("STILL %s %s %s" % [path, img.get_size(), cam()])


func open() -> bool:
	t0 = Time.get_ticks_msec()
	if found != "":
		main._on_menu("new")
		await frames(2)
		main.picker.select("w512", "terrarium")
		main.picker._seed.text = "7"
		check(main.picker.generate(1) == "", "a w512 candidate asked for")
		check(await until(func(): return main.picker._pickable(0), 2400.0), "the candidate drawn (%.0f s)" % secs())
		main.picker._pick(0)
		t0 = Time.get_ticks_msec()
	elif load_name != "":
		main.load_slot(load_name)
	else:
		main._on_menu("resume")
	# The first frame of the world must be the core's: no fixed-view frame before it.
	var fixed_first := [false]
	var got: bool = await until(func():
		if view.frames_shown > 0 and not view.frame_free and main.has_world():
			fixed_first[0] = true
		return main.busy() == "" and main.has_world() and view.frame_free and view.frames_shown > 0, 600.0)
	say("FIRST-CORE-FRAME %.1f s after %s (world %s)" % [secs(), "founding" if found != "" else "loading", main.has_world()])
	check(got, "the world opened and drew a render-core frame")
	check(not fixed_first[0], "no fixed-view frame was shown before the core's")
	return got


func run() -> void:
	main = load("res://main.tscn").instantiate()
	main.saves_root = saves
	main.settings_path = cfg
	main.autoload = false
	main.quit_hook = func(): pass
	root.add_child(main)
	await frames(3)
	view = main.world_view
	# CAM: the locked view is Settings' Fixed Camera, ticked as a viewer would.
	main.settings_page.choose_fixed_camera(true)
	if await open():
		await until(func(): return view.lighting_ready and view.frames_shown > 30, 120.0)
		main.session.pause()
		await settle()
		state("OPEN")
		if timing_s > 0.0:
			await timing()
		else:
			await shots()
			if fixed_ref:
				await fixed_reference()
	if found != "":
		check(main.save_slot(found) == "", "saving the torus as %s" % found)
		check(await until(func(): return main.pending_save.is_empty(), 300.0), "saved")
	var f := FileAccess.open(out.path_join("shots.log"), FileAccess.WRITE)
	f.store_string("\n".join(lines) + "\n")
	f.close()
	say("locked_ortho_shots: %d failure(s)" % failures)
	quit(1 if failures > 0 else 0)


func shots() -> void:
	var c := cam()
	check(view.free_camera and view.free_only() and view.locked_view(), "a live world opens in the core, locked")
	check(bool(c.get("locked", false)) and int(c.get("side", -1)) == 0 and not bool(c.get("perspective", true)),
		"locked, side 0, orthographic (%s)" % c)
	await still("locked-side0")
	var h := picture_hash()
	var sides: Array = [2] if ring else [1, 2, 3]
	for side in sides:
		if mp4 and side == sides[0]:
			await record_snap()
		else:
			await tap(KEY_E)
			await settle()
		c = cam()
		check(int(c.get("side", -1)) == side and absf(float(c.get("drawn_yaw", -1.0)) - 90.0 * side) < 0.05,
			"E turns the drawn view to side %d (%s)" % [side, c])
		var h2 := picture_hash()
		check(h2 != h, "the picture changed with the side")
		h = h2
		await still("locked-side%d" % side)
	await tap(KEY_E)
	await settle()
	check(int(cam().get("side", -1)) == 0, "E from side %d comes back to side 0" % sides[-1])
	await tap(KEY_T)
	await settle()
	c = cam()
	check(bool(c.get("top", false)) and absf(float(c.get("drawn_pitch", 0.0)) - 90.0) < 0.05, "T looks straight down (%s)" % c)
	await still("locked-top")
	await tap(KEY_T)
	await settle()
	var before := cam()
	check(not bool(before.get("top", true)), "T again looks from the side")
	h = picture_hash()
	# A pan: D held for a second.
	key(KEY_D, true)
	await frames(60)
	key(KEY_D, false)
	await settle()
	c = cam()
	check(Vector3(c.get("drawn_focus", Vector3.ZERO)).distance_to(before.get("drawn_focus", Vector3.ZERO)) > 1.0 and picture_hash() != h,
		"D pans the drawn locked view (focus %s -> %s)" % [before.get("drawn_focus"), c.get("drawn_focus")])
	check(float(c.get("yaw", -1.0)) == float(before.get("yaw", -2.0)) and float(c.get("pitch", -1.0)) == float(before.get("pitch", -2.0)),
		"a pan keeps the side and tilt")
	await still("locked-pan")
	# A zoom: three wheel steps in at the middle.
	before = cam()
	h = picture_hash()
	for i in 3:
		var w := InputEventMouseButton.new()
		w.button_index = MOUSE_BUTTON_WHEEL_UP
		w.pressed = true
		w.factor = 1.0
		w.position = view.size * 0.5
		view._gui_input(w)
	await settle()
	c = cam()
	check(float(c.get("drawn_zoom", 0.0)) < float(before.get("drawn_zoom", 0.0)) * 0.9 and picture_hash() != h,
		"the wheel zooms the drawn locked view in (%.1f -> %.1f)" % [float(before.get("drawn_zoom", 0.0)), float(c.get("drawn_zoom", 0.0))])
	await still("locked-zoom")
	# Fixed Camera off: free, where it looks; then a pan.
	main.settings_page.choose_fixed_camera(false)
	await settle()
	c = cam()
	check(not bool(c.get("locked", true)) and bool(c.get("perspective", false)) and view.free_camera, "Fixed Camera off frees the camera, in perspective (%s)" % c)
	before = c
	h = picture_hash()
	key(KEY_D, true)
	await frames(60)
	key(KEY_D, false)
	await settle()
	c = cam()
	check(Vector3(c.get("drawn_focus", Vector3.ZERO)).distance_to(before.get("drawn_focus", Vector3.ZERO)) > 1.0 and picture_hash() != h,
		"D pans the drawn free camera (focus %s -> %s)" % [before.get("drawn_focus"), c.get("drawn_focus")])
	key(KEY_E, true)
	await frames(30)
	key(KEY_E, false)
	await settle()
	check(absf(float(cam().get("drawn_yaw", 0.0)) - float(c.get("drawn_yaw", 0.0))) > 1.0, "held E turns the drawn free camera")
	state("FREE")
	await still("free-pan")
	main.settings_page.choose_fixed_camera(true)
	await settle()
	c = cam()
	check(bool(c.get("locked", false)) and int(c.get("yaw", -1)) % 90 == 0, "Fixed Camera locks it again on a side (%s)" % c)


## Every frame of one E snap (side 0 -> the next), kept in memory then written for the MP4.
func record_snap() -> void:
	var images: Array[Image] = []
	var shown: int = view.frames_shown
	for i in 10:
		await process_frame
		var img: Image = view.frame_image()
		if img != null:
			images.append(img.duplicate())
	await tap(KEY_E)
	var start := Time.get_ticks_msec()
	while Time.get_ticks_msec() - start < 1200:
		await process_frame
		if view.frames_shown != shown and view.frame_image() != null:
			shown = view.frames_shown
			images.append(view.frame_image().duplicate())
	var dir := out.path_join("snap")
	DirAccess.make_dir_recursive_absolute(dir)
	for i in images.size():
		images[i].save_png(dir.path_join("%04d.png" % i))
	say("SNAP %d frames in %s" % [images.size(), dir])


func timing() -> void:
	say("TIMING start (%.0f s, locked)" % timing_s)
	var start := Time.get_ticks_msec()
	var n := 0
	while Time.get_ticks_msec() - start < timing_s * 1000.0:
		await frames(180)
		n += 1
		if n % 2 == 0:
			await tap(KEY_E)
	state("TIMING end")


## The old fixed view of the same world, as it opens (APP-LOCKED-ORTHO-2's reference): the
## renderer's core-only switch off, the free camera off, today's framing.
func fixed_reference() -> void:
	view.renderer.set_core_only(false)
	view.set_free_camera(false)
	view.reset_framing()
	# The world runs while the fixed view warms (a paused world may hand over no new frame).
	main.session.resume()
	var shown: int = view.frames_shown
	var got: bool = await until(func(): return not view.frame_free and view.frames_shown > shown + 30, 180.0)
	main.session.pause()
	check(got, "the fixed view drew the reference")
	await settle()
	state("FIXED")
	if got:
		await still("fixed-reference")
