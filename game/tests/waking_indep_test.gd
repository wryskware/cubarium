extends SceneTree
## WAKING-TESTS: an independent pass on the waking, the drone feed that switches on after the
## new-game boot screen (Wrysk 12-10, card 20261210-ry2qe; design/ui/drone-hud-plan-2026-12-09.md,
## "The opening, as picked", beats 1, 2 and 5). Written from the requirements, not from the code
## or the implementer's test. The shell (main.tscn), session, world, renderer and save path are
## real; keys, clicks, the wheel and a controller go in as a player's do. Numbers in the check
## names are the brief's requirement numbers.
##
## Two runs, one scratch folder, each a new app (a restart is a new process):
##   XDG_DATA_HOME=DIR/xdg godot --headless --path game --script res://tests/waking_indep_test.gd -- DIR first
##   ... -- DIR after
## No `--fixed-fps`: with it the frames run unthrottled (the whole 9 s timeline passed in about
## 45 ms of wall time), so the world, which runs in real time, could not be seen to run during
## the waking (requirement 7). Engine.max_fps = 60 keeps frames near 1/60 s. A frame monitor
## (`watch`) records what a player would see on every frame from the cut until the hand-over; the
## checks read that record.
## Prints PASS or FAIL per check; exits 0 only when every check of that run passed.

const CYAN := Color("#42C5F8")
const MINT := Color("#6CF0B4")
const LIME := Color("#C8F25B")
const VIOLET := Color("#B48CFF")

## A beat a player can see lasts at least this many frames (0.2 s at 60 fps); shorter is skipped.
const BEAT_MIN_FRAMES := 12
## "Away from where it started": a turn a player notices (degrees). Tilt is a smaller motion.
const LOOK_YAW_MIN := 10.0
const LOOK_PITCH_MIN := 0.5
## "Returns to where it started" and "position does not change": float rounding only.
const SAME_DEG := 0.05
const SAME_VOXELS := 0.05

var main
var boot
var view
var waking
var screen
var folder := ""
var config := ""
var failures := 0
## How many times the waking became visible in this app.
var starts := 0

## The frame monitor: {on, frames: [sample...], seen}.
var mon := {}


func _initialize() -> void:
	Engine.max_fps = 60
	run.call_deferred()


func check(ok: bool, words: String) -> bool:
	print(("PASS " if ok else "FAIL ") + words)
	if not ok:
		failures += 1
	return ok


func until(condition: Callable, seconds := 30.0) -> bool:
	var end := Time.get_ticks_msec() + int(1000 * seconds)
	while not condition.call():
		if Time.get_ticks_msec() >= end:
			return false
		await process_frame
	return true


func frames(n: int) -> void:
	for i in n:
		await process_frame


func key(code: Key, letter := 0) -> void:
	for down in [true, false]:
		var e := InputEventKey.new()
		e.keycode = code
		e.physical_keycode = code
		e.unicode = letter if down else 0
		e.pressed = down
		root.push_input(e, true)


func type_text(value: String) -> void:
	for c in value:
		key(c.to_upper().unicode_at(0) as Key, c.unicode_at(0))
	await process_frame


## A key held down or let go, as the keyboard's state (what held flight keys read).
func press(code: Key, down: bool) -> void:
	var e := InputEventKey.new()
	e.keycode = code
	e.physical_keycode = code
	e.pressed = down
	Input.parse_input_event(e)


func hold(code: Key, n: int) -> void:
	press(code, true)
	await frames(n)
	press(code, false)
	await frames(2)


func mouse(button: MouseButton, at: Vector2) -> void:
	for down in [true, false]:
		var e := InputEventMouseButton.new()
		e.button_index = button
		e.position = at
		e.global_position = at
		e.pressed = down
		root.push_input(e, true)


func pad_button(b: JoyButton) -> void:
	for down in [true, false]:
		var e := InputEventJoypadButton.new()
		e.device = 0
		e.button_index = b
		e.pressed = down
		root.push_input(e, true)


func pad_stick(value: float) -> void:
	var e := InputEventJoypadMotion.new()
	e.device = 0
	e.axis = JOY_AXIS_LEFT_Y
	e.axis_value = value
	Input.parse_input_event(e)


func same_rgb(a: Color, b: Color, tol := 0.01) -> bool:
	return absf(a.r - b.r) <= tol and absf(a.g - b.g) <= tol and absf(a.b - b.b) <= tol


func num(v) -> float:
	return float(v) if v is float or v is int else 0.0


