extends SceneTree
## DRONE-SCREEN-TESTS, the renderer half: the drone screen's read-outs against a real founded
## world and the real render core (needs a graphics card; no window: headless Godot, the
## renderer draws off screen). Written from the requirements, not from the code:
##
##   godot --headless --fixed-fps 60 --path game --script res://tests/drone_screen_world_indep_test.gd -- DIR
##
## DIR: an empty scratch directory (the shell's settings and the founded world's save go there).
## `--fixed-fps 60`: every frame is 1/60 s for the view's flight, so a frame's step of the eye
## divided by 1/60 s is its speed.
## - Height: the read-out is the eye's height above the ground straight under it, in metres
##   (0.125 m a voxel), the ground found by the renderer's own pick looking down.
## - Speed: the read-out is the eye's measured speed in m/s while flying, 0.0 at rest, and
##   also 0.0 (or near) when the drone is held against the ground and does not move.
## - Heading: turned to face where the sun rises (weather.rs AZ_RISE_DEG), as the renderer's
##   own projection confirms, the tape's centre reads E.
## - Picking a drawn animal: brackets round its drawn bounds, its species name; turned away
##   from it (behind the camera) nothing is left on screen and nothing errs.
## Prints PASS/FAIL lines; exits 0 only if all passed.

const CONFIG := "config/desktop/terrarium.toml"
const VOXEL_M := 0.125
const SUNRISE_AZ_DEG := -80.0

var failures := 0
var main
var view
var screen
var session
var errors := ErrorLog.new()


class ErrorLog extends Logger:
	var lines: Array[String] = []
	var _lock := Mutex.new()

	func _log_error(function: String, file: String, line: int, code: String, rationale: String,
			_editor_notify: bool, error_type: int, _backtraces: Array[ScriptBacktrace]) -> void:
		if error_type == ERROR_TYPE_WARNING:
			return
		_lock.lock()
		lines.append("%s:%d %s: %s %s" % [file, line, function, code, rationale])
		_lock.unlock()

	func _log_message(_message: String, _error: bool) -> void:
		pass

	func count() -> int:
		_lock.lock()
		var n: int = lines.size()
		_lock.unlock()
		return n


func _initialize() -> void:
	OS.add_logger(errors)
	run.call_deferred()


func check(ok: bool, message: String) -> void:
	print(("PASS " if ok else "FAIL ") + message)
	if not ok:
		failures += 1


func frames(count: int) -> void:
	for i in count:
		await process_frame


## Wait (real time: `--fixed-fps` runs frames as fast as they come) until `ready`, at most
## `seconds`.
func until(ready: Callable, seconds := 10.0) -> bool:
	var end := Time.get_ticks_msec() + int(seconds * 1000.0)
	while Time.get_ticks_msec() < end:
		if ready.call():
			return true
		await process_frame
	return ready.call()


func wait_s(seconds: float) -> void:
	var end := Time.get_ticks_msec() + int(seconds * 1000.0)
	while Time.get_ticks_msec() < end:
		await process_frame


func tap(code: Key) -> void:
	for down in [true, false]:
		var e := InputEventKey.new()
		e.keycode = code
		e.physical_keycode = code
		e.pressed = down
		root.push_input(e, true)


func hold_key(code: Key, down: bool) -> void:
	var e := InputEventKey.new()
	e.keycode = code
	e.physical_keycode = code
	e.pressed = down
	Input.parse_input_event(e)
	Input.flush_buffered_events()


## Until the drawn camera is the asked one (the picture, its picks and projections are the
## drawn camera's), at most 5 s.
func settle() -> bool:
	return await until(func():
		var c: Dictionary = view.renderer.free_camera()
		return c.has("drawn_focus") and Vector3(c.focus).distance_to(Vector3(c.drawn_focus)) < 0.05 \
				and absf(float(c.zoom) - float(c.drawn_zoom)) < 0.05 \
				and absf(angle_difference(deg_to_rad(c.yaw), deg_to_rad(c.drawn_yaw))) < 0.001 \
				and absf(float(c.pitch) - float(c.drawn_pitch)) < 0.05, 5.0)


func camera() -> Dictionary:
	return view.renderer.free_camera()


