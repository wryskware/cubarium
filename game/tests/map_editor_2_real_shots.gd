extends SceneTree
## MAP-2-SHOTS: Map Editor checkpoint 2 on the real session and renderer, driven without input
## events from the desktop: Generate, Add water, the hose poured into a dry hollow found from the
## free camera's picks, a spring with aquifer supply counting down, Populate, and the checks.
## Needs a renderer, so it runs on a private display (never on Wrysk's screen):
##   CUBARIUM_GODOT_GPU=1 scripts/hidden.sh godot --path game --resolution 1920x1080 \
##       --script res://tests/map_editor_2_real_shots.gd -- --out DIR [--size w512] [--seed 1]
## `--fake` runs the same steps against the editor's fake session (no extension, headless): a
## logic smoke only; the hose and spring go in as direct edits at a fixed cell there.
## Writes DIR/<still>.png, DIR/stills.json (each still's caption for the sheets),
## DIR/map-editor-2-hose.mp4 (tick-keyed, x264 yuv444p crf 12) and maps under DIR/maps.
## Every wait is bounded and generous (a shared GPU may be slow): none fails under 120 s.

const TICK_HZ := 20.0
const OS_MOUSE_PARK := Vector2(1916, 1076)
const LEFT := 1
## Where the scans may look: clear of the panel (x ≥ 1196) and the bottom bar.
const OPEN := Rect2(120, 120, 1040, 780)
const HOSE_SCALE_INDEX := 4      # 4× the session's hose_m3_s
const RUN_SPEED_INDEX := 4       # 4× water speed
const POUR_M3 := 20.0            # about a 20 × 20 voxel pool, 3 voxels deep at 0.25 m voxels
const POUR_WALL_S := 300.0
const AFTER_POUR_S := 30.0
const AIM_ZOOM := 110.0          # voxels: the eye's distance over the hollow
const SPRING_RUN_S := 60.0
const PICTURE_SPRING_RATE := "0.05"  # used only when the map's own spring rate is 0
const VIDEO_FPS := 30
const VIDEO_RATE := 4.0          # sim seconds per video second
const VIDEO_MAX_S := 90.0

class MissingMethods extends RefCounted:
	func query(_name: String, _args) -> Dictionary:
		return preload("res://tests/map_session_fake.gd").new().query("presets", null)

var main
var editor
var view
var out := ""
var size := "w512"
var seed := "1"
var fake := false
var failures := 0
var stills := []
var _ff := {}
var _ff_format := "rgba"
var _video_start_tick := -1
var _frames_written := 0
var _recording := false


func _initialize() -> void:
	var args := OS.get_cmdline_user_args()
	for k in ["--out", "--size", "--seed"]:
		var at := args.find(k)
		if at >= 0 and at + 1 < args.size():
			match k:
				"--out": out = args[at + 1]
				"--size": size = args[at + 1]
				"--seed": seed = args[at + 1]
	fake = args.has("--fake")
	run.call_deferred()


func check(ok: bool, what: String) -> void:
	print(("PASS " if ok else "FAIL ") + what)
	if not ok:
		failures += 1


func say(text: String) -> void:
	print("DRIVE ", text)


func until(condition: Callable, timeout_s: float) -> bool:
	var end := Time.get_ticks_msec() + int(timeout_s * 1000.0)
	while not condition.call():
		if Time.get_ticks_msec() >= end:
			return false
		await process_frame
	return true


func wait_s(seconds: float) -> void:
	var end := Time.get_ticks_msec() + int(seconds * 1000.0)
	while Time.get_ticks_msec() < end:
		await process_frame


func water() -> Dictionary:
	editor.refresh()
	return editor._water_state()


func books() -> Dictionary:
	var b = water().get("books", {})
	return b if b is Dictionary else {}


func tick() -> int:
	return int(water().get("tick", 0))