## The drone's eye from the renderer's camera: focus minus zoom along the look (render_core
## camera.rs `basis`/`eye`, the renderer's own convention).
func eye_of(cam: Dictionary) -> Vector3:
	if cam.is_empty():
		return Vector3.INF
	var y := deg_to_rad(float(cam.yaw))
	var p := deg_to_rad(float(cam.pitch))
	var f := Vector3(sin(y) * cos(p), -sin(p), cos(y) * cos(p))
	return (cam.focus as Vector3) - f * float(cam.zoom)


func cam_now() -> Dictionary:
	return view.renderer.free_camera() if view.renderer != null else {}


func yaw_off(from: Dictionary, to: Dictionary) -> float:
	return rad_to_deg(angle_difference(deg_to_rad(float(from.yaw)), deg_to_rad(float(to.yaw))))


func plates() -> Array:
	return [screen.mark, screen.clock, screen.flight, screen.hints].map(
		func(p): return p.is_visible_in_tree())


func swatches_shown() -> Array:
	var out := []
	for b in boot.find_children("*", "BaseButton", true, false):
		if b != boot.begin and b.is_visible_in_tree():
			out.append(b)
	out.sort_custom(func(a, b): return a.get_global_rect().position.x < b.get_global_rect().position.x)
	return out


func identity_file(dir: String) -> Dictionary:
	var path := dir.path_join("ai.json")
	if not FileAccess.file_exists(path):
		return {}
	var d = JSON.parse_string(FileAccess.get_file_as_string(path))
	return d if d is Dictionary else {}


func file_says(dir: String, name: String, colour: Color) -> bool:
	var d := identity_file(dir)
	return str(d.get("name", "")) == name and same_rgb(Color(str(d.get("colour", "#000000"))), colour, 0.002)


func idle() -> bool:
	return main.has_world() and main.busy() == "" and not main.overlay_open() and view.input_enabled


func settings_on_disk(section: String, key_name: String):
	var c := ConfigFile.new()
	if c.load(main.settings_path) != OK:
		return null
	return c.get_value(section, key_name, null)


# --- The frame monitor ----------------------------------------------------------------

## What a player sees and what could have reacted to input, this frame.
func sample() -> Dictionary:
	var m: ShaderMaterial = waking.effect.material
	var s: Dictionary = main.session.status()
	var cam := cam_now()
	return {
		"boot": boot.visible, "waking": waking.visible, "drone": view.drone,
		"renderer_drone": bool(cam.get("drone", false)), "locked": view.locked_view(),
		"std": main.standard_hud.is_visible_in_tree(), "loading": main.loading.visible,
		"menu": main.menu.visible, "tabbed": main.tabbed.visible, "metrics": main.metrics.visible,
		"dev": main.dev_panel.visible, "inspect": main.inspect.visible, "selected": screen.selected,
		"screen": screen.is_visible_in_tree(),
		"effect": waking.effect.is_visible_in_tree(),
		"tear": num(m.get_shader_parameter("tear")), "mono": num(m.get_shader_parameter("mono")),
		"blur": num(m.get_shader_parameter("blur")), "ink": m.get_shader_parameter("ink"),
		"plates": plates(), "name": screen.system_name.text, "hints_left": screen.hints_left,
		"cam": cam, "eye": eye_of(cam), "speed": view.drone_speed,
		"tick": int(s.get("tick", -1)), "paused": bool(s.get("paused", false)),
		"held": main.session.view_held(), "player_paused": main.player_paused,
		"input": view.input_enabled, "ms": Time.get_ticks_msec(),
	}


func watch() -> void:
	if mon.is_empty() or not mon.on or boot.visible:
		return
	var f := sample()
	mon.frames.append(f)
	mon.seen = mon.seen or f.waking
	if (mon.seen and not f.waking) or mon.frames.size() > 3000:
		mon.on = false


func start_watch() -> void:
	mon = {"on": true, "frames": [], "seen": false}


## The feed's beat on a frame: 0 torn, 1 steady one colour, 2 full colour out of focus, 3 sharp.
func beat_of(f: Dictionary) -> int:
	if not f.effect:
		return 3
	if f.tear > 0.01:
		return 0
	if f.mono > 0.5:
		return 1
	if f.blur > 0.01:
		return 2
	return 3