## The eye (voxels) of the asked camera: focus minus the look times the zoom (yaw from +Z
## toward +X, pitch down), as drone_cam_shots.gd reads `free_camera()`.
func eye() -> Vector3:
	var c := camera()
	return Vector3(c.focus) - look(c) * float(c.zoom)


func look(c: Dictionary) -> Vector3:
	var y := deg_to_rad(float(c.yaw))
	var t := deg_to_rad(float(c.pitch))
	return Vector3(sin(y) * cos(t), -sin(t), cos(y) * cos(t))


func words(node: Node) -> Array[String]:
	var out: Array[String] = []
	if node is CanvasItem and not node.is_visible_in_tree():
		return out
	if node is Label and node.text.strip_edges() != "":
		out.append(node.text.strip_edges())
	for c in node.get_children():
		out.append_array(words(c))
	return out


## The number before `unit` on the plate that says "m/s".
func reading(unit: String) -> float:
	for p in screen.get_children():
		if p is ColorRect and p.visible and words(p).has("m/s"):
			var w := words(p)
			for i in range(1, w.size()):
				if w[i] == unit and w[i - 1].is_valid_float():
					return float(w[i - 1])
	return NAN


func at_centre() -> String:
	var tape: Control = screen.tape
	var best := ""
	var d := INF
	for c in tape.get_children():
		if c is Label and c.visible:
			var off: float = absf(c.position.x + c.size.x / 2.0 - tape.size.x / 2.0)
			if off < d:
				d = off
				best = c.text.strip_edges()
	return best if d <= 2.0 else "(none within 2 px: %s)" % best


func run() -> void:
	var args := OS.get_cmdline_user_args()
	if args.is_empty() or not args[0].is_absolute_path():
		printerr("Pass an empty scratch directory after --")
		quit(2)
		return
	var dir: String = args[0]
	DirAccess.make_dir_recursive_absolute(dir)
	root.size = Vector2i(1920, 1080)
	main = preload("res://main.tscn").instantiate()
	main.autoload = false
	main.settings_path = dir.path_join("shell.cfg")
	main.saves_root = dir.path_join("saves")
	root.add_child(main)
	view = main.world_view
	screen = main.drone_screen
	session = main.session
	view.config_path = CONFIG
	var cfg := ProjectSettings.globalize_path("res://../" + CONFIG).simplify_path()
	check(session.generate_candidates({"config": cfg, "seed": "5"}, 1) == "", "fixture: a terrarium candidate asked for")
	var ok := await until(func(): return session.candidates().size() > 0 and session.candidates()[0].state in ["ready", "failed"], 100.0)
	var promoted := "not asked"
	if ok and session.candidates()[0].state == "ready":
		promoted = session.promote(0)
	if promoted != "":
		check(false, "fixture: the candidate founded (%s; %s)" % [promoted, session.candidates()])
		return finish()
	ok = await until(main.has_world, 50.0)
	main.close_menu()
	view.set_free_camera(true)
	ok = ok and await until(func(): return view.frame_free and view.lighting_ready and view.frames_shown > 2, 80.0)
	check(ok, "fixture: a founded terrarium drawn by the free camera")
	if not ok:
		return finish()
	# One grazer above ground, as the drone screen's own pictures place one.
	session.command("g 128 24")
	await until(func(): return session.query("animals", null).any(func(a): return a.species == "frondgrazer"), 8.0)
	main.set_player_paused(true)
	await frames(10)
	var start_errors := errors.count()

	await height_and_speed()
	await heading()
	await picking()

	var later := errors.lines.slice(start_errors)
	check(later.is_empty(), "no engine or script errors while flying, turning and picking (%d)" % later.size())
	for line in later.slice(0, 10):
		print("  ERROR " + line)
	finish()