## A few quiet process frames so the drawn frame has landed (bounded).
func settle() -> void:
	if fake:
		await wait_s(0.2)
		return
	var last: int = view.frames_shown
	var quiet := 0
	var end := Time.get_ticks_msec() + 120000
	while quiet < 8 and Time.get_ticks_msec() < end:
		await process_frame
		if view.frames_shown == last:
			quiet += 1
		else:
			quiet = 0
			last = view.frames_shown


func shot(name: String, caption: String) -> void:
	editor.refresh()
	for frame in 4:
		await process_frame
	var path := out.path_join(name + ".png")
	var image: Image = null
	if not fake:  # a headless fake smoke has no drawn frames
		await RenderingServer.frame_post_draw
		image = root.get_texture().get_image()
		image.save_png(path)
	stills.append({"name": name, "caption": caption, "tick": tick()})
	_write_json("stills.json", stills)
	print("SHOT %s %s · %s · badge=%s panel=%s status=%s" % [path, image.get_size() if image else "-", caption,
		editor.notice_badge.visible, editor.panel.visible, editor.status_label.text.replace("\n", " | ")])


func _write_json(name: String, v) -> void:
	var f := FileAccess.open(out.path_join(name), FileAccess.WRITE)
	f.store_string(JSON.stringify(v, " "))
	f.close()


# --- picks -----------------------------------------------------------------------------------

## Put the view's pointer at screen point `p` (the view feeds it to the renderer every frame) and
## return the pick read there, or {} when none arrives in time.
func point(p: Vector2, timeout_s := 120.0) -> Dictionary:
	if fake:
		return {}
	view._mouse = p
	var want: Vector2 = view._screen_to_picture(p)
	var got := {}
	var arrived := func() -> bool:
		var d: Dictionary = view.free_pick()
		if d.has("at") and Vector2(d["at"]) == want:
			got.merge(d, true)
			return true
		return false
	var ok: bool = await until(arrived, timeout_s)
	return got if ok else {}


## Terrain tops (face +y, kind terrain) on a screen grid; key = grid index, value = {p, cell}.
func scan(region: Rect2, step: float) -> Dictionary:
	var found := {}
	var misses := 0
	var nx := int(region.size.x / step) + 1
	var ny := int(region.size.y / step) + 1
	for j in ny:
		for i in nx:
			var p := region.position + Vector2(i, j) * step
			if not OPEN.has_point(p):
				continue
			var d := await point(p, 120.0 if found.is_empty() and misses == 0 else 30.0)
			if d.is_empty():
				misses += 1
				if misses >= 3 and found.is_empty():
					say("scan: no picks arrive; giving up at %s" % [p])
					return found
				continue
			if d.get("sky", true) or not d.has("cell") or int(d.get("face", -1)) != 1 or int(d.get("kind", 0)) != 1:
				continue
			found[Vector2i(i, j)] = {"p": p, "cell": d["cell"]}
	say("scan %s step %d: %d terrain tops" % [region, int(step), found.size()])
	return found


## The dry hollow nearest `centre`: a grid local minimum below its highest neighbour by ≥ 2
## voxels and above the lake level; else the lowest dry top nearest the centre.
func hollow(found: Dictionary, centre: Vector2, lake_y) -> Dictionary:
	var best := {}
	var best_d := INF
	var lowest := {}
	for k in found:
		var e: Dictionary = found[k]
		var y: int = e["cell"].y
		if lake_y != null and y <= int(lake_y) + 1:
			continue
		var low := true
		var high := y
		var neighbours := 0
		for dj in [-1, 0, 1]:
			for di in [-1, 0, 1]:
				if di == 0 and dj == 0:
					continue
				var n = found.get(k + Vector2i(di, dj))
				if n == null:
					continue
				neighbours += 1
				low = low and y <= n["cell"].y
				high = maxi(high, n["cell"].y)
		var dist: float = e["p"].distance_to(centre)
		if neighbours >= 5 and low and high - y >= 2 and dist < best_d:
			best = e.duplicate()
			best["depth"] = high - y
			best_d = dist
		if lowest.is_empty() or y < lowest["cell"].y or (y == lowest["cell"].y and dist < lowest["p"].distance_to(centre)):
			lowest = e.duplicate()
			lowest["depth"] = 0
	say("hollow: %s (fallback lowest %s)" % [best, lowest])
	return best if not best.is_empty() else lowest