## Every check on one recorded waking, from the cut to the hand-over frame.
func analyse(tag: String, name: String, colour: Color) -> Dictionary:
	var all: Array = mon.frames
	var out := {"ok": false}
	if not check(all.size() >= 2 and mon.seen and not all[-1].waking, "%s setup: the waking was recorded from the cut to the hand-over (%d frames)" % [tag, all.size()]):
		return out
	var during: Array = all.slice(0, all.size() - 1)
	var hand: Dictionary = all[-1]
	var first: Dictionary = during[0]

	# 1: the boot screen gives way directly to the drone's feed; the regular view and the
	# standard interface never show in between or during.
	check(first.waking and first.drone and first.renderer_drone and not first.std and not first.loading,
		"%s 1 the first frame after the boot screen is the drone's feed (waking %s, drone %s/%s, standard HUD %s, loading %s)" % [tag, first.waking, first.drone, first.renderer_drone, first.std, first.loading])
	var bad := during.filter(func(f): return not (f.waking and f.drone and f.renderer_drone and f.screen and not f.std and not f.loading and not f.locked))
	check(bad.is_empty(), "%s 1 every frame until the hand-over is the drone view with no standard interface (%d frames not)" % [tag, bad.size()])

	# 2: the beats in order, none skipped; one colour in the AI's ink; no read-outs while torn
	# or one-colour.
	var beats := during.map(beat_of)
	var counts := [0, 0, 0, 0]
	var ordered := true
	for i in beats.size():
		counts[beats[i]] += 1
		if i > 0 and beats[i] < beats[i - 1]:
			ordered = false
	check(beats[0] == 0, "%s 2 the feed opens torn" % tag)
	check(ordered, "%s 2 the beats never go back: %s" % [tag, compress(beats)])
	check(counts.all(func(c): return c >= BEAT_MIN_FRAMES),
		"%s 2 torn, steady one-colour, full colour out of focus and sharp each last at least %d frames: %s" % [tag, BEAT_MIN_FRAMES, counts])
	var torn_mono := during.filter(func(f): return beat_of(f) == 0 and f.mono <= 0.5)
	check(torn_mono.is_empty(), "%s 2 the torn feed is one colour throughout (%d frames not)" % [tag, torn_mono.size()])
	var inked := during.filter(func(f): return f.effect and beat_of(f) <= 1 and not (f.ink is Color and same_rgb(f.ink, colour)))
	check(inked.is_empty(), "%s 2 the one colour is the AI's own %s (%d frames not; first ink %s)" % [tag, colour.to_html(false), inked.size(), first.ink])
	var early_plates := during.filter(func(f): return beat_of(f) <= 1 and f.plates.has(true))
	check(early_plates.is_empty(), "%s 2 no read-out shows while the feed is torn or one colour (%d frames)" % [tag, early_plates.size()])

	# 3: the look-around: after the feed is sharp; heading and tilt each go both ways and come
	# back; the eye stays put.
	var c0: Dictionary = first.cam
	var e0: Vector3 = first.eye
	var moved_early := during.filter(func(f): return beat_of(f) < 3 and (absf(yaw_off(c0, f.cam)) > SAME_DEG or absf(float(f.cam.pitch) - float(c0.pitch)) > SAME_DEG))
	check(moved_early.is_empty(), "%s 3 the drone holds still until the feed is sharp (%d frames moved)" % [tag, moved_early.size()])
	var yaws := during.map(func(f): return yaw_off(c0, f.cam))
	var pitches := during.map(func(f): return float(f.cam.pitch) - float(c0.pitch))
	check(yaws.min() < -LOOK_YAW_MIN and yaws.max() > LOOK_YAW_MIN,
		"%s 3 the heading turns both ways by more than %.0f degrees: %.1f to %.1f" % [tag, LOOK_YAW_MIN, yaws.min(), yaws.max()])
	check(pitches.min() < -LOOK_PITCH_MIN and pitches.max() > LOOK_PITCH_MIN,
		"%s 3 the tilt goes both ways by more than %.1f degrees: %.2f to %.2f" % [tag, LOOK_PITCH_MIN, pitches.min(), pitches.max()])
	var drift := 0.0
	var worst := 0
	for i in all.size():
		var d: float = (all[i].eye as Vector3).distance_to(e0)
		if d > drift:
			drift = d
			worst = i
	check(drift < SAME_VOXELS, "%s 3 the drone's position never changes, to the hand-over (max %.4f voxels, frame %d of %d, beat %d; camera at the cut %s, then %s)"
		% [tag, drift, worst, all.size(), beat_of(all[worst]), c0, all[worst].cam])
	check(absf(yaw_off(c0, hand.cam)) < SAME_DEG and absf(float(hand.cam.pitch) - float(c0.pitch)) < SAME_DEG,
		"%s 3 heading and tilt are back where they started at the hand-over (%.3f, %.3f degrees off)" % [tag, yaw_off(c0, hand.cam), float(hand.cam.pitch) - float(c0.pitch)])

	# 4: the read-outs one at a time, during the look-around: mark (with the name), clock,
	# heading tape; the key hints only at the end.
	var states := compress(during.map(func(f): return f.plates))
	check(states == [[false, false, false, false], [true, false, false, false], [true, true, false, false], [true, true, true, false]],
		"%s 4 the read-outs come on one at a time, mark, clock, heading tape, without the hints: %s" % [tag, states])
	var look_from := -1
	var look_to := -1
	for i in during.size():
		var off: bool = absf(yaws[i]) > SAME_DEG or absf(pitches[i]) > SAME_DEG
		if off:
			look_to = i
			if look_from < 0:
				look_from = i
	var on_at := []
	for p in 3:
		var at := -1
		for i in during.size():
			if during[i].plates[p]:
				at = i
				break
		on_at.append(at)
	check(look_from >= 0 and on_at.all(func(i): return i >= look_from and i <= look_to),
		"%s 4 each read-out comes on while the drone is looking around (look frames %d..%d, read-outs at %s)" % [tag, look_from, look_to, on_at])
	check(on_at[0] >= 0 and during[on_at[0]].name == name,
		"%s 4 the system mark shows the AI's name '%s' when it comes on: '%s'" % [tag, name, during[on_at[0]].name if on_at[0] >= 0 else ""])

	# 6: nothing reached the world, the camera or the interface (the camera is checked above).
	var reacted := during.filter(func(f): return f.menu or f.tabbed or f.metrics or f.dev or f.inspect or f.selected != -1 or f.player_paused or f.input)
	check(reacted.is_empty(), "%s 6 no menu, page, panel, pause, pick or live input during the waking (%d frames)" % [tag, reacted.size()])
	var speeds := during.filter(func(f): return f.speed != first.speed)
	check(speeds.is_empty(), "%s 6 the wheel never changed the drone's speed (%d frames)" % [tag, speeds.size()])

	# 7: the world runs.
	var stopped := during.filter(func(f): return f.held or f.paused or f.player_paused)
	check(stopped.is_empty(), "%s 7 the world is neither held nor paused during the waking (%d frames)" % [tag, stopped.size()])
	check(during[-1].tick > first.tick, "%s 7 the world ticks during the waking: tick %d -> %d over %d frames, %d ms" % [tag, first.tick, during[-1].tick, during.size(), during[-1].ms - first.ms])

	# 5 (first part): the hand-over frame.
	check(hand.drone and hand.screen and not hand.std and not hand.effect and hand.plates == [true, true, true, true] and hand.input,
		"%s 5 at the hand-over: drone view, no picture effect, every read-out and the hints, input live: %s" % [tag, {"drone": hand.drone, "effect": hand.effect, "plates": hand.plates, "input": hand.input}])
	out = {"ok": true, "start": c0, "eye": e0, "hand": hand}
	return out