func height_and_speed() -> void:
	# Over the terrarium's ground (the camera starts outside it): focus on the grazer, come in.
	var grazer: Array = session.query("animals", null).filter(func(a): return a.species == "frondgrazer")
	if not grazer.is_empty():
		var body: Dictionary = session.query("animal", {"id": int(grazer[0].id)}).animal
		view.set_focus(Vector3(body.x_m, body.y_m, body.z_m) / VOXEL_M + Vector3.UP)
		view.renderer.free_zoom(25.0 / float(camera().zoom))
		await settle()
	tap(KEY_V)
	await frames(5)
	check(view.drone and screen.visible, "fixture: the drone view on")
	# Up a little, then look straight down to find the ground under the eye with the render pick.
	hold_key(KEY_SPACE, true)
	await frames(45)
	hold_key(KEY_SPACE, false)
	await until(func(): return view.drone_velocity == Vector3.ZERO, 5.0)
	view.renderer.free_orbit(0.0, 89.0 - float(camera().pitch))
	check(await settle(), "fixture: the picture drawn looking down")
	var e := eye()
	var c := camera()
	print("CAMERA down ", c, " eye ", e)
	var centre := Vector2(view.raster_size) / 2.0
	var ground := NAN
	var best_d := INF
	# The picture's middle looks (nearly) straight down; around it, the terrain cell whose column
	# is nearest the eye's (a plant's or an animal's cell is not the ground).
	for off in [Vector2.ZERO, Vector2(12, 0), Vector2(-12, 0), Vector2(0, 12), Vector2(0, -12), Vector2(24, 24), Vector2(-24, -24)]:
		var px: Vector2 = (centre + off).floor()
		view.hold_pick(px)
		var picked := await until(func(): return view.free_pick().get("at", Vector2i(-1, -1)) == Vector2i(px), 2.0)
		var p: Dictionary = view.free_pick()
		if picked and int(p.get("kind", 0)) == 1 and int(p.get("face", -1)) == 1:
			var cell := Vector3(p.cell)
			var d := Vector2(cell.x + 0.5 - e.x, cell.z + 0.5 - e.z).length()
			if d < best_d:
				best_d = d
				ground = cell.y + 1.0
	view.hold_pick(Vector2(-1, -1))
	await frames(3)
	var shown := reading("m")
	var truth := (e.y - ground) * VOXEL_M
	print("HEIGHT eye y %.2f, ground top %.1f (column %.1f voxels off), truth %.2f m, shown %.1f m" % [e.y, ground, best_d, truth, shown])
	check(not is_nan(ground) and best_d <= 3.0, "fixture: the ground under the eye found by the render pick (%.1f voxels off)" % best_d)
	check(absf(shown - truth) <= 0.3, "the height read-out is the eye's height above the ground in metres (%.1f shown, %.2f m measured)" % [shown, truth])
	check(reading("m/s") == 0.0, "at rest the speed reads 0.0 (%s)" % reading("m/s"))

	# Level the look and fly forward: the read-out against the eye's own steps, frame by frame.
	view.renderer.free_orbit(0.0, -float(camera().pitch))
	await settle()
	hold_key(KEY_W, true)
	var last := eye()
	var worst := 0.0
	var n := 0
	var sum_shown := 0.0
	var sum_true := 0.0
	for i in 60:
		await frames(1)
		var now := eye()
		var step := now.distance_to(last) / (1.0 / 60.0) * VOXEL_M
		var rise := (now.y - last.y) / (1.0 / 60.0) * VOXEL_M
		last = now
		if i % 10 == 5:
			print("  frame %d: shown %.1f m/s, |velocity| %.2f m/s, eye step %.2f m/s (vertical %.2f m/s), height %.1f m" % [i, reading("m/s"),
				view.drone_velocity.length() * VOXEL_M, step, rise, reading("m")])
		if i >= 15:
			var s := reading("m/s")
			sum_shown += s
			sum_true += step
			n += 1
	hold_key(KEY_W, false)
	var mean_shown := sum_shown / maxf(n, 1)
	var mean_true := sum_true / maxf(n, 1)
	print("SPEED mean shown %.2f m/s, eye's own %.2f m/s over %d frames" % [mean_shown, mean_true, n])
	check(mean_true > 0.5 and absf(mean_shown - mean_true) <= 0.05 + 0.05 * mean_true,
		"flying, the speed read-out is the eye's speed in m/s (%.2f shown, %.2f measured)" % [mean_shown, mean_true])
	await until(func(): return view.drone_velocity == Vector3.ZERO, 5.0)
	await frames(2)
	check(reading("m/s") == 0.0, "after the flight it reads 0.0 again (%s)" % reading("m/s"))

	# Down against the ground: Ctrl held until the eye stops; the drone is not moving then.
	hold_key(KEY_CTRL, true)
	var still := 0
	var prev := eye()
	for i in 600:
		await frames(1)
		var now := eye()
		still = still + 1 if now.distance_to(prev) < 1e-4 else 0
		prev = now
		if still >= 20:
			break
	var held_shown := reading("m/s")
	var held_height := reading("m")
	hold_key(KEY_CTRL, false)
	print("HELD DOWN: eye still for %d frames at %.1f m, the read-out %s m/s (velocity %s voxels/s)" % [still, held_height, held_shown, view.drone_velocity])
	check(still >= 20, "fixture: held down, the eye comes to a stop at the ground")
	if still >= 20:
		check(held_shown <= 0.1, "held against the ground and not moving, the speed reads 0.0 (%s m/s)" % held_shown)
	await until(func(): return view.drone_velocity == Vector3.ZERO, 5.0)
	tap(KEY_V)
	await frames(5)


