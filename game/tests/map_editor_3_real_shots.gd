extends SceneTree
## MAP-3-SHOTS: Map Editor checkpoint 3 on the real session and renderer, driven through the
## editor's own code (no input events from the desktop): Generate, Add water, run the water;
## a Raise stroke on a slope at a lake's edge with live brush water, recorded; Undo; the same
## stroke with the brush water faded, recorded from the same camera; a paint stroke; a den,
## hand-placed animals (one refused); Undo and Redo of the last placement; Fill around; the
## top-down view (relief, heatmap) and the Checks tab.
## Needs a renderer, so it runs on a private display (never on Wrysk's screen):
##   CUBARIUM_GODOT_GPU=1 scripts/hidden.sh godot --path game --resolution 1920x1080 \
##       --script res://tests/map_editor_3_real_shots.gd -- --out DIR [--size w512] [--seed 1]
## `--fake` runs the same steps against the editor's fake session (no extension, headless): a
## logic smoke only; the cursor there is a double at fixed cells.
## Writes DIR/<still>.png, DIR/stills.json, DIR/stroke-live.mp4 and DIR/stroke-fade.mp4 (each
## the same wall-clock length from the same camera; x264 yuv444p crf 12; the job script stacks
## them side by side) and maps under DIR/maps. Every wait is bounded and generous (a shared
## GPU may be slow): none fails under 120 s.

const OS_MOUSE_PARK := Vector2(1916, 1076)
const LEFT := 1
## Where the scans may look: clear of the panel (x ≥ 1196) and the bottom bar.
const OPEN := Rect2(120, 120, 1040, 780)
const RUN_SPEED_INDEX := 2       # 1× water speed
const RUN_BEFORE_S := 20.0       # the lake runs this long before the first stroke
const AIM_ZOOM := 72.0           # voxels: the eye's distance over the shore
const AIM_PITCH := 30.0          # degrees over the horizon
const SHORE_UP := 3              # a shore top is at most this many voxels over the lake level
const UPHILL := 3                # and has a top at least this much higher within RIM_STEPS
const RIM_STEPS := 3
const PATH_POINTS := 5
## The two recordings' timeline (wall seconds): before the press, the stroke, after the release.
const PRE_S := 2.0
const STROKE_S := 10.0
const POST_S := 8.0
const VIDEO_FPS := 30
const PAINT_S := 3.0
const ANIMALS := 3
const CHECKS_WAIT_S := 900.0

class MissingMethods extends RefCounted:
	func query(_name: String, _args) -> Dictionary:
		return preload("res://tests/map_session_fake.gd").new().query("presets", null)

## The fake smoke's cursor: the brush and the hand tools read free_pick().
class PickView extends RefCounted:
	var pick := {}
	var tool = null
	var focus = null
	func free_pick() -> Dictionary:
		return pick.duplicate()
	func set_focus(p: Vector3) -> void:
		focus = p

var main
var editor
var view
var cursor: PickView
var out := ""
var size := "w512"
var seed := "1"
var fake := false
var failures := 0
var stills := []
var _ff := {}
var _ff_format := "rgba"
var _video_ms0 := 0
var _frames_written := 0
var _frames_total := 0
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


func tick() -> int:
	return int(water().get("tick", 0))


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
	if not fake:
		await RenderingServer.frame_post_draw
		image = root.get_texture().get_image()
		image.save_png(path)
	stills.append({"name": name, "caption": caption, "tick": tick()})
	_write_json("stills.json", stills)
	print("SHOT %s %s · %s · status=%s" % [path, image.get_size() if image else "-", caption,
		editor.status_label.text.replace("\n", " | ")])


func _write_json(name: String, v) -> void:
	var f := FileAccess.open(out.path_join(name), FileAccess.WRITE)
	f.store_string(JSON.stringify(v, " "))
	f.close()


## Wait for every map_edit of `op` to be answered (bounded).
func answered(op: String, timeout_s := 120.0) -> bool:
	return await until(func(): editor.refresh(); return not editor.edit_tickets.values().has(op), timeout_s)


# --- picks -----------------------------------------------------------------------------------

## Put the view's pointer at screen point `p` and return the pick read there ({} when none
## arrives in time). The fake smoke sets the cursor double to `fake_cell` instead.
func point(p: Vector2, timeout_s := 120.0, fake_cell := Vector3i(64, 20, 64)) -> Dictionary:
	if fake:
		cursor.pick = {"cell": fake_cell, "face": 1, "sky": false, "kind": 1}
		return cursor.pick.duplicate()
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