func compress(values: Array) -> Array:
	var out := []
	for v in values:
		if out.is_empty() or out[-1] != v:
			out.append(v)
	return out


## The drone view as a player has it: what the hand-over must match.
func drone_state() -> Dictionary:
	return {"drone": view.drone, "screen": screen.is_visible_in_tree(), "standard": main.standard_hud.is_visible_in_tree(),
		"plates": plates(), "effect": waking.effect.is_visible_in_tree(), "waking": waking.visible,
		"input": view.input_enabled, "selected": screen.selected, "ink": screen.modulate.to_html(false),
		"name": screen.system_name.text, "dev": main.dev_panel.visible, "menu": main.menu.visible}


## The regular view's interface as shown: which parts of the standard HUD are up.
func standard_state() -> Dictionary:
	var parts := []
	for c in main.standard_hud.get_children():
		if c is CanvasItem and c.visible:
			parts.append(str(c.name))
	parts.sort()
	return {"drone": view.drone, "standard": main.standard_hud.is_visible_in_tree(), "parts": parts,
		"top bar": main.top_bar.is_visible_in_tree(), "drone screen": screen.is_visible_in_tree(),
		"input": view.input_enabled, "dev": main.dev_panel.visible}


# --- Setting up a game ----------------------------------------------------------------

func candidate() -> bool:
	main.picker.select("terrarium")
	if main.session.generate_candidates({"config": config, "seed": "5"}, 1) != "":
		return false
	main.picker._start_batch(1, "Drawing terrain…")
	return await until(func(): return main.picker._pickable(0), 50)