func heading() -> void:
	tap(KEY_V)
	await frames(5)
	# Face the sunrise: its direction (sin az, 0, -cos az) (weather.rs `direction`), level.
	var az := deg_to_rad(SUNRISE_AZ_DEG)
	var sunrise := Vector3(sin(az), 0.0, -cos(az))
	var want := fposmod(rad_to_deg(atan2(sunrise.x, sunrise.z)), 360.0)
	var c := camera()
	view.renderer.free_orbit(angle_difference(deg_to_rad(float(c.yaw)), deg_to_rad(want)) * 180.0 / PI, -float(c.pitch))
	await settle()
	await frames(3)
	# The renderer's projection: a point along the sunrise direction from the focus (which is on
	# the central ray) is in the picture's middle column, one the other way is behind the eye.
	var f := Vector3(camera().focus)
	var zoom := float(camera().zoom)
	var ahead: Vector2 = view.renderer.free_world_screen(f + sunrise * 20.0)
	var behind: Vector2 = view.renderer.free_world_screen(f - sunrise * (zoom + 20.0))
	print("FACING yaw %.1f: ahead at %s, behind at %s (picture %s)" % [float(camera().yaw), ahead, behind, view.raster_size])
	check(ahead.x >= 0.0 and absf(ahead.x - view.raster_size.x / 2.0) <= 2.0 and behind.x < 0.0,
		"fixture: the camera faces where the sun rises (ahead at x %.1f of %d)" % [ahead.x, view.raster_size.x])
	check(at_centre() == "E", "facing where the sun rises, the tape's centre reads E (%s)" % at_centre())
	view.renderer.free_orbit(90.0, 0.0)
	await settle()
	await frames(3)
	# Ninety degrees to the right: a quarter turn clockwise seen from above, facing south.
	print("TURNED yaw %.1f, look %s; sunrise %s" % [float(camera().yaw), look(camera()), sunrise])
	check(at_centre() == "S", "turned a quarter to the right of sunrise, the tape's centre reads S (%s)" % at_centre())
	tap(KEY_V)
	await frames(5)