## Shore tops: at most SHORE_UP over the lake level, a submerged top (at or under the lake
## level) within two grid steps, and a top UPHILL higher within RIM_STEPS: a slope at a
## lake's edge. Nearest `centre` first.
func shore(found: Dictionary, centre: Vector2, lake_y: int) -> Array:
	var hits := []
	for k in found:
		var e: Dictionary = found[k]
		var y: int = e["cell"].y
		if y <= lake_y or y > lake_y + SHORE_UP:
			continue
		var wet := false
		var high := false
		for dj in range(-RIM_STEPS, RIM_STEPS + 1):
			for di in range(-RIM_STEPS, RIM_STEPS + 1):
				var n = found.get(k + Vector2i(di, dj))
				if n == null:
					continue
				if absi(di) <= 2 and absi(dj) <= 2 and n["cell"].y <= lake_y:
					wet = true
				if n["cell"].y >= y + UPHILL:
					high = true
		if wet and high:
			hits.append(e)
	hits.sort_custom(func(a, b): return a["p"].distance_to(centre) < b["p"].distance_to(centre))
	return hits


func aim_at(cell: Vector3i) -> Vector2:
	var p := Vector3(cell) + Vector3(0.5, 0.5, 0.5)
	view.set_focus(p)
	var camera: Dictionary = view.renderer.free_camera()
	var zoom := float(camera.get("zoom", AIM_ZOOM))
	if zoom > 0.0:
		view.renderer.free_zoom(AIM_ZOOM / zoom)
	view.renderer.free_orbit(0.0, AIM_PITCH - float(camera.get("pitch", AIM_PITCH)))
	var zoomed := func() -> bool:
		var c: Dictionary = view.renderer.free_camera()
		return absf(float(c.get("zoom", 0.0)) - AIM_ZOOM) < 1.0 and absf(float(c.get("pitch", 0.0)) - AIM_PITCH) < 1.0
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


# --- recordings (wall-clock keyed: both strokes the same length) ------------------------------

func _start_video(name: String, seconds: float) -> void:
	if fake:
		return
	var path := out.path_join(name)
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
	_video_ms0 = Time.get_ticks_msec()
	_frames_written = 0
	_frames_total = int(seconds * VIDEO_FPS)
	_recording = true
	RenderingServer.frame_post_draw.connect(_post_draw)
	say("video -> %s (%s %dx%d, %d fps, %.0f s wall, from tick %d)" % [path, _ff_format, s.x, s.y, VIDEO_FPS,
		seconds, tick()])


func _post_draw() -> void:
	if not _recording or _ff.is_empty():
		return
	var due := mini(int((Time.get_ticks_msec() - _video_ms0) * VIDEO_FPS / 1000.0) + 1, _frames_total)
	if due <= _frames_written:
		return
	var img := root.get_texture().get_image()
	if (_ff_format == "rgba") != (img.get_format() == Image.FORMAT_RGBA8):
		img.convert(Image.FORMAT_RGBA8 if _ff_format == "rgba" else Image.FORMAT_RGB8)
	var data := img.get_data()
	var io: FileAccess = _ff["stdio"]
	while _frames_written < due:
		io.store_buffer(data)
		_frames_written += 1


func _stop_video() -> void:
	if _ff.is_empty():
		return
	# Pad to the full length with the last frame drawn (a slow last frame must not shorten it).
	if _recording and _frames_written < _frames_total:
		var img := root.get_texture().get_image()
		if (_ff_format == "rgba") != (img.get_format() == Image.FORMAT_RGBA8):
			img.convert(Image.FORMAT_RGBA8 if _ff_format == "rgba" else Image.FORMAT_RGB8)
		var io0: FileAccess = _ff["stdio"]
		while _frames_written < _frames_total:
			io0.store_buffer(img.get_data())
			_frames_written += 1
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


## Where the pointer is `t` seconds into a stroke along `path` (screen points, evenly timed).
static func along(path: Array, t: float, length_s: float) -> Vector2:
	if path.size() == 1:
		return path[0]
	var u := clampf(t / length_s, 0.0, 1.0) * float(path.size() - 1)
	var i := mini(int(floor(u)), path.size() - 2)
	return (path[i] as Vector2).lerp(path[i + 1], u - float(i))