func player_picker(from_title: bool) -> bool:
	if from_title:
		var e := main.menu.buttons.new as Control
		mouse(MOUSE_BUTTON_LEFT, e.get_global_rect().get_center())
	else:
		main.open_menu()
		await process_frame
		main.menu.buttons.new.grab_focus()
		key(KEY_ENTER)
	await process_frame
	if not main.picker.visible:
		return false
	return await candidate() and await until(func(): return main.busy() == "", 30)


## New world from the menu through the boot screen to the cut; true once the boot screen has
## gone. The monitor records from the cut.
func new_game(from_title: bool, name: String, swatch: int) -> bool:
	if not check(await player_picker(from_title), "setup: New world opens the picker with a ready card"):
		return false
	main.picker._cards[0].root.grab_focus()
	key(KEY_ENTER)
	await process_frame
	if not check(boot.visible and await until(func(): return boot.prompt.visible, 30), "setup: the boot screen reaches its prompt"):
		return false
	await type_text(name.to_lower())
	var shown := swatches_shown()
	if not check(shown.size() == 4, "setup: four swatches"):
		return false
	mouse(MOUSE_BUTTON_LEFT, (shown[swatch] as Control).get_global_rect().get_center())
	await process_frame
	start_watch()
	key(KEY_ENTER)
	return check(await until(func(): return not boot.visible, 90), "setup: the boot screen cuts away after Enter")


func scripted_founding() -> bool:
	var gen: int = main.session.status().generation
	var ok: bool = main.session.generate_candidates({"config": config, "seed": "7"}, 1) == "" \
		and await until(func(): return not main.session.candidates().is_empty() and main.session.candidates()[0].state in ["ready", "failed", "rejected"], 45) \
		and main.found_candidate(0) == ""
	if not ok:
		return false
	await until(func(): return main.session.status().generation > gen and main.session.status().running, 60)
	main.on_founded(main.session.founding())
	return await until(idle, 60)


func load_and_wait(slot: String) -> bool:
	var before: int = main.session.status().generation
	main.load_slot(slot)
	return await until(func(): return main.session.status().generation > before and idle(), 60)


## Fly forward and turn with the keys; whether each moved the drone.
func fly_and_turn() -> Array:
	var c := cam_now()
	await hold(KEY_W, 30)
	var flown := eye_of(cam_now()).distance_to(eye_of(c))
	c = cam_now()
	await hold(KEY_E, 30)
	var turned := absf(yaw_off(c, cam_now()))
	return [flown, turned]


func make_main() -> void:
	main = load("res://main.tscn").instantiate()
	main.saves_root = folder.path_join("worlds")
	main.settings_path = folder.path_join("settings.cfg")
	main.quit_hook = func(): pass
	root.add_child(main)
	main.world_view.config_path = config
	boot = main.boot
	view = main.world_view
	waking = main.waking
	screen = main.drone_screen
	waking.visibility_changed.connect(func():
		if waking.visible:
			starts += 1)
	process_frame.connect(watch)


func run() -> void:
	var args := OS.get_cmdline_user_args()
	folder = args[0].simplify_path() if not args.is_empty() else ""
	if not folder.is_absolute_path() or not OS.get_user_data_dir().simplify_path().begins_with(folder + "/"):
		printerr("Use a scratch DIR and set XDG_DATA_HOME inside it.")
		quit(2)
		return
	var phase: String = args[1] if args.size() > 1 else "first"
	DirAccess.make_dir_recursive_absolute(folder)
	config = folder.path_join("world.toml")
	if phase == "first":
		var writer := FileAccess.open(config, FileAccess.WRITE)
		writer.store_string(preload("res://tests/camera_pose_test.gd").WORLD)
		writer.close()
	root.size = Vector2i(1920, 1080)
	make_main()
	await process_frame
	match phase:
		"first":
			await run_first()
		"after":
			await run_after()
	main.world_view.detach()
	main.session.close()
	print("WAKING INDEP TEST (%s) %s, %d failed" % [phase, "PASSED" if failures == 0 else "FAILED", failures])
	quit(0 if failures == 0 else 1)


# --- Run 1 -----------------------------------------------------------------------------

