extends SceneTree
## Exercises the real shell, Settings scene and WorldView with an in-memory session
## and a renderer that supplies one tiny frame per world. No graphics device needed.

const Main := preload("res://main.tscn")
const View := preload("res://world/world_view.gd")
const Saves := preload("res://ui/saves.gd")
var failures := 0
var scratch := ""


class SessionDouble:
	extends RefCounted
	var generation := 0
	var loaded_home := ""
	var notices: Array[Dictionary] = []
	var save_notices: Array[Dictionary] = []

	func status() -> Dictionary:
		return {"running": generation > 0, "generation": generation}

	func home() -> String:
		return loaded_home

	func load_with_home(_slot: String, next_home: String) -> void:
		loaded_home = next_home
		generation += 1
		notices.append({"kind": "loaded"})

	func autosave() -> String:
		save_notices.append({"kind": "autosaved", "requested": true, "path": loaded_home})
		return ""

	func take_notices() -> Array:
		var result := notices.duplicate()
		notices.clear()
		return result

	func take_save_notices() -> Array:
		var result := save_notices.duplicate()
		save_notices.clear()
		return result

	func query(_kind: String, _args) -> Dictionary:
		return {"animals": []}

	func query_send(_kind: String, _args) -> int:
		return 0

	func take_reply(_ticket: int) -> Dictionary:
		return {"state": "ready", "reply": {"ready": false}}

	func pause() -> void:
		pass

	func resume() -> void:
		pass


class RendererDouble:
	extends RefCounted
	var live: SessionDouble
	var preview := false
	var generation_drawn := -1
	var core_only := false
	var free := false
	var locked := false
	var side := 0
	var top := false
	var orbit := Vector2.ZERO
	var pan := Vector2.ZERO
	var follow_id := -1
	var stream := ""
	var resets := 0
	var held := false

	func attach(session: SessionDouble) -> void:
		live = session

	func detach() -> void:
		live = null

	func show_candidate(_source, _index: int) -> void:
		preview = true

	func take_frame():
		var generation := live.generation if live != null else (1 if preview else 0)
		if generation == 0 or generation_drawn == generation:
			return null
		generation_drawn = generation
		return {"width": 2, "height": 2, "rgba": PackedByteArray([0, 0, 0, 255,
			0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255]),
			"view_x": 0, "generation": generation, "tick": 0, "free": free}

	func set_still_lighting(_tier: String) -> String:
		return ""

	func set_core_only(on: bool) -> void:
		core_only = on

	func free_only() -> bool:
		return core_only

	func set_free(on: bool) -> void:
		free = on

	func free_set_locked(on: bool) -> void:
		locked = on

	func free_set_size(_size: Vector2i) -> void:
		pass

	func free_set_pointer(_at: Vector2, _radius: float) -> void:
		pass

	func free_set_stream(value: String) -> void:
		stream = value

	func free_camera() -> Dictionary:
		return {"locked": locked, "side": side, "top": top, "orbit": orbit}

	func free_turn_side(step: int) -> void:
		side += step

	func free_set_top(on: bool) -> void:
		top = on

	func free_orbit(yaw: float, pitch: float) -> void:
		orbit += Vector2(yaw, pitch)

	func free_pan_views(right: float, forward: float) -> void:
		pan += Vector2(right, forward)

	func free_follow(id: int) -> void:
		follow_id = id

	func free_reset() -> void:
		resets += 1

	func free_pan_begin(_at: Vector2) -> void:
		held = true

	func free_pan_to(_at: Vector2) -> void:
		pass

	func free_pan_end() -> void:
		held = false

	func free_pick() -> Dictionary:
		return {"animal": -1}

	func set_camera(_zoom: float, _center: Vector2, _size: Vector2i) -> void:
		pass

	func pick(_x: int, _y: int, _radius: float) -> int:
		return -1

	func animal_motion() -> Dictionary:
		return {"movement": "smooth", "subpixel": true}

	func particle_level() -> String:
		return "off"

	func fine_detail() -> String:
		return "normal"

	func fine_animal_draw() -> String:
		return "skin"

	func sun_shadows() -> String:
		return "map"

	# The Settings tab reads these since 3a2a4422a (antialiasing, render scale) and 0ea99b3cd
	# (vine detail); the values are the view's own answers without a renderer.
	func antialiasing() -> String:
		return "smooth"

	func render_scale() -> int:
		return 100

	func vine_fine() -> bool:
		return true

	func set_plan_view(_on: bool) -> void:
		pass

	func state() -> Array:
		return [free, free_camera(), follow_id, stream, resets, held]