## A held brush stroke along `path` for `length_s` wall seconds, recorded as `video` (with
## PRE_S before and POST_S after) when given. Returns {steps, ticks, wall_s}.
func stroke(tool: String, path: Array, fake_cells: Array, length_s: float, video := "") -> Dictionary:
	editor.show_tab("Terrain")
	editor.arm(tool)
	check(editor.armed_tool == tool, "%s is armed" % tool)
	if video != "":
		_start_video(video, PRE_S + length_s + POST_S)
		await wait_s(PRE_S)
	await point(path[0], 120.0, fake_cells[0])
	var t0 := tick()
	var ms0 := Time.get_ticks_msec()
	press(true)
	while Time.get_ticks_msec() - ms0 < int(length_s * 1000.0):
		var t := (Time.get_ticks_msec() - ms0) / 1000.0
		if fake:
			cursor.pick = {"cell": fake_cells[mini(int(t / length_s * fake_cells.size()), fake_cells.size() - 1)],
				"face": 1, "sky": false}
			await wait_s(0.1)
		else:
			view._mouse = along(path, t, length_s)
			await process_frame
	press(false)
	var steps: int = editor.brush.steps
	var done := func() -> bool:
		editor.refresh()
		return not editor.brush.in_flight() and not editor.brush._ending
	check(await until(done, 120.0), "the %s stroke's last step is answered" % tool)
	var info := {"steps": steps, "ticks": tick() - t0, "wall_s": (Time.get_ticks_msec() - ms0) / 1000.0}
	if video != "":
		var rest := PRE_S + length_s + POST_S - (Time.get_ticks_msec() - _video_ms0) / 1000.0
		await wait_s(maxf(rest, 0.0))
		_stop_video()
	editor.disarm()
	say("%s stroke: %s; undo %s; sculpt %s" % [tool, info, JSON.stringify(editor._undo_state()),
		JSON.stringify(editor._sculpt_state())])
	return info


## A hand tool's click at screen `p` (fake: `fake_cell`); waits for its edit's reply.
func click(tool: String, op: String, p: Vector2, fake_cell: Vector3i) -> Dictionary:
	editor.show_tab("Life")
	editor.arm(tool)
	check(editor.armed_tool == tool, "%s is armed" % tool)
	var d := await point(p, 120.0, fake_cell)
	editor.refresh()
	var before: int = editor.notices.size()
	press(true)
	press(false)
	check(await answered(op), "the %s edit is answered" % op)
	editor.disarm()
	var refused: bool = editor.notices.size() > before
	say("%s at %s (%s): %s%s" % [tool, p, d.get("cell"), editor.status_label.text.replace("\n", " | "),
		" (refused)" if refused else ""])
	return {"refused": refused, "cell": d.get("cell"), "text": editor.status_label.text.replace("\n", " ")}


func life_rows_shot(name: String, caption: String) -> void:
	editor.show_tab("Life")
	editor.entry_kind_choice.index = 0
	editor._entries_key = ""
	editor.refresh()
	var scroll: ScrollContainer = editor.pages["Life"].get_child(0)
	await process_frame
	scroll.scroll_vertical = 100000
	await settle()
	await shot(name, caption)
	scroll.scroll_vertical = 0


func all_entry_ids() -> Array:
	var ids := []
	var offset := 0
	while true:
		var got: Dictionary = editor.session.map_life_entries({"offset": offset, "limit": 1000})
		var page: Array = got.get("entries", [])
		for e in page:
			ids.append(int(e.get("id", -1)))
		offset += page.size()
		if page.is_empty() or offset >= int(got.get("total", 0)):
			break
	return ids


# --- the drive -------------------------------------------------------------------------------

