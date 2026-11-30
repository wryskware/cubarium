extends SceneTree
## MAP-3-SHOTS: Map Editor checkpoint 3 on the real session and renderer, driven through the
## editor's own code (no input events from the desktop): Generate, Add water, run the water;
## a Raise stroke along the lake's edge (found from the heightmap and the lake level, checked
## by the picks) with live brush water, recorded; Undo; the same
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
## Keep world picks above the tallest stage frame and left of the tabbed panel.
const OPEN := Rect2(120, 120, 1040, 650)
const RUN_SPEED_INDEX := 2       # 1× water speed
const RUN_BEFORE_S := 20.0       # the lake runs this long before the first stroke
const AIM_ZOOM := 110.0          # voxels: the eye's distance over the shore
const AIM_PITCH := 30.0          # degrees over the horizon
## The lake by the datum rule (poured.rs, hydrate): water stands in the rows under
## `lake_level_y - 1`, so a column is submerged when its top solid is at most lake_level_y - 3
## and dry when it is at least lake_level_y - 2.
const SUBMERGED_UNDER := 3
const DRY_FROM := 2
const SHORE_UP := 4              # a dry shore top is at most this many voxels over the lake level
## The brush footprint at a stroke point holds at least this share of lake columns and of dry
## columns both.
const FOOT_SHARE := 0.25
const PATH_POINTS := 5
const PATHS_TRIED := 8
const SPOT_TRIES := 40
## The two recordings' timeline (wall seconds): before the press, the stroke, after the release.
const PRE_S := 2.0
const STROKE_S := 10.0
const POST_S := 8.0
const VIDEO_FPS := 30
const PAINT_S := 3.0
const ANIMALS := 3
const CHECKS_WAIT_S := 900.0
const DEN_REACH := 2             # columns each side of the den that must be dry with headroom
const DEN_OVER_LAKE := 3         # the den's top is at least this many voxels over the lake level
const DEN_RANGE := 60            # columns round the camera's focus searched for a den spot
const DEN_CLICKS := 3            # den spots clicked at most before the drive gives up

class MissingMethods extends RefCounted:
	func query(_name: String, _args) -> Dictionary:
		return preload("res://tests/map_session_fake.gd").new().query("presets", null)

## Stands between the brush and the session, keeping every step's reply (the stroke's
## `changed` cells and `faded_m3` are read from them).
class ReplyTap extends RefCounted:
	var real
	var replies := []
	func map_edit(cmd) -> int:
		return int(real.map_edit(cmd))
	func take_reply(ticket):
		var r = real.take_reply(ticket)
		if r is Dictionary and r.get("state") == "ready" and r.get("reply") is Dictionary:
			replies.append(r["reply"])
		return r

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
var tap: ReplyTap
## The session's heightmap (map_heightmap): width, depth, top solid per column (-1 none).
var _hw := 0
var _hd := 0
var _htop := PackedByteArray()
var _lake := PackedByteArray()
var _lake_y := 0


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


# --- the lake from the heightmap -----------------------------------------------------------

## Read the session's heightmap now; false when it has none.
func load_heights() -> bool:
	var hm = editor.session.map_heightmap() if editor.session.has_method("map_heightmap") else {}
	if not hm is Dictionary or hm.is_empty():
		return false
	_hw = int(hm.get("width", 0))
	_hd = int(hm.get("depth", 0))
	_htop = hm.get("top", PackedByteArray())
	return _hw > 0 and _hd > 0 and _htop.size() == _hw * _hd * 2


## The top solid of column (x, z), wrapped both ways; -1 for an empty column.
func top_at(x: int, z: int) -> int:
	var v := _htop.decode_u16(2 * (posmod(z, _hd) * _hw + posmod(x, _hw)))
	return -1 if v == 0xFFFF else v


func col_index(c: Vector2i) -> int:
	return posmod(c.y, _hd) * _hw + posmod(c.x, _hw)