func picking() -> void:
	var animals: Array = session.query("animals", null)
	var grazers := animals.filter(func(a): return a.species == "frondgrazer")
	check(not grazers.is_empty(), "fixture: a grazer above ground")
	if grazers.is_empty():
		return
	var id := int(grazers[0].id)
	var body: Dictionary = session.query("animal", {"id": id}).animal
	var centre := Vector3(body.x_m, body.y_m, body.z_m) / VOXEL_M + Vector3.UP
	view.set_focus(centre)
	view.renderer.free_zoom(25.0 / float(camera().zoom))
	var framed := await until(func():
		var r: Rect2 = view.renderer.free_animal_bounds(id)
		return r.has_area() and r.get_center().distance_to(Vector2(view.raster_size) / 2.0) < 250.0, 6.0)
	check(framed, "fixture: the grazer framed in the picture")
	if not framed:
		return
	tap(KEY_V)
	await settle()
	await frames(3)
	# Where the body is drawn, by the renderer's own pick: a 9 x 9 grid over a region round both
	# its reported bounds and its reported point (picture pixels).
	var bounds: Rect2 = view.renderer.free_animal_bounds(id)
	var point: Vector2 = view.renderer.free_animal_screen(id)
	var region := bounds.grow(bounds.size.length() * 0.25)
	if point.x >= 0.0:
		region = region.expand(point - Vector2(60, 60)).expand(point + Vector2(60, 60))
	region = region.intersection(Rect2(Vector2.ZERO, Vector2(view.raster_size) - Vector2.ONE))
	var hits: Array[Vector2] = []
	for gy in 9:
		for gx in 9:
			var px: Vector2 = (region.position + region.size * Vector2((gx + 0.5) / 9.0, (gy + 0.5) / 9.0)).floor()
			view.hold_pick(px)
			if await until(func(): return view.free_pick().get("at", Vector2i(-1, -1)) == Vector2i(px), 1.0):
				if int(view.free_pick().get("animal", -1)) == id:
					hits.append(px)
	var drawn_box := Rect2(hits[0], Vector2.ZERO) if not hits.is_empty() else Rect2()
	for h in hits:
		drawn_box = drawn_box.expand(h)
	print("DRAWN grazer: %d of 81 sampled pixels pick it, spanning %s (region %s; reported bounds %s, point %s)" % [hits.size(), drawn_box, region, bounds, point])
	check(hits.size() >= 2, "fixture: the renderer's pick finds the grazer's drawn pixels")
	if hits.is_empty():
		view.hold_pick(Vector2(-1, -1))
		return
	var stretch: Vector2 = view.size / Vector2(view.raster_size)
	var into: Transform2D = screen.get_global_transform().affine_inverse() * view.get_global_transform()
	var pick_px: Vector2 = hits[hits.size() / 2]
	var at: Vector2 = (pick_px + Vector2(0.5, 0.5)) * stretch
	view.hold_pick(pick_px)
	await until(func(): return view.free_pick().get("animal", -1) == id, 2.0)
	for down in [true, false]:
		var b := InputEventMouseButton.new()
		b.button_index = MOUSE_BUTTON_LEFT
		b.pressed = down
		b.position = at
		b.global_position = at
		root.push_input(b, true)
	await frames(5)
	var outside := hits.filter(func(h): return not screen.brackets.grow(1.0).has_point(into * ((h + Vector2(0.5, 0.5)) * stretch)))
	var ui_drawn: Rect2 = into * Rect2(drawn_box.position * stretch, drawn_box.size * stretch)
	check(screen.brackets.has_area() and outside.is_empty(),
		"a click picks the drawn animal: brackets round every sampled pixel of its body (brackets %s, body spans %s, %d outside)" % [screen.brackets, ui_drawn, outside.size()])
	check(screen.brackets.has_area() and screen.brackets.size.x <= ui_drawn.size.x * 2.0 + 120.0 and screen.brackets.size.y <= ui_drawn.size.y * 2.0 + 120.0,
		"and close round it, not far larger (brackets %s for a body spanning %s)" % [screen.brackets.size, ui_drawn.size])
	var label := str(body.get("label", body.species)).to_lower()
	var all := words(screen).map(func(w): return w.to_lower())
	check(all.has(label), "and a read-out with its species name (%s in %s)" % [label, all])
	# Turn round: the animal is behind the camera.
	view.hold_pick(Vector2(-1, -1))
	view.renderer.free_orbit(180.0, 0.0)
	await settle()
	await wait_s(0.5)
	check(not view.renderer.free_animal_bounds(id).has_area() and not screen.brackets.has_area() and not words(screen).map(func(w): return w.to_lower()).has(label),
		"turned away (the animal behind the camera): no brackets and no read-out on screen")
	view.renderer.free_orbit(180.0, 0.0)
	await wait_s(1.5)
	check(view.drone and screen.visible, "turned back, the drone view flies on")
	tap(KEY_V)
	await frames(5)


func finish() -> void:
	print("RESULT %s (%d failures, %d errors logged in all)" % ["PASS" if failures == 0 else "FAIL", failures, errors.count()])
	quit(1 if failures else 0)