## Fly the camera to `cell` at AIM_ZOOM and return where the cell now is on screen.
func aim_at(cell: Vector3i) -> Vector2:
	var p := Vector3(cell) + Vector3(0.5, 0.5, 0.5)
	view.set_focus(p)
	var camera: Dictionary = view.renderer.free_camera()
	var zoom := float(camera.get("zoom", AIM_ZOOM))
	if zoom > 0.0:
		view.renderer.free_zoom(AIM_ZOOM / zoom)
	var zoomed := func() -> bool:
		var c: Dictionary = view.renderer.free_camera()
		return absf(float(c.get("zoom", 0.0)) - AIM_ZOOM) < 1.0
	await until(zoomed, 120.0)
	await settle()
	var s: Vector2 = view.world_screen(p)
	say("aimed at %s: camera %s, on screen %s" % [cell, view.renderer.free_camera(), s])
	return s


func press(on: bool) -> void:
	var ev := InputEventMouseButton.new()
	ev.button_index = LEFT
	ev.pressed = on
	check(editor.tool_input(ev), "the armed %s takes the left button (%s)" % [editor.armed_tool, "press" if on else "release"])


# --- the hose video ------------------------------------------------------------------------

func _start_video() -> void:
	if fake:
		return
	var path := out.path_join("map-editor-2-hose.mp4")
	var img := root.get_texture().get_image()
	var s := img.get_size()
	_ff_format = "rgba" if img.get_format() == Image.FORMAT_RGBA8 else "rgb24"
	var args := PackedStringArray(["-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", _ff_format,
		"-s", "%dx%d" % [s.x, s.y], "-r", str(VIDEO_FPS), "-i", "-",
		"-c:v", "libx264", "-preset", "medium", "-crf", "12", "-pix_fmt", "yuv444p", path])
	_ff = OS.execute_with_pipe("ffmpeg", args)
	if _ff.is_empty():
		say("video: ffmpeg did not start")
		return
	_video_start_tick = tick()
	_frames_written = 0
	_recording = true
	RenderingServer.frame_post_draw.connect(_post_draw)
	say("video -> %s (%s %dx%d, %d fps, %.0fx sim, from tick %d)" % [path, _ff_format, s.x, s.y, VIDEO_FPS,
		VIDEO_RATE, _video_start_tick])


func _post_draw() -> void:
	if not _recording or _ff.is_empty():
		return
	var per := VIDEO_RATE * TICK_HZ / float(VIDEO_FPS)
	var due := int(floor((tick() - _video_start_tick) / per)) + 1
	var total := int(VIDEO_MAX_S * VIDEO_FPS)
	if due <= _frames_written or _frames_written >= total:
		return
	var img := root.get_texture().get_image()
	if (_ff_format == "rgba") != (img.get_format() == Image.FORMAT_RGBA8):
		img.convert(Image.FORMAT_RGBA8 if _ff_format == "rgba" else Image.FORMAT_RGB8)
	var data := img.get_data()
	var io: FileAccess = _ff["stdio"]
	while _frames_written < due and _frames_written < total:
		io.store_buffer(data)
		_frames_written += 1


func _stop_video() -> void:
	if _ff.is_empty():
		return
	_recording = false
	if RenderingServer.frame_post_draw.is_connected(_post_draw):
		RenderingServer.frame_post_draw.disconnect(_post_draw)
	var io: FileAccess = _ff["stdio"]
	io.close()
	var pid := int(_ff["pid"])
	var end := Time.get_ticks_msec() + 120000
	while OS.is_process_running(pid) and Time.get_ticks_msec() < end:
		OS.delay_msec(100)
	say("video: %d frames (%.1f s), ffmpeg %s" % [_frames_written, _frames_written / float(VIDEO_FPS),
		"done" if not OS.is_process_running(pid) else "STILL RUNNING"])
	_ff = {}