## The lake: the largest 4-connected set of submerged columns (wrapping both ways), as a
## mask over columns (1 lake), with its size in `info`.
func lake_mask(lake_y: int, info: Dictionary) -> PackedByteArray:
	var n := _hw * _hd
	var sub := PackedByteArray()
	sub.resize(n)
	var count := 0
	for i in n:
		var v := _htop.decode_u16(2 * i)
		if v != 0xFFFF and int(v) <= lake_y - SUBMERGED_UNDER:
			sub[i] = 1
			count += 1
	var comp := PackedInt32Array()
	comp.resize(n)
	comp.fill(-1)
	var best := -1
	var best_size := 0
	var next := 0
	var stack := PackedInt32Array()
	for i in n:
		if sub[i] == 0 or comp[i] >= 0:
			continue
		var size_k := 0
		comp[i] = next
		stack.append(i)
		while not stack.is_empty():
			var j: int = stack[stack.size() - 1]
			stack.resize(stack.size() - 1)
			size_k += 1
			var x := j % _hw
			var z := j / _hw
			for q in [posmod(z, _hd) * _hw + posmod(x + 1, _hw), z * _hw + posmod(x - 1, _hw),
					posmod(z + 1, _hd) * _hw + x, posmod(z - 1, _hd) * _hw + x]:
				if sub[q] == 1 and comp[q] < 0:
					comp[q] = next
					stack.append(q)
		if size_k > best_size:
			best_size = size_k
			best = next
		next += 1
	var mask := PackedByteArray()
	mask.resize(n)
	for i in n:
		if best >= 0 and comp[i] == best:
			mask[i] = 1
	info["submerged_columns"] = count
	info["pools"] = next
	info["lake_columns"] = best_size
	return mask


## Stroke points: dry columns at the lake's edge (4-adjacent to it, top at most SHORE_UP over
## the lake level) whose brush footprint (radius r) holds lake and dry columns both, each at
## least FOOT_SHARE of it. Key = column (wrapped), value = {sub, dry, n}.
func shore_points(lake: PackedByteArray, lake_y: int, r: int, info: Dictionary) -> Dictionary:
	var ok := {}
	var edge := 0
	for z in _hd:
		for x in _hw:
			var i := z * _hw + x
			if lake[i] == 1:
				continue
			var t := top_at(x, z)
			if t < lake_y - DRY_FROM or t > lake_y + SHORE_UP:
				continue
			if not (lake[col_index(Vector2i(x + 1, z))] == 1 or lake[col_index(Vector2i(x - 1, z))] == 1
					or lake[col_index(Vector2i(x, z + 1))] == 1 or lake[col_index(Vector2i(x, z - 1))] == 1):
				continue
			edge += 1
			var sub := 0
			var dry := 0
			var all := 0
			for dz in range(-r, r + 1):
				for dx in range(-r, r + 1):
					if dx * dx + dz * dz > r * r:
						continue
					all += 1
					var c := Vector2i(x + dx, z + dz)
					if lake[col_index(c)] == 1:
						sub += 1
					elif top_at(c.x, c.y) >= lake_y - DRY_FROM:
						dry += 1
			if sub >= FOOT_SHARE * all and dry >= FOOT_SHARE * all:
				ok[Vector2i(x, z)] = {"sub": sub, "dry": dry, "n": all}
	info["edge_columns"] = edge
	info["stroke_columns"] = ok.size()
	return ok


## A path of up to PATH_POINTS stroke columns from `seed`, each r to r + 2 columns from the
## last and moving away from the seed (unwrapped coordinates near the seed).
func shore_chain(seed_col: Vector2i, ok: Dictionary, r: int) -> Array:
	var chain := [seed_col]
	var cur := seed_col
	while chain.size() < PATH_POINTS:
		var best = null
		var best_d := -1.0
		for dz in range(-r - 2, r + 3):
			for dx in range(-r - 2, r + 3):
				var len := sqrt(float(dx * dx + dz * dz))
				if len < r or len > r + 2:
					continue
				var q := cur + Vector2i(dx, dz)
				if not ok.has(Vector2i(posmod(q.x, _hw), posmod(q.y, _hd))):
					continue
				var from_seed := Vector2(q - seed_col).length()
				if from_seed <= Vector2(cur - seed_col).length() + 0.5 * r:
					continue
				if from_seed > best_d:
					best_d = from_seed
					best = q
		if best == null:
			break
		chain.append(best)
		cur = best
	return chain