func run_first() -> void:
	if not await new_game(true, "ada", 2):
		return
	if not check(await until(func(): return waking.visible, 5), "setup: the waking shows after the boot screen"):
		return

	# 6: input from the cut, while the feed is torn: held flight and turn keys, a stick, the
	# shell's keys, a first Esc, a click, the wheel and the pad's buttons.
	var centre := Vector2(960, 540)
	press(KEY_W, true)
	press(KEY_Q, true)
	pad_stick(-1.0)
	for k in [KEY_ESCAPE, KEY_V, KEY_HOME, KEY_TAB, KEY_P, KEY_G, KEY_BACKSLASH, KEY_APOSTROPHE, KEY_F]:
		key(k)
	mouse(MOUSE_BUTTON_LEFT, centre)
	mouse(MOUSE_BUTTON_RIGHT, centre)
	for i in 3:
		mouse(MOUSE_BUTTON_WHEEL_UP, centre)
	for b in [JOY_BUTTON_START, JOY_BUTTON_Y, JOY_BUTTON_B, JOY_BUTTON_BACK, JOY_BUTTON_A]:
		pad_button(b)
	await frames(20)
	check(waking.visible and not main.menu.visible and settings_on_disk("shell", "waking_seen") != true,
		"6 the first time, Esc does nothing: the waking plays on, no menu, nothing recorded as seen")
	# Again once the feed is sharp, with the flight keys still held.
	await until(func(): return waking.visible and not waking.effect.is_visible_in_tree(), 20)
	for k in [KEY_ESCAPE, KEY_V, KEY_HOME, KEY_TAB, KEY_P]:
		key(k)
	mouse(MOUSE_BUTTON_LEFT, centre)
	mouse(MOUSE_BUTTON_WHEEL_DOWN, centre)
	await until(func(): return not waking.visible or screen.flight.is_visible_in_tree(), 20)
	press(KEY_W, false)
	press(KEY_Q, false)
	pad_stick(0.0)
	if not check(await until(func(): return not mon.on, 30), "setup: the waking ends by itself"):
		return
	var a := analyse("[first]", "ADA", LIME)
	if not a.ok:
		return
	var handed: Dictionary = mon.frames[-1]
	var at_hand := drone_state()
	check(not main.menu.visible and main.tabbed.visible == false and not main.player_paused,
		"6 none of the keys pressed during the waking acted after it")
	check(await until(func(): return settings_on_disk("shell", "waking_seen") == true, 2),
		"6 seeing the waking through is kept in the settings file")

	# 5: the fly and turn keys work at once.
	var moved := await fly_and_turn()
	check(moved[0] > 0.5 and moved[1] > 1.0, "5 after the hand-over W flies (%.2f voxels) and E turns (%.1f degrees)" % moved)

	# 11: the autosave made as the new world started: done, with the name, colour and a camera.
	check(await until(func(): return main.busy() == "", 60), "setup: no save pending after the hand-over")
	var home := String(main.session.home())
	check(file_says(home, "ADA", LIME), "11 the new world's autosave keeps ADA, lime: %s" % identity_file(home))
	var pose: Dictionary = preload("res://ui/save_camera.gd").read(home)
	check(not pose.is_empty() and pose.has("focus") and is_finite(float(pose.yaw)) and is_finite(float(pose.pitch)) and is_finite(float(pose.zoom)),
		"11 the autosave keeps a camera view: %s" % pose)

	# 5: V and Home go to the regular view; V in play gives the same drone view as the hand-over.
	key(KEY_V)
	await until(func(): return not view.drone, 3)
	await frames(2)
	var regular_after_waking := standard_state()
	check(not view.drone and main.standard_hud.is_visible_in_tree() and main.top_bar.is_visible_in_tree() and view.input_enabled,
		"5 V after the hand-over goes to the regular view with the standard interface: %s" % regular_after_waking)
	key(KEY_V)
	await until(func(): return view.drone, 3)
	var hints_v: float = screen.hints_left
	await process_frame
	var by_v := drone_state()
	check(by_v == at_hand, "5 the hand-over's drone view is the one V gives in play: %s vs %s" % [at_hand, by_v])
	check(absf(float(handed.hints_left) - hints_v) <= 3.0 / 60.0,
		"5 the key hints show for their usual time: %.2f s at the hand-over, %.2f s after V" % [handed.hints_left, hints_v])
	check(starts == 1, "8 V in play does not play the waking")
	key(KEY_HOME)
	check(await until(func(): return not view.drone, 3) and main.standard_hud.is_visible_in_tree(),
		"5 Home goes to the regular view with the standard interface")

	# 12: menu, field guide, back: nothing of the waking lingers; the drone view is whole.
	await until(idle, 30)
	key(KEY_ESCAPE)
	await frames(3)
	var menu_ok: bool = main.menu.visible
	key(KEY_ESCAPE)
	await frames(3)
	key(KEY_G)
	await frames(3)
	var guide_ok: bool = main.tabbed.visible
	key(KEY_G)
	await frames(3)
	check(menu_ok and guide_ok and not waking.visible and await until(idle, 10),
		"12 Esc opens and closes the menu, G the field guide, with the waking gone (menu %s, guide %s)" % [menu_ok, guide_ok])
	key(KEY_V)
	await until(func(): return view.drone, 3)
	await frames(2)
	check(view.drone and plates() == [true, true, true, true] and not waking.effect.is_visible_in_tree() and not waking.visible,
		"12 V after the menu and guide: every read-out, the hints and no effect: %s; overlay %s, hints %.2f s" % [drone_state(), main.overlay_open(), screen.hints_left])
	moved = await fly_and_turn()
	check(moved[0] > 0.5 and moved[1] > 1.0, "12 flying and turning still work (%.2f voxels, %.1f degrees)" % moved)
	key(KEY_V)
	await until(func(): return not view.drone, 3)

	# 8: a world founded by script and loading a save never play it.
	check(main.save_slot("Ada copy") == "" and await until(idle, 60), "setup: a named save completes")
	var ada_home := home.get_file()
	if check(await scripted_founding(), "setup: a script founds a second world"):
		check(starts == 1 and not view.drone, "8 a world founded by script does not play the waking")
		await frames(10)
		var reference := standard_state()
		check(reference.parts == regular_after_waking.parts and reference["top bar"] == regular_after_waking["top bar"] and reference.dev == regular_after_waking.dev,
			"5 the standard interface after the waking is as a new world has it: %s vs %s" % [regular_after_waking, reference])
	# 11: the new world's autosave reopens at its camera view.
	var kept: Dictionary = preload("res://ui/save_camera.gd").read(main.saves.path_of(ada_home))
	if check(await load_and_wait(ada_home), "setup: the first world's autosave loads"):
		var now: Dictionary = main._camera_pose()
		var close: bool = not kept.is_empty() and not now.is_empty() and (now.focus as Vector3).distance_to(kept.focus) < 0.5 \
			and absf(rad_to_deg(angle_difference(deg_to_rad(float(kept.yaw)), deg_to_rad(float(now.yaw))))) < 0.5
		check(close and not view.drone and starts == 1, "11 the autosave reopens at its camera view, regular, no waking: kept %s, opened %s" % [kept, now])
		check(file_says(main.saves.path_of(ada_home), "ADA", LIME), "11 it still names ADA in lime")
	check(await load_and_wait("Ada copy") and starts == 1 and not view.drone, "8 loading a save does not play the waking")
	key(KEY_V)
	await until(func(): return view.drone, 3)
	await frames(2)
	check(plates() == [true, true, true, true] and not waking.effect.is_visible_in_tree() and screen.system_name.text == "ADA" and same_rgb(screen.modulate, LIME),
		"12 after loading another world, V shows ADA's whole drone view with no effect")
	key(KEY_V)
	await until(func(): return not view.drone, 3)

	# 8: a second new game in the same app plays it again from the start; this player has seen
	# it, so Esc mid-look hands over at once (6).
	if await new_game(false, "bo", 1):
		await until(func(): return waking.visible, 5)
		await process_frame
		var f0: Dictionary = mon.frames[0] if not mon.frames.is_empty() else {}
		check(starts == 2 and not f0.is_empty() and f0.waking and beat_of(f0) == 0 and f0.plates == [false, false, false, false],
			"8 a second new game plays the waking again from the torn feed with no read-outs")
		await until(func(): return screen.mark.is_visible_in_tree(), 20)
		await frames(10)
		var mid := cam_now()
		var c0: Dictionary = f0.cam
		var turned: bool = absf(yaw_off(c0, mid)) > 1.0
		key(KEY_ESCAPE)
		await process_frame
		await process_frame
		var c1 := cam_now()
		check(turned, "setup: Esc is pressed while the drone is turned (%.1f degrees)" % yaw_off(c0, mid))
		check(not waking.visible and view.drone and not waking.effect.is_visible_in_tree() and plates() == [true, true, true, true]
			and view.input_enabled and not main.menu.visible,
			"6 after seeing it once, Esc mid-look hands over: drone view, no effect, every read-out and the hints, no menu: %s" % [drone_state()])
		check(absf(yaw_off(c0, c1)) < SAME_DEG and absf(float(c1.pitch) - float(c0.pitch)) < SAME_DEG and eye_of(c1).distance_to(eye_of(c0)) < SAME_VOXELS,
			"6 Esc's hand-over puts the heading and tilt back where they started (%.3f, %.3f degrees)" % [yaw_off(c0, c1), float(c1.pitch) - float(c0.pitch)])
		check(absf(screen.hints_left - hints_v) <= 3.0 / 60.0, "6 the hints show for their usual time after Esc: %.2f s" % screen.hints_left)
		mon.on = false
		key(KEY_V)
		await until(func(): return not view.drone, 3)

	# 9: the locked camera setting. The waking still plays in the drone view, and leaving the
	# drone view returns to the locked view.
	main.settings_page.fixed_camera_changed.emit(true)
	await frames(3)
	check(view.locked_view(), "setup: the Fixed Camera setting locks the view")
	if await new_game(false, "cy", 3):
		if check(await until(func(): return not mon.on, 30), "9 setup: the waking plays through under Fixed Camera"):
			analyse("[locked]", "CY", VIOLET)
		key(KEY_V)
		await until(func(): return not view.drone, 3)
		await frames(3)
		check(not view.drone and view.locked_view() and main.standard_hud.is_visible_in_tree() and main.current_fixed_camera(),
			"9 leaving the drone view after the waking returns to the locked view, the setting kept (drone %s, locked %s)" % [view.drone, view.locked_view()])
	main.settings_page.fixed_camera_changed.emit(false)
	await frames(3)

	# 10: closing the app during the waking does not hang; run 2 loads what it left.
	if await new_game(false, "zed", 0):
		await until(func(): return screen.mark.is_visible_in_tree(), 20)
		var closing_at: int = Time.get_ticks_msec()
		main.notification(Node.NOTIFICATION_WM_CLOSE_REQUEST)
		check(await until(func(): return main.quit_called, 60), "10 closing the app during the waking leaves within a minute (%d ms)" % (Time.get_ticks_msec() - closing_at))
		mon.on = false
		var left: String = main.saves.path_of(main.running_autosave())
		check(file_says(left, "ZED", CYAN), "10 the save left at the close names ZED in cyan: %s" % identity_file(left))