class KeyWitness:
	extends Node
	var presses: Array[Key] = []

	func _unhandled_input(event: InputEvent) -> void:
		if event is InputEventKey and event.pressed:
			presses.append(event.physical_keycode)


func _initialize() -> void:
	run.call_deferred()


func check(ok: bool, name: String) -> void:
	print(("PASS " if ok else "FAIL ") + name)
	if not ok:
		failures += 1


func frames(count: int) -> void:
	for i in count:
		await process_frame


func start_shell():
	var main = Main.instantiate()
	main.autoload = false
	main.settings_path = scratch.path_join("settings.cfg")
	main.saves_root = scratch.path_join("saves")
	root.add_child(main)
	# _ready builds the real scene and reads settings. Install boundaries before the first frame.
	main.session = SessionDouble.new()
	main.world_view.renderer = RendererDouble.new()
	main.world_view.attach(main.session)
	main.colony.setup(main.session, main.world_view)
	return main


func tap(key: Key, shift := false) -> void:
	for down in [true, false]:
		var event := InputEventKey.new()
		event.keycode = key
		event.physical_keycode = key
		event.pressed = down
		event.shift_pressed = shift
		root.push_input(event, true)


func button(which: MouseButton, down: bool, at: Vector2) -> void:
	var event := InputEventMouseButton.new()
	event.button_index = which
	event.pressed = down
	event.position = at
	event.global_position = at
	root.push_input(event, true)


func move_pointer(at: Vector2, by: Vector2, mask: MouseButtonMask) -> void:
	var event := InputEventMouseMotion.new()
	event.position = at
	event.global_position = at
	event.relative = by
	event.button_mask = mask
	root.push_input(event, true)


func right_drag(view: Control) -> void:
	var at := view.get_global_rect().get_center()
	var delta := Vector2(21, -16)
	button(MOUSE_BUTTON_RIGHT, true, at)
	move_pointer(at + delta, delta, MOUSE_BUTTON_MASK_RIGHT)
	button(MOUSE_BUTTON_RIGHT, false, at + delta)


func opens_free(main) -> bool:
	var renderer: RendererDouble = main.world_view.renderer
	var before := renderer.orbit
	right_drag(main.world_view)
	var delta := renderer.orbit - before
	return main.has_world() and not main.overlay_open() and renderer.free and not renderer.locked \
		and not main.world_view.locked_view() and delta.x != 0.0 and delta.y != 0.0


func key_and_stick_use_the_same_pan_units(renderer: RendererDouble) -> void:
	var key := InputEventKey.new()
	key.keycode = KEY_D
	key.physical_keycode = KEY_D
	key.pressed = true
	var stick := InputEventJoypadMotion.new()
	stick.axis = JOY_AXIS_LEFT_Y
	stick.axis_value = -1.0
	renderer.pan = Vector2.ZERO
	Input.parse_input_event(key)
	Input.parse_input_event(stick)
	Input.flush_buffered_events()
	# Both inputs are full strength in perpendicular directions in the same frames.
	# The diagonal limit and frame time apply to them equally.
	await frames(2)
	var observed := renderer.pan
	key.pressed = false
	stick.axis_value = 0.0
	Input.parse_input_event(key)
	Input.parse_input_event(stick)
	Input.flush_buffered_events()
	check(observed.x > 0.0 and is_equal_approx(observed.x, observed.y),
		"A3 D and a full forward stick use equal pan units (%s)" % observed)


func reserved_keys_are_inert(view, witness: KeyWitness, context: String) -> void:
	var renderer: RendererDouble = view.renderer
	var before := renderer.state()
	var keys: Array[Key] = [KEY_V]
	for i in range(1, 13):
		keys.append(OS.find_keycode_from_string("F%d" % i))
	witness.presses.clear()
	for key in keys:
		tap(key)
	check(renderer.state() == before and witness.presses == keys, "B3 inert keys in " + context)


func reserved_actions() -> PackedStringArray:
	var function_key := RegEx.create_from_string("^F([1-9]|1[0-2])$")
	var actions := PackedStringArray()
	for action in InputMap.get_actions():
		for event in InputMap.action_get_events(action):
			if not event is InputEventKey:
				continue
			var v: bool = KEY_V in [event.keycode, event.physical_keycode]
			var modified: bool = event.is_command_or_control_pressed() or event.alt_pressed or event.shift_pressed
			if (v and not modified) or function_key.search(OS.get_keycode_string(event.keycode)) != null \
					or function_key.search(OS.get_keycode_string(event.physical_keycode)) != null:
				actions.append(action)
	return actions


func has_visible_label(page: Node, caption: String) -> bool:
	for node in page.find_children("*", "Label", true, false):
		if node.text == caption and node.is_visible_in_tree():
			return true
	return false