# --- the drive -------------------------------------------------------------------------------

func run() -> void:
	if out == "":
		quit(2)
		return
	DirAccess.make_dir_recursive_absolute(out.path_join("maps"))
	root.size = Vector2i(1920, 1080)
	if fake:
		# main.gd needs the extension; the fake smoke drives the editor on its own, as
		# map_editor_shots.gd does.
		editor = load("res://ui/map_editor.tscn").instantiate()
		root.add_child(editor)
		editor.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
		view = preload("res://ui/dev/world_view_stub.gd").new()
		root.add_child(view)
		view.set_process(false)
		view.visible = false
		editor.maps_root = out.path_join("maps")
		editor.setup(MissingMethods.new(), view)
		editor.open()
		await process_frame
		check(editor.using_fake, "the fake session is used")
	else:
		main = load("res://main.tscn").instantiate()
		main.settings_path = out.path_join("shell.cfg")
		main.saves_root = out.path_join("world-saves")
		main.quit_hook = func(): pass
		root.add_child(main)
		editor = main.map_editor
		view = main.world_view
		editor.maps_root = out.path_join("maps")
		await process_frame
		check(not editor.using_fake, "the real session is used")
		Input.warp_mouse(OS_MOUSE_PARK)
		await process_frame
		main.menu.buttons["map"].pressed.emit()
		await process_frame
		view._mouse = Vector2(-1, -1)

	# 1. Generate, then Add water.
	for i in editor.sizes.size():
		if editor.sizes[i]["id"] == size:
			editor.size_choice.index = i
	editor.preset_choice.index = 0
	editor.seed.text = seed
	say("preset %s" % [editor.terrains[0]])
	var shown: int = view.frames_shown if not fake else 0
	var asked := Time.get_ticks_msec()
	editor.generate()
	check(await until(func(): editor.refresh(); return not editor._working(), 1200.0), "Generate finishes")
	say("generate %d ms; %s" % [Time.get_ticks_msec() - asked, editor.status_label.text])
	if not fake:
		check(await until(func(): editor.refresh(); return view.frames_shown > shown and editor._view_ready(), 300.0),
			"the generated map is drawn")
	await settle()
	editor.show_tab("Water")
	asked = Time.get_ticks_msec()
	editor.add_water()
	check(await until(func(): editor.refresh(); return not editor._working(), 1800.0), "Add water finishes")
	check(editor._wet(), "the map is wet after Add water (%s)" % editor.status_label.text)
	say("add water %d ms; water %s" % [Time.get_ticks_msec() - asked, JSON.stringify(water())])
	await settle()
	if not editor._wet():
		await finish()
		return
	var lake_y = water().get("inputs", {}).get("lake_level_y") if water().get("inputs") is Dictionary else null

	# 2. Hose: find a dry hollow near the focus, aim at it, pour while the water runs.
	var target := {}
	var spot := Vector2(-1, -1)
	var slope := {}
	if not fake:
		var centre: Vector2 = view.world_screen(view.free_focus()) if view.free_focus() != null else Vector2(640, 540)
		if not OPEN.has_point(centre):
			centre = OPEN.get_center()
		say("focus %s on screen %s; lake level %s" % [view.free_focus(), centre, lake_y])
		var coarse := await scan(Rect2(centre - Vector2(420, 300), Vector2(840, 600)).intersection(OPEN), 40.0)
		target = hollow(coarse, centre, lake_y)
		check(not target.is_empty(), "a dry hollow is found from the picks")
		if target.is_empty():
			await finish()
			return
		var s := await aim_at(target["cell"])
		var fine := await scan(Rect2(s - Vector2(160, 160), Vector2(320, 320)), 20.0)
		var refined := hollow(fine, s, lake_y)
		if not refined.is_empty():
			target = refined
		# The spring's place: the highest top within the fine scan, uphill of the pool.
		for k in fine:
			if fine[k]["cell"].y > target["cell"].y + 1 and (slope.is_empty() or fine[k]["cell"].y > slope["cell"].y):
				slope = fine[k]
		spot = target["p"]
		var d := await point(spot)
		check(not d.is_empty() and d.get("cell") == target["cell"], "the pointer is over the hollow (%s)" % [d])
		say("hose target %s at %s, depth %s; spring spot %s" % [target["cell"], spot, target.get("depth"), slope])
	editor.hose_choice.index = HOSE_SCALE_INDEX
	editor.speed_choice.index = RUN_SPEED_INDEX
	if not water().get("running", false):
		editor.toggle_run()
	check(await until(func(): return water().get("running", false), 120.0), "the water runs")
	await settle()
	var b0 := books()
	await shot("a1-hose-before", "Before · hose %s m³/s · total %.2f m³ · tick %d" % [editor._num(editor.hose_rate()),
		float(b0.get("total_m3", 0.0)), tick()])
	if not fake:
		editor.arm("Hose")
		check(editor.armed_tool == "Hose", "the hose is armed")
		_start_video()
		press(true)
	var poured_from := float(b0.get("authored_net_m3", 0.0))
	var during := false
	var end := Time.get_ticks_msec() + int(POUR_WALL_S * 1000.0)
	while Time.get_ticks_msec() < end:
		if fake:
			editor.edit({"op": "hose", "at": [64, 20, 40], "volume_m3": 1.0, "stroke": 1})
			await wait_s(0.2)
		else:
			await process_frame
		var net := float(books().get("authored_net_m3", 0.0)) - poured_from
		if not during and net >= POUR_M3 * 0.5:
			during = true
			await shot("a2-hose-during", "Pouring · %.1f m³ poured · tick %d" % [net, tick()])
		if net >= POUR_M3:
			break
	if not fake:
		press(false)
		editor.disarm()
	var poured := float(books().get("authored_net_m3", 0.0)) - poured_from
	check(poured > 0.0, "the hose poured water (%.2f m³)" % poured)
	say("poured %.2f m³; books %s" % [poured, JSON.stringify(books())])
	if not during:
		await shot("a2-hose-during", "Pouring ended early · %.1f m³ poured · tick %d" % [poured, tick()])
	await wait_s(AFTER_POUR_S)
	await settle()
	await shot("a3-hose-after", "%.0f s after · %.1f m³ poured · tick %d" % [AFTER_POUR_S, poured, tick()])
	_stop_video()

	# 3. Spring with aquifer supply, uphill of the pool; its supply left at two times.
	editor.supply_choice.index = editor.SUPPLIES.find("aquifer")
	editor.spring_rate.text = ""
	if fake:
		editor.edit({"op": "spring", "at": [120, 14, 88], "supply": "aquifer"})
	else:
		var at: Vector2 = slope["p"] if not slope.is_empty() else spot + Vector2(-120, -60)
		var d := await point(at)
		say("spring pick at %s: %s" % [at, d])
		editor.arm("Spring")
		check(editor.armed_tool == "Spring", "the spring tool is armed")
		press(true)
		press(false)
		editor.disarm()
	check(await until(func(): return water().get("spring") is Dictionary, 120.0), "the spring is placed")
	var spring = water().get("spring")
	say("spring %s" % [JSON.stringify(spring)])
	if spring is Dictionary and float(spring.get("rate_m3_s", 0.0)) <= 0.0:
		say("the map's spring rate is 0; setting %s m³/s for the picture" % PICTURE_SPRING_RATE)
		editor.spring_rate.text = PICTURE_SPRING_RATE
		editor.set_spring_params()
		var rated := func() -> bool:
			var sp = water().get("spring")
			return sp is Dictionary and float(sp.get("rate_m3_s", 0.0)) > 0.0
		await until(rated, 120.0)
		spring = water().get("spring")
	var scroll: ScrollContainer = editor.pages["Water"].get_child(0)
	await process_frame
	scroll.ensure_control_visible(editor.spring_label)
	await settle()
	var left0 := float(spring.get("supply_left_m3", 0.0)) if spring is Dictionary else 0.0
	await shot("b1-spring-placed", "Spring placed · supply left %.3f m³ · tick %d" % [left0, tick()])
	await wait_s(SPRING_RUN_S)
	await settle()
	spring = water().get("spring")
	var left1 := float(spring.get("supply_left_m3", 0.0)) if spring is Dictionary else 0.0
	check(left1 < left0 or (spring is Dictionary and spring.get("empty", false)), "the spring's supply counts down (%.3f -> %.3f)" % [left0, left1])
	await shot("b2-spring-later", "%.0f s later · supply left %.3f m³ (%+.3f) · tick %d" % [SPRING_RUN_S, left1, left1 - left0, tick()])
	scroll.scroll_vertical = 0

	# 4. Populate: mid-progress and after (Life tab counts).
	editor.show_tab("Life")
	asked = Time.get_ticks_msec()
	editor.populate()
	var mid: bool = await until(func(): editor.refresh(); return not editor._working() or float(editor.state.get("progress", 0.0)) >= 0.2, 600.0)
	if editor._working():
		await shot("c1-populate-progress", "Populating · %s · %.0f%%" % [editor.status_label.text.replace("\n", " "),
			100.0 * float(editor.state.get("progress", 0.0))])
	else:
		say("populate finished before a mid-progress still (mid=%s)" % mid)
		await shot("c1-populate-progress", "Populate finished before mid-progress")
	check(await until(func(): editor.refresh(); return not editor._working(), 1800.0), "Populate finishes")
	say("populate %d ms; %s; life %s" % [Time.get_ticks_msec() - asked, editor.status_label.text, JSON.stringify(editor._life_state())])
	await settle()
	await shot("c2-populate-done", editor.status_label.text.replace("\n", " "))

	# 5. Checks: running, rows, and the badge with the panel hidden.
	editor.show_tab("Checks")
	editor.run_checks()
	var bg := func():
		editor.refresh()
		var b = editor.checks.get("background", {})
		return str(b.get("state", "idle")) if b is Dictionary else "idle"
	if await until(func(): return bg.call() == "running", 120.0):
		await shot("d1-checks-running", "Checks running · %s" % editor.checks_label.text)
	else:
		say("checks never seen running (state %s)" % bg.call())
		await shot("d1-checks-running", "Checks not seen running · %s" % editor.checks_label.text)
	check(await until(func(): return bg.call() in ["done", "failed", "cancelled"], 1800.0), "the background checks end (%s)" % bg.call())
	await settle()
	var rows: Array = editor.checks.get("rows", []) if editor.checks.get("rows") is Array else []
	say("checks %s" % JSON.stringify(editor.checks))
	await shot("d2-checks-rows", "%d rows · %s · %s" % [rows.size(), editor.quick_label.text, editor.checks_label.text])
	editor.toggle_panel()
	await settle()
	await shot("d3-badge", "Panel hidden · badge %s (%s) · errors %d" % ["shown" if editor.notice_badge.visible else "hidden",
		editor.notice_count.text, editor.check_errors()])
	await finish()


func finish() -> void:
	_stop_video()
	_write_json("stills.json", stills)
	print("MAP EDITOR 2 REAL SHOTS %s (%d failures)" % ["OK" if failures == 0 else "FAILED", failures])
	if main != null:
		main.queue_free()
	else:
		editor.queue_free()
		view.queue_free()
	await process_frame
	quit(0 if failures == 0 else 1)