# --- Run 2: a restarted app ------------------------------------------------------------

func run_after() -> void:
	check(settings_on_disk("shell", "waking_seen") == true, "6 the settings file still says the waking was seen")
	var resume: BaseButton = main.menu.buttons["resume"]
	if not check(await until(func(): return main.menu.visible and resume.is_visible_in_tree() and not resume.disabled, 30),
			"setup: the restarted app offers Continue"):
		return
	var gen: int = main.session.status().generation
	resume.pressed.emit()
	var loaded: bool = await until(func(): return main.session.status().generation > gen and idle(), 60)
	check(loaded and starts == 0, "8,10 Continue loads the world closed during the waking, without the waking")
	check(not view.drone and main.standard_hud.is_visible_in_tree() and not waking.effect.is_visible_in_tree(),
		"10 it opens in the regular view with no picture effect")
	key(KEY_V)
	await until(func(): return view.drone, 3)
	await frames(2)
	check(view.drone and plates() == [true, true, true, true] and screen.system_name.text == "ZED" and same_rgb(screen.modulate, CYAN)
		and not waking.effect.is_visible_in_tree() and not waking.visible,
		"10 its drone view names ZED in cyan with every read-out and no effect: %s" % [drone_state()])
	key(KEY_V)
	await until(func(): return not view.drone, 3)

	# 6: the waking seen in an earlier app: Esc on the torn feed hands over.
	if await new_game(false, "kit", 1):
		await until(func(): return waking.visible, 5)
		await process_frame
		var f0: Dictionary = mon.frames[0] if not mon.frames.is_empty() else {}
		check(not f0.is_empty() and beat_of(f0) == 0, "8 the new game after a restart opens on the torn feed")
		key(KEY_ESCAPE)
		await process_frame
		await process_frame
		var c1 := cam_now()
		check(not waking.visible and view.drone and not waking.effect.is_visible_in_tree() and plates() == [true, true, true, true]
			and view.input_enabled and not main.menu.visible,
			"6 Esc on the torn feed, seen in an earlier app, hands over: %s" % [drone_state()])
		check(not f0.is_empty() and eye_of(c1).distance_to(f0.eye) < SAME_VOXELS and absf(yaw_off(f0.cam, c1)) < SAME_DEG,
			"6 the drone is where and as the waking found it")
		mon.on = false
		var moved := await fly_and_turn()
		check(moved[0] > 0.5 and moved[1] > 1.0, "5 after Esc W flies (%.2f voxels) and E turns (%.1f degrees)" % moved)