func run() -> void:
	root.size = Vector2i(800, 600)
	scratch = "/build/scratch/CAM-TESTS/settings-%d" % OS.get_process_id()
	for slot in ["First (autosave)", "Second (autosave)"]:
		DirAccess.make_dir_recursive_absolute(scratch.path_join("saves").path_join(slot))
	var witness := KeyWitness.new()
	root.add_child(witness)
	var main = start_shell()
	await frames(2)
	main.load_slot("First (autosave)")
	await frames(4)
	check(opens_free(main), "B1 first world opens free with yaw and tilt")
	reserved_keys_are_inert(main.world_view, witness, "live free view")
	main.open_menu()
	await frames(2)
	main.close_menu()
	await frames(2)
	check(opens_free(main), "B1 resume from menu still orbits and tilts")
	main.load_slot("Second (autosave)")
	await frames(4)
	check(main.world_view.frame_generation == 2 and opens_free(main), "B1 replacement world opens free")

	var renderer: RendererDouble = main.world_view.renderer
	await key_and_stick_use_the_same_pan_units(renderer)
	var at: Vector2 = main.world_view.get_global_rect().get_center()
	main.world_view.follow(42)
	button(MOUSE_BUTTON_LEFT, true, at)
	check(renderer.follow_id == 42 and renderer.held, "A4 a pan press preserves follow")
	var delta := Vector2(25, 18)
	move_pointer(at + delta, delta, MOUSE_BUTTON_MASK_LEFT)
	button(MOUSE_BUTTON_LEFT, false, at + delta)
	check(renderer.follow_id == -1 and not renderer.held, "A4 a drag clears follow and release ends the drag")

	var actions := reserved_actions()
	check(actions.is_empty(), "B3 no reserved keyboard actions (%s)" % ", ".join(actions))
	for fixed in [false, true]:
		main.open_settings()
		if not fixed:
			check(not main.settings_page.fixed_camera, "B2 Fixed Camera switch starts off")
			check(has_visible_label(main.settings_page, "Fixed Camera") \
				and has_visible_label(main.settings_page, "For ambient mode."), "B2 Settings wording")
		main.settings_page.choose_fixed_camera(fixed)
		check(main.world_view.locked_view() == fixed and renderer.locked == fixed,
			"B2 Setting applies immediately (%s)" % fixed)
		main.close_tabbed()
		await frames(2)
		for active in [true, false]:
			tap(KEY_QUOTELEFT, true)
			check(main.colony_mode() == active and main.colony.active == active \
				and main.world_view.locked_view() == fixed and renderer.locked == fixed,
				"B4 colony active=%s preserves fixed=%s" % [active, fixed])

	var before := renderer.orbit
	right_drag(main.world_view)
	tap(KEY_Q)
	var previous := renderer.side
	tap(KEY_E)
	tap(KEY_T)
	var top := renderer.top
	tap(KEY_T)
	check(renderer.orbit == before and previous == -1 and renderer.side == 0 and top \
		and not renderer.top, "B2 fixed view refuses orbit and retains side and top controls")
	reserved_keys_are_inert(main.world_view, witness, "live fixed view")
	var saved := ConfigFile.new()
	check(saved.load(main.settings_path) == OK and saved.get_value("view", "fixed_camera", null) == true,
		"B2 Fixed Camera persists under [view]")
	main.free()

	main = start_shell()
	await frames(2)
	main.load_slot("First (autosave)")
	await frames(4)
	check(main.has_world() and main.world_view.locked_view() and main.world_view.renderer.locked,
		"B2 fresh shell honors stored Fixed Camera")
	main.open_settings()
	check(main.settings_page.fixed_camera, "B2 Settings displays stored Fixed Camera")
	main.settings_page.choose_fixed_camera(false)
	check(not main.world_view.locked_view() and not main.world_view.renderer.locked \
		and saved.load(main.settings_path) == OK and saved.get_value("view", "fixed_camera", null) == false,
		"B2 switch off unlocks and persists")
	main.free()

	var candidate := View.new()
	candidate.renderer = RendererDouble.new()
	root.add_child(candidate)
	candidate.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	candidate.show_view({"source": RefCounted.new(), "candidate": 0})
	candidate.set_free_camera(true)
	await frames(2)
	check(candidate.renderer.preview and candidate.frames_shown == 1, "B3 candidate has a frame")
	for fixed in [false, true]:
		candidate.set_camera_locked(fixed)
		reserved_keys_are_inert(candidate, witness, "candidate fixed=%s" % fixed)
	candidate.free()
	Saves.remove_tree(scratch)
	print("camera_settings_independent: %d failure(s)" % failures)
	quit(1 if failures else 0)