func run() -> void:
	if out == "":
		quit(2)
		return
	DirAccess.make_dir_recursive_absolute(out.path_join("maps"))
	root.size = Vector2i(1920, 1080)
	if fake:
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

	# 1. Generate, Add water, run the water.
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
	editor.add_water()
	check(await until(func(): editor.refresh(); return not editor._working(), 1800.0), "Add water finishes")
	check(editor._wet(), "the map is wet after Add water (%s)" % editor.status_label.text)
	if not editor._wet():
		await finish()
		return
	if fake:
		# The fake's cursor double, after Generate has framed the (stub) view.
		cursor = PickView.new()
		editor.view = cursor
		editor.brush.picker = cursor
	var inputs = water().get("inputs")
	var lake_y := int(inputs.get("lake_level_y", 0)) if inputs is Dictionary and inputs.get("lake_level_y") != null else 0
	editor.speed_choice.index = RUN_SPEED_INDEX
	if not water().get("running", false):
		editor.toggle_run()
	check(await until(func(): return water().get("running", false), 120.0), "the water runs")
	await wait_s(RUN_BEFORE_S if not fake else 0.5)
	say("lake level %d; water %s; brush water %s" % [lake_y, JSON.stringify(water().get("books", {})),
		editor._sculpt_state().get("brush_water")])
	check(str(editor._sculpt_state().get("brush_water", "")) == "live", "brush water starts live (%s)" %
		editor._sculpt_state().get("brush_water"))

	# 2. Find a slope at a lake's edge from the picks; aim at it.
	var path := []
	var fake_path := [Vector3i(100, 20, 100), Vector3i(104, 20, 101), Vector3i(108, 20, 103)]
	var dry := []      # dry tops for paint and Life
	var wet := []      # submerged tops for the refused placement
	if not fake:
		var centre: Vector2 = view.world_screen(view.free_focus()) if view.free_focus() != null else OPEN.get_center()
		if not OPEN.has_point(centre):
			centre = OPEN.get_center()
		var target := {}
		for attempt in 3:
			var coarse := await scan(Rect2(centre - Vector2(420, 300), Vector2(840, 600)).intersection(OPEN), 40.0)
			var hits := shore(coarse, centre, lake_y)
			say("shore tops (coarse, attempt %d): %d" % [attempt + 1, hits.size()])
			if not hits.is_empty():
				target = hits[0]
				break
			view.renderer.free_zoom(2.0)
			await settle()
		check(not target.is_empty(), "a slope at a lake's edge is found from the picks (%s)" % [target])
		if target.is_empty():
			await finish()
			return
		var s := await aim_at(target["cell"])
		var fine := await scan(Rect2(s - Vector2(300, 220), Vector2(600, 440)).intersection(OPEN), 20.0)
		var near := shore(fine, s, lake_y)
		say("shore tops (fine): %d" % near.size())
		if near.is_empty():
			near = [{"p": s, "cell": target["cell"]}]
		# The stroke: the nearest shore tops, in screen-x order, no two closer than 30 px.
		for e in near:
			if path.size() >= PATH_POINTS:
				break
			if path.all(func(q): return (q as Vector2).distance_to(e["p"]) >= 30.0):
				path.append(e["p"])
		path.sort_custom(func(a, b): return a.x < b.x)
		for k in fine:
			var e: Dictionary = fine[k]
			if e["cell"].y > lake_y + 1 and path.all(func(q): return (q as Vector2).distance_to(e["p"]) >= 80.0):
				dry.append(e)
			elif e["cell"].y <= lake_y - 1:
				wet.append(e)
		dry.sort_custom(func(a, b): return a["p"].distance_to(s) < b["p"].distance_to(s))
		wet.sort_custom(func(a, b): return a["cell"].y < b["cell"].y)
		say("stroke path %s; %d dry tops, %d submerged tops" % [path, dry.size(), wet.size()])
	else:
		path = [OPEN.get_center()]
	var camera0: Dictionary = view.renderer.free_camera() if not fake else {}

	# 3. Live stroke, recorded.
	await shot("a1-live-before", "Live water · before · tick %d · lake level %d" % [tick(), lake_y])
	var live := await stroke("Raise", path, fake_path, STROKE_S, "stroke-live.mp4")
	await settle()
	await shot("a2-live-after", "Live water · Raise %d steps · %s" % [live["steps"], editor.undo_note.text])
	# Undo: sent, then done.
	check(bool(editor._undo_state().get("can_undo", false)), "the live stroke can be undone (%s)" % editor._undo_state())
	editor.undo()
	await shot("a3-undo-sent", "Undo sent · %s" % editor.undo_note.text)
	check(await answered("undo"), "the undo is answered")
	check(await until(func(): editor.refresh(); return not editor._undo_state().get("working", false), 600.0), "the undo finishes")
	await settle()
	await shot("a4-undo-done", "Undo done · %s · %s" % [editor.status_label.text.replace("\n", " "), editor.undo_note.text])
	# Faded stroke: the same path, the same camera.
	editor.edit({"op": "brush_water", "mode": "fade"})
	check(await answered("brush_water"), "the brush-water switch is answered")
	check(str(editor._sculpt_state().get("brush_water", "")) == "fade", "brush water is fade (%s)" % editor._sculpt_state().get("brush_water"))
	if not fake:
		var camera1: Dictionary = view.renderer.free_camera()
		check(JSON.stringify(camera1) == JSON.stringify(camera0), "the camera is the same for both strokes (%s vs %s)" % [camera0, camera1])
	var faded := await stroke("Raise", path, fake_path, STROKE_S, "stroke-fade.mp4")
	await settle()
	await shot("a5-fade-after", "Faded water · Raise %d steps · faded %s m³" % [faded["steps"],
		editor._num(editor._sculpt_state().get("faded_m3", 0.0))])
	editor.show_tab("Water")
	await settle()
	await shot("a6-fade-water-tab", "Water tab after the fade · %s · %s" % [editor.water_stage_label.text,
		editor.rebuild_note.text if editor.rebuild_note.visible else "no Rebuild prompt"])
	say("strokes: live %s, fade %s" % [live, faded])
	editor.edit({"op": "brush_water", "mode": "live"})
	check(await answered("brush_water"), "brush water back to live")

	# 4. Paint.
	editor.show_tab("Terrain")
	editor.material_choice.index = editor.MATERIALS.find("rock")
	var paint_at: Vector2 = dry[0]["p"] if not dry.is_empty() else (path[0] as Vector2) + Vector2(0, -120)
	var paint_path := [paint_at, paint_at + Vector2(80, 0)]
	var painted := await stroke("Paint", paint_path, [Vector3i(70, 20, 80)], PAINT_S)
	await settle()
	await shot("b1-paint", "Paint · %s · %d steps" % [editor.MATERIALS[editor.material_choice.index].capitalize(), painted["steps"]])

	# 5. Life: a den, animals by hand, one refused.
	editor.show_tab("Life")
	editor.refresh()
	var spots := dry.filter(func(e): return (e["p"] as Vector2).distance_to(paint_at) >= 120.0)
	var spot := func(i: int) -> Vector2:
		return spots[(i * 3) % spots.size()]["p"] if not spots.is_empty() else OPEN.get_center() + Vector2(60 * i, 0)
	var den := await click("Den", "life_den", spot.call(0), Vector3i(160, 18, 170))
	await life_rows_shot("c1-den", "Den · %s" % den["text"])
	var animals: Array = editor.picker_rows.filter(func(r): return r["kind"] == "animal" and not r["pack"])
	say("animal rows %s" % [animals.map(func(r): return r["display"])])
	for i in mini(ANIMALS, animals.size()):
		editor.picker_choice.index = editor.picker_rows.find(animals[i])
		var r := await click("Place", "life_place", spot.call(i + 1), Vector3i(120 + 6 * i, 18, 140))
		check(not r["refused"], "%s is placed (%s)" % [animals[i]["display"], r["text"]])
		await life_rows_shot("c%d-place-%d" % [i + 2, i + 1], "Placed %s · %s" % [animals[i]["display"], r["text"]])
	say("hand entries %s" % [all_entry_ids()])
	# A refused placement: an animal, then a plant, on a submerged top; then a plant on a steep top.
	var tries := []
	var plants: Array = editor.picker_rows.filter(func(r): return r["kind"] == "plant")
	if not wet.is_empty() and not animals.is_empty():
		tries.append([animals[0], wet[0]["p"]])
	if not wet.is_empty() and not plants.is_empty():
		tries.append([plants[0], wet[0]["p"]])
	if not plants.is_empty():
		tries.append([plants[-1], path[0]])
	if fake:
		tries = [[animals[0], OPEN.get_center()]]
	var refusal := {}
	for t in tries:
		if fake:
			editor.session.fail_next = "life_place"
		editor.picker_choice.index = editor.picker_rows.find(t[0])
		var r := await click("Place", "life_place", t[1], Vector3i(170, 30, 170))
		if r["refused"]:
			refusal = r
			refusal["display"] = t[0]["display"]
			break
	check(not refusal.is_empty(), "a placement is refused (%s)" % [refusal])
	await life_rows_shot("c5-refused", "Refused %s · %s" % [refusal.get("display", "-"), refusal.get("text", "none refused")])
	editor.show_tab("Checks")
	await settle()
	var rows: Array = editor.checks.get("rows", []) if editor.checks.get("rows") is Array else []
	say("rows after placements %s" % JSON.stringify(rows))
	await shot("c6-refused-checks", "Checks after placing · %d rows · %d errors" % [rows.size(), editor.check_errors()])

	# 6. Undo and redo the last placement (before Fill around, which would be the last edit).
	var before_undo := all_entry_ids()
	await life_rows_shot("e1-before-undo", "Before undo · %d entries · %s" % [before_undo.size(), editor.undo_note.text])
	editor.undo()
	check(await answered("undo"), "the placement undo is answered")
	var after_undo := all_entry_ids()
	check(after_undo.size() == before_undo.size() - 1 and not after_undo.has(before_undo.max()),
		"the undo removes the last placement (%s -> %s)" % [before_undo, after_undo])
	await life_rows_shot("e2-after-undo", "After undo · %d entries · %s" % [after_undo.size(), editor.status_label.text.replace("\n", " ")])
	editor.redo()
	check(await answered("redo"), "the placement redo is answered")
	var after_redo := all_entry_ids()
	check(after_redo.size() == before_undo.size(), "the redo restores it (%s)" % [after_redo])
	await life_rows_shot("e3-after-redo", "After redo · %d entries · %s" % [after_redo.size(), editor.status_label.text.replace("\n", " ")])

	# 7. Fill around: mid-progress and after, the hand-placed entries kept.
	editor.show_tab("Life")
	var hand := all_entry_ids()
	asked = Time.get_ticks_msec()
	editor.fill_around()
	check(editor.operation == "fill", "Fill around starts (%s)" % editor.status_label.text)
	await until(func(): editor.refresh(); return not editor._working() or float(editor.state.get("progress", 0.0)) >= 0.2, 600.0)
	if editor._working():
		await shot("d1-fill-progress", "Filling around · %s · %.0f%%" % [editor.status_label.text.replace("\n", " "),
			100.0 * float(editor.state.get("progress", 0.0))])
	else:
		await shot("d1-fill-progress", "Fill around finished before mid-progress")
	check(await until(func(): editor.refresh(); return not editor._working(), 1800.0), "Fill around finishes")
	say("fill %d ms; %s; life %s" % [Time.get_ticks_msec() - asked, editor.status_label.text, JSON.stringify(editor._life_state())])
	var filled := all_entry_ids()
	var kept := hand.filter(func(i): return filled.has(i))
	check(kept.size() == hand.size() and filled.size() > hand.size(), "Fill around keeps the %d hand entries (%d kept) and adds more (%d now)" %
		[hand.size(), kept.size(), filled.size()])
	await life_rows_shot("d2-fill-done", "Filled · %d entries · hand %d of %d kept · %s" % [filled.size(), kept.size(),
		hand.size(), editor.status_label.text.replace("\n", " ")])

	# 8. The top-down view: relief, heatmap; the Checks tab.
	editor.show_tab("Terrain")
	editor.topdown_ms = 0
	editor.topdown_box.button_pressed = true
	check(await until(func(): editor.refresh(); return editor.topdown_image != null, 120.0), "the top-down picture arrives")
	await settle()
	await shot("f1-topdown-relief", editor.topdown_note.text)
	editor.heatmap_box.button_pressed = true
	await settle()
	await shot("f2-topdown-heatmap", "Heatmap · " + editor.topdown_note.text)
	editor.heatmap_box.button_pressed = false
	editor.topdown_box.button_pressed = false
	editor.show_tab("Checks")
	editor.checks_run_id = -1
	editor.run_checks()
	check(await until(func(): editor.refresh(); return editor.checks_run_id >= 0, 120.0), "Run checks is answered")
	var want_run: int = editor.checks_run_id
	var ours := func() -> bool:
		editor.refresh()
		var b = editor.checks.get("background", {})
		return b is Dictionary and editor._int(b.get("run", -1)) == want_run and str(b.get("state", "")) in ["done", "failed", "cancelled"]
	check(await until(ours, CHECKS_WAIT_S), "background checks run %d ends (%s)" % [want_run, editor.checks.get("background")])
	await settle()
	rows = editor.checks.get("rows", []) if editor.checks.get("rows") is Array else []
	say("checks %s" % JSON.stringify(editor.checks))
	await shot("f3-checks-rows", "%d rows · %d errors · %s" % [rows.size(), editor.check_errors(), editor.checks_label.text])
	await finish()


func finish() -> void:
	_stop_video()
	_write_json("stills.json", stills)
	print("MAP EDITOR 3 REAL SHOTS %s (%d failures)" % ["OK" if failures == 0 else "FAILED", failures])
	if main != null:
		main.queue_free()
	else:
		editor.queue_free()
		view.queue_free()
	await process_frame
	quit(0 if failures == 0 else 1)