## The top face's point of column `c` (voxels): its centre, on the top.
func top_point(c: Vector2i) -> Vector3:
	return Vector3(c.x + 0.5, top_at(c.x, c.y) + 1.0, c.y + 0.5)


## Whether pick `d` is the top face of column `c` (within one column and one row).
func picks_top(d: Dictionary, c: Vector2i) -> bool:
	if d.is_empty() or d.get("sky", true) or not d.has("cell") or int(d.get("face", -1)) != 1 or int(d.get("kind", 0)) != 1:
		return false
	var cell: Vector3i = d["cell"]
	var dx := posmod(cell.x - c.x, _hw)
	var dz := posmod(cell.z - c.y, _hd)
	return (dx <= 1 or dx >= _hw - 1) and (dz <= 1 or dz >= _hd - 1) and absi(cell.y - top_at(c.x, c.y)) <= 1


## Whether the free pick `d` is a top face with air over it (its column's top solid).
func open_top(d: Dictionary) -> bool:
	if fake:
		return true
	if d.is_empty() or d.get("sky", true) or not d.has("cell") or int(d.get("face", -1)) != 1 or int(d.get("kind", 0)) != 1:
		return false
	var cell: Vector3i = d["cell"]
	return top_at(cell.x, cell.z) == cell.y


## The first of `cands` ({p, cell}) whose pick now is an open top at least 3 columns from every
## column in `used`; null when none is (after SPOT_TRIES picks).
func top_spot(cands: Array, used: Array):
	var tries := 0
	for e in cands:
		if tries >= SPOT_TRIES:
			break
		tries += 1
		var d := await point(e["p"], 30.0)
		if not open_top(d):
			continue
		var cell: Vector3i = d["cell"]
		if used.any(func(u): return maxi(absi(u.x - cell.x), absi(u.z - cell.z)) < 3):
			continue
		return e["p"]
	return null


## Whether column `c` is a den spot by the heightmap: its top at least DEN_OVER_LAKE over the
## lake level, and every column within DEN_REACH out of the lake, over the lake level and no
## higher than it nor more than one lower (dry footprint; the top solid is the highest, so the
## air over it is open).
func den_ok(c: Vector2i) -> bool:
	var t := top_at(c.x, c.y)
	if t < _lake_y + DEN_OVER_LAKE:
		return false
	for dz in range(-DEN_REACH, DEN_REACH + 1):
		for dx in range(-DEN_REACH, DEN_REACH + 1):
			var q := c + Vector2i(dx, dz)
			var u := top_at(q.x, q.y)
			if u > t or u < t - 1 or u <= _lake_y + 1 or (_lake.size() > 0 and _lake[col_index(q)] == 1):
				return false
	return true


## Den spots in view by the heightmap: columns round the camera's focus that pass den_ok, as
## {p, col}, nearest the open view's centre first, clear of `avoid` screen points by `gap` px.
func den_spots(avoid: Array, gap: float) -> Array:
	var f: Vector3 = view.renderer.free_camera().get("focus", Vector3.ZERO)
	var fc := Vector2i(int(floor(f.x)), int(floor(f.z)))
	var found := []
	for dz in range(-DEN_RANGE, DEN_RANGE + 1, 2):
		for dx in range(-DEN_RANGE, DEN_RANGE + 1, 2):
			var c := Vector2i(posmod(fc.x + dx, _hw), posmod(fc.y + dz, _hd))
			if not den_ok(c):
				continue
			var sp: Vector2 = view.world_screen(top_point(c))
			if not OPEN.grow(-40.0).has_point(sp) or avoid.any(func(a): return (a as Vector2).distance_to(sp) < gap):
				continue
			found.append({"p": sp, "col": c})
	var mid := OPEN.get_center()
	found.sort_custom(func(a, b): return a["p"].distance_to(mid) < b["p"].distance_to(mid))
	return found


## The Checks tab's Fill around expectation rows that name the lanternjaw.
func lanternjaw_rows() -> Array:
	var found := []
	var rs = editor.checks.get("rows", [])
	if not rs is Array:
		return found
	for r in rs:
		if r is Dictionary and str(r.get("group", "")) == "expectations" and str(r.get("check", "")) == "fill_acceptance" \
				and str(r.get("message", "")).contains("lanternjaw"):
			found.append(r)
	return found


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
	tap.replies = []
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
	# What the session says the steps did: cells changed, columns, water faded or wetted.
	var changed := 0
	var columns := 0
	var faded_m3 := 0.0
	var wet_cells := 0
	for reply in tap.replies:
		var ch = reply.get("changed")
		if ch is Dictionary:
			changed += int(ch.get("cells", 0))
			columns = maxi(columns, int(ch.get("columns", 0)))
		var w = reply.get("water")
		if w is Dictionary:
			faded_m3 += float(w.get("faded_m3", 0.0))
			wet_cells += int(w.get("wet_cells", 0))
	info.merge({"replies": tap.replies.size(), "changed_cells": changed, "max_step_columns": columns,
		"faded_m3": faded_m3, "wet_cells": wet_cells})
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
	tap = ReplyTap.new()
	tap.real = editor.brush.session
	editor.brush.session = tap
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

	# 2. Find the lake's edge from the heightmap and the lake level; aim so the stroke's
	# points and the water beside them are in view and picked where the map says they are.
	var path := []
	var fake_path := [Vector3i(100, 20, 100), Vector3i(104, 20, 101), Vector3i(108, 20, 103)]
	var dry := []      # dry open tops for paint and Life
	var wet := []      # submerged tops for the refused placement
	var lake := PackedByteArray()
	if not fake:
		var info := {"lake_level_y": lake_y}
		var found_path := false
		var r: int = editor.brush_radius()
		info["brush_radius"] = r
		if inputs is Dictionary and inputs.get("lake_level_y") != null and load_heights():
			var t0 := Time.get_ticks_msec()
			lake = lake_mask(lake_y, info)
			var ok := shore_points(lake, lake_y, r, info)
			info["scan_ms"] = Time.get_ticks_msec() - t0
			say("lake from the heightmap %dx%d: %s" % [_hw, _hd, info])
			# Seeds: the most even footprints first.
			var seeds := ok.keys()
			seeds.sort_custom(func(a, b): return mini(ok[a]["sub"], ok[a]["dry"]) > mini(ok[b]["sub"], ok[b]["dry"]))
			var tried := []
			for seed_col in seeds:
				if tried.size() >= PATHS_TRIED:
					break
				if tried.any(func(t): return Vector2(t - seed_col).length() < 24.0):
					continue
				var chain := shore_chain(seed_col, ok, r)
				if chain.size() < 3:
					continue
				tried.append(seed_col)
				var mid: Vector2i = chain[chain.size() / 2]
				# The lake column nearest the middle point: the water that must be in view.
				var water_col = null
				for dz in range(-r, r + 1):
					for dx in range(-r, r + 1):
						var c := mid + Vector2i(dx, dz)
						if lake[col_index(c)] == 1 and (water_col == null or Vector2(c - mid).length() < Vector2(water_col - mid).length()):
							water_col = c
				await aim_at(Vector3i(posmod(mid.x, _hw), top_at(mid.x, mid.y), posmod(mid.y, _hd)))
				for turn in 4:
					var screen := []
					var why := ""
					for c in chain:
						var sp: Vector2 = view.world_screen(top_point(c))
						if not OPEN.has_point(sp):
							why = "point %s off the open view (%s)" % [c, sp]
							break
						var d := await point(sp, 30.0)
						if not picks_top(d, c):
							why = "point %s picked %s at %s" % [c, d.get("cell"), sp]
							break
						screen.append(sp)
					if why == "":
						var wp: Vector2 = view.world_screen(top_point(water_col))
						var wd := await point(wp, 30.0) if OPEN.has_point(wp) else {}
						if not picks_top(wd, water_col):
							why = "water %s picked %s at %s" % [water_col, wd.get("cell"), wp]
					say("path %s (turn %d): %s" % [chain, turn, "in view" if why == "" else why])
					if why == "":
						path = screen
						found_path = true
						break
					view.renderer.free_orbit(90.0, 0.0)
					await settle()
				if found_path:
					break
			info["paths_tried"] = tried
		else:
			info["why"] = "no lake level or no heightmap (inputs %s)" % [inputs]
		check(found_path, "a stroke path along the lake's edge is in view (%s)" % [info])
		if not found_path:
			await finish()
			return
		var s := (path[0] as Vector2).lerp(path[-1], 0.5)
		var fine := await scan(Rect2(s - Vector2(300, 220), Vector2(600, 440)).intersection(OPEN), 20.0)
		for k in fine:
			var e: Dictionary = fine[k]
			var cell: Vector3i = e["cell"]
			if top_at(cell.x, cell.z) != cell.y:
				continue
			if lake[col_index(Vector2i(cell.x, cell.z))] == 1:
				wet.append(e)
			elif cell.y >= lake_y - DRY_FROM and path.all(func(q): return (q as Vector2).distance_to(e["p"]) >= 80.0):
				dry.append(e)
		dry.sort_custom(func(a, b): return a["p"].distance_to(s) < b["p"].distance_to(s))
		wet.sort_custom(func(a, b): return a["cell"].y < b["cell"].y)
		say("stroke path %s; %d dry open tops, %d lake tops in the fine scan" % [path, dry.size(), wet.size()])
		_lake = lake
		_lake_y = lake_y
	else:
		path = [OPEN.get_center()]
	var camera0: Dictionary = view.renderer.free_camera() if not fake else {}

	# 3. Live stroke, recorded.
	await shot("a1-live-before", "Live water · before · tick %d · lake level %d" % [tick(), lake_y])
	var live := await stroke("Raise", path, fake_path, STROKE_S, "stroke-live.mp4")
	await settle()
	await shot("a2-live-after", "Live water · Raise %d steps · %d cells · %s" % [live["steps"], live["changed_cells"],
		editor.undo_note.text])
	check(int(live["changed_cells"]) > 0, "the live Raise changed cells (%s)" % [live])
	var u_live: Dictionary = editor._undo_state()
	check(bool(u_live.get("can_undo", false)) and int(u_live.get("depth", 0)) >= 1
		and "raise" in str(u_live.get("undo_label", "")).to_lower(), "the live stroke is on the undo stack as a raise (%s)" % [u_live])
	# Undo: sent, then done.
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
	check(int(faded["changed_cells"]) > 0, "the faded Raise changed cells (%s)" % [faded])
	var u_fade: Dictionary = editor._undo_state()
	check(bool(u_fade.get("can_undo", false)) and "raise" in str(u_fade.get("undo_label", "")).to_lower(),
		"the faded stroke is on the undo stack as a raise (%s)" % [u_fade])
	check(float(faded["faded_m3"]) > 0.0 and float(editor._sculpt_state().get("faded_m3", 0.0)) > 0.0,
		"the faded stroke faded water (%s m³ in its replies, %s in the sculpt state)" % [faded["faded_m3"],
		editor._sculpt_state().get("faded_m3")])
	await settle()
	await shot("a5-fade-after", "Faded water · Raise %d steps · faded %s m³" % [faded["steps"],
		editor._num(editor._sculpt_state().get("faded_m3", 0.0))])
	editor.show_tab("Water")
	await settle()
	await shot("a6-fade-water-tab", "Water tab after the fade · %s · %s" % [editor.water_stage_label.text,
		editor.rebuild_note.text if editor.rebuild_note.is_visible_in_tree() else "no Rebuild prompt"])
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
	if fake:
		spots = [0, 1, 2, 3].map(func(i): return {"p": OPEN.get_center() + Vector2(60 * i, 0), "cell": null})
	# Every spot is picked again just before its click: a top face with air over it (its
	# column's top solid in the heightmap now), clear of the spots already used.
	if not fake:
		load_heights()
	var used := []
	# The den: a dry top with headroom by the fresh heightmap, away from the water, picked
	# where the map says it is; the session must accept it.
	var den_cands := []
	if fake:
		den_cands = [spots[0]["p"]]
	else:
		var avoid := path.duplicate()
		avoid.append(paint_at)
		var ds := den_spots(avoid, 120.0)
		var picks := 0
		for e in ds:
			if picks >= SPOT_TRIES or den_cands.size() >= DEN_CLICKS:
				break
			picks += 1
			var d := await point(e["p"], 30.0)
			if open_top(d) and den_ok(Vector2i((d["cell"] as Vector3i).x, (d["cell"] as Vector3i).z)):
				den_cands.append(e["p"])
		say("den spots by the heightmap: %d in view, %d picked as dry tops with headroom" % [ds.size(), den_cands.size()])
	check(not den_cands.is_empty(), "a dry top with headroom for the den is found away from the water")
	var den := {}
	var den_ids := []
	for at in den_cands:
		den = await click("Den", "life_den", at, Vector3i(160, 18, 170))
		editor.refresh()
		den_ids = (editor._life_state().get("dens", []) as Array).map(func(x): return int(x.get("id", -1)))
		if not den["refused"] and (fake or not den_ids.is_empty()):
			break
	check(not den.is_empty() and not den["refused"] and (fake or not den_ids.is_empty()),
		"the den is accepted (%s; dens %s)" % [den.get("text", "no spot"), den_ids])
	if not den.is_empty():
		if den["cell"] != null:
			used.append(den["cell"])
		await life_rows_shot("c1-den", "Den · %s" % den["text"])
	var animals: Array = editor.picker_rows.filter(func(r): return r["kind"] == "animal" and not r["pack"])
	say("animal rows %s" % [animals.map(func(r): return r["display"])])
	for i in mini(ANIMALS, animals.size()):
		editor.picker_choice.index = editor.picker_rows.find(animals[i])
		var at = await top_spot(spots, used)
		check(at != null, "an open top for %s is found" % animals[i]["display"])
		if at == null:
			continue
		var r := await click("Place", "life_place", at, Vector3i(120 + 6 * i, 18, 140))
		if r["cell"] != null:
			used.append(r["cell"])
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
	editor.refresh()
	var dens_after := (editor._life_state().get("dens", []) as Array).map(func(x): return int(x.get("id", -1)))
	check(fake or (not den_ids.is_empty() and den_ids.all(func(i): return dens_after.has(i))),
		"Fill around keeps the den (%s -> %s)" % [den_ids, dens_after])
	if not fake:
		await until(func(): editor.refresh(); return not lanternjaw_rows().is_empty(), 60.0)
	var fill_rows: Array = editor.checks.get("rows", []) if editor.checks.get("rows") is Array else []
	var lj := lanternjaw_rows()
	say("rows after the fill %s" % JSON.stringify(fill_rows))
	check(fake or not lj.is_empty(), "the Checks tab carries an expectation row naming the lanternjaw (%s)" % JSON.stringify(lj))
	var old_name := "chori" + "ster"
	# What the editor shows: row messages and the status line (a row's lineage key may be a code identifier).
	var texts := fill_rows.map(func(r): return str(r.get("message", "")) if r is Dictionary else str(r))
	texts.append(editor.status_label.text)
	var named := texts.filter(func(t): return str(t).to_lower().contains(old_name))
	check(named.is_empty(), "no row or status text uses the pack predator's old code name (%d do)" % named.size())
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
	var late := rows.filter(func(r): return r is Dictionary and str(r.get("message", "")).to_lower().contains("chori" + "ster"))
	check(late.is_empty() and not editor.checks_label.text.to_lower().contains("chori" + "ster"),
		"no Checks row after the background run uses the pack predator's old code name (%d do)" % late.size())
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
